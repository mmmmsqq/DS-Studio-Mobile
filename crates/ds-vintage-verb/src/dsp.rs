//! DS Vintage Verb 的 DSP：一块老式板式混响（Schroeder plate，尾巴会轻轻漂），按 Valhalla VintageVerb
//! 的参数补齐成 17 个参数。
//!
//! 信号走：预延迟 → 低切高通 → 短梳状（早反射，反馈量 = Decay，反馈里一点软饱和）→ 4 级全通链
//! （晚反射，长度由 Size 缩放）→ 早/晚按 Early / Late 混合 → 阻尼低通（HighCut）→ 低架（BassFreq /
//! BassMult）→ 高架（HighFreq / HighShelf）→ 湿声电平 → 干湿混合（Mix）。Attack 是早反射包络的起音，
//! Mode 换一组反馈区间与全通长度，Color 换阻尼与调制乘数。
//!
//! 两条梳状延迟线（左右各一条）的读指针各被一个 0.3 Hz 正弦推动，右声道跟左声道差 90°。读指针用线性
//! 插值读，漂移是连续的，不会踏出爆音。
//!
//! 全程 f64。缓冲区只在 [`VintageVerb::new`] / [`VintageVerb::set_sample_rate`] 里分配，
//! [`VintageVerb::process`] 不分配、不 unwrap、不 panic；参数一律先夹取再逐样点平滑；采样率传 0
//! （或负数、NaN）时退回 48 kHz。

use std::f64::consts::TAU;

const MIN_RATE: f64 = 8_000.0;
const MAX_RATE: f64 = 192_000.0;
const FALLBACK_RATE: f64 = 48_000.0;

const MAX_PRE_MS: f64 = 150.0;

const AP_MS: [[f64; 4]; 2] = [[4.7, 3.1, 12.7, 9.3], [5.3, 2.9, 11.9, 8.7]];
const AP_G: f64 = 0.55;
const SIZE_MIN: f64 = 0.55;
const SIZE_MAX: f64 = 1.45;

const COMB_MS: [f64; 2] = [33.7, 41.3];

const MOD_HZ_MIN: f64 = 0.05;
const MOD_HZ_MAX: f64 = 5.0;
const MAX_MOD_MS: f64 = 2.0;

const CUT_MIN: f64 = 320.0;
const CUT_MAX: f64 = 12_000.0;

const HP_MIN: f64 = 40.0;
const HP_MAX: f64 = 400.0;

const COLOR_DARK: [f64; 3] = [0.5, 1.0, 2.0];
const COLOR_MOD: [f64; 3] = [1.5, 1.0, 0.7];

/// Mode 六档：(反馈下限, 反馈上限, 全通长度缩放)。
const MODES: [(f64, f64, f64); 6] = [
    (0.45, 0.95, 1.0),   // Concert Hall
    (0.50, 0.90, 0.80),  // Vintage Plate
    (0.40, 0.85, 0.60),  // Room
    (0.45, 0.92, 0.90),  // Chamber
    (0.50, 0.97, 1.20),  // Sanctuary
    (0.40, 0.80, 0.50),  // Tile
];

const WET: f64 = 2.0;

const SMOOTH_S: f64 = 0.02;

const TINY: f64 = 1e-20;

fn clampf(x: f64, lo: f64, hi: f64) -> f64 {
    if x.is_nan() || x < lo {
        lo
    } else if x > hi {
        hi
    } else {
        x
    }
}

fn sane(x: f64) -> f64 {
    if x.is_finite() { clampf(x, -32.0, 32.0) } else { 0.0 }
}

fn flush(x: f64) -> f64 {
    if !x.is_finite() {
        0.0
    } else if x.abs() < TINY {
        0.0
    } else {
        x
    }
}

fn sat(x: f64) -> f64 {
    if !x.is_finite() {
        return 0.0;
    }
    let a = x.abs();
    if a <= 1.0 {
        return x;
    }
    let over = a - 1.0;
    let y = 1.0 + over / (1.0 + over);
    if x > 0.0 { y } else { -y }
}

fn pct(x: f32) -> f64 {
    if x.is_finite() { clampf(f64::from(x), 0.0, 100.0) / 100.0 } else { 0.0 }
}

fn ms(x: f32) -> f64 {
    if x.is_finite() { f64::from(x) } else { 0.0 }
}

fn hz(x: f32, lo: f64, hi: f64) -> f64 {
    clampf(ms(x), lo, hi)
}

/// 一个 RBJ 低架 / 高架滤波器（湿声 EQ 用）。
#[derive(Clone, Copy)]
struct Shelf {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
    z1: f64,
    z2: f64,
}

impl Shelf {
    fn lowshelf(sr: f64, f: f64, gain_db: f64) -> Self {
        let w = TAU * clampf(f, 10.0, sr * 0.49) / sr;
        let (co, si) = (w.cos(), w.sin());
        let a = 10f64.powf(gain_db / 40.0);
        let alpha = si / 2.0 * 2.0f64.sqrt();
        let two_sqrt_a = 2.0 * a.sqrt() * alpha;
        let b0 = a * ((a + 1.0) - (a - 1.0) * co + two_sqrt_a);
        let b1 = 2.0 * a * ((a - 1.0) - (a + 1.0) * co);
        let b2 = a * ((a + 1.0) - (a - 1.0) * co - two_sqrt_a);
        let a0 = (a + 1.0) + (a - 1.0) * co + two_sqrt_a;
        let a1 = -2.0 * ((a - 1.0) + (a + 1.0) * co);
        let a2 = (a + 1.0) + (a - 1.0) * co - two_sqrt_a;
        Self { b0: b0 / a0, b1: b1 / a0, b2: b2 / a0, a1: a1 / a0, a2: a2 / a0, z1: 0.0, z2: 0.0 }
    }
    fn highshelf(sr: f64, f: f64, gain_db: f64) -> Self {
        let w = TAU * clampf(f, 10.0, sr * 0.49) / sr;
        let (co, si) = (w.cos(), w.sin());
        let a = 10f64.powf(gain_db / 40.0);
        let alpha = si / 2.0 * 2.0f64.sqrt();
        let two_sqrt_a = 2.0 * a.sqrt() * alpha;
        let b0 = a * ((a + 1.0) + (a - 1.0) * co + two_sqrt_a);
        let b1 = -2.0 * a * ((a - 1.0) + (a + 1.0) * co);
        let b2 = a * ((a + 1.0) + (a - 1.0) * co - two_sqrt_a);
        let a0 = (a + 1.0) - (a - 1.0) * co + two_sqrt_a;
        let a1 = 2.0 * ((a - 1.0) - (a + 1.0) * co);
        let a2 = (a + 1.0) - (a - 1.0) * co - two_sqrt_a;
        Self { b0: b0 / a0, b1: b1 / a0, b2: b2 / a0, a1: a1 / a0, a2: a2 / a0, z1: 0.0, z2: 0.0 }
    }
    fn process(&mut self, x: f64) -> f64 {
        let y = self.b0 * x + self.z1;
        self.z1 = self.b1 * x - self.a1 * y + self.z2;
        self.z2 = self.b2 * x - self.a2 * y;
        y
    }
    fn reset(&mut self) {
        self.z1 = 0.0;
        self.z2 = 0.0;
    }
}

/// 老式板式混响。
pub struct VintageVerb {
    rate: f64,

    pre_buf: [Vec<f64>; 2],
    pre_at: [usize; 2],
    pre_now: f64,
    pre_to: f64,

    comb_buf: [Vec<f64>; 2],
    comb_at: [usize; 2],
    comb_len: [f64; 2],
    fb_now: f64,
    fb_to: f64,

    ap_buf: [[Vec<f64>; 4]; 2],
    ap_at: [[usize; 4]; 2],
    ap_len: [[f64; 4]; 2],

    lp: [f64; 2],
    lp_now: f64,
    lp_to: f64,
    hp: [f64; 2],
    hp_a_now: f64,
    hp_a_to: f64,

    ls_l: Shelf,
    ls_r: Shelf,
    hs_l: Shelf,
    hs_r: Shelf,

    early_env: f64,
    early_atk: f64,
    early_rel: f64,

    early_now: f64,
    early_to: f64,
    late_now: f64,
    late_to: f64,

    mod_now: f64,
    mod_to: f64,
    lfo: f64,
    lfo_hz: f64,

    size_now: f64,
    size_to: f64,

    gain_now: f64,
    gain_to: f64,

    mix_now: f64,
    mix_to: f64,

    snap: bool,
}

impl VintageVerb {
    pub fn new(rate: f64) -> Self {
        let mut v = Self {
            rate: FALLBACK_RATE,
            pre_buf: [Vec::new(), Vec::new()],
            pre_at: [0; 2],
            pre_now: 0.0,
            pre_to: 0.0,
            comb_buf: [Vec::new(), Vec::new()],
            comb_at: [0; 2],
            comb_len: [COMB_MS[0] * 0.001 * FALLBACK_RATE, COMB_MS[1] * 0.001 * FALLBACK_RATE],
            fb_now: MODES[0].0,
            fb_to: MODES[0].0,
            ap_buf: std::array::from_fn(|_| std::array::from_fn(|_| Vec::new())),
            ap_at: [[0; 4]; 2],
            ap_len: [[1.0; 4]; 2],
            lp: [0.0; 2],
            lp_now: 0.5,
            lp_to: 0.5,
            hp: [0.0; 2],
            hp_a_now: 0.5,
            hp_a_to: 0.5,
            ls_l: Shelf::lowshelf(FALLBACK_RATE, 400.0, 0.0),
            ls_r: Shelf::lowshelf(FALLBACK_RATE, 400.0, 0.0),
            hs_l: Shelf::highshelf(FALLBACK_RATE, 8000.0, 0.0),
            hs_r: Shelf::highshelf(FALLBACK_RATE, 8000.0, 0.0),
            early_env: 0.0,
            early_atk: 0.0,
            early_rel: 0.0,
            early_now: 1.0,
            early_to: 1.0,
            late_now: 1.0,
            late_to: 1.0,
            mod_now: 0.0,
            mod_to: 0.0,
            lfo: 0.0,
            lfo_hz: 0.3,
            size_now: 1.0,
            size_to: 1.0,
            gain_now: WET,
            gain_to: WET,
            mix_now: 0.0,
            mix_to: 0.0,
            snap: true,
        };
        v.set_sample_rate(rate);
        v
    }

    pub fn set_sample_rate(&mut self, rate: f64) {
        let r = if rate.is_finite() && rate > 0.0 { clampf(rate, MIN_RATE, MAX_RATE) } else { FALLBACK_RATE };
        self.rate = r;
        let pre = ((MAX_PRE_MS * 0.001 * r).ceil() as usize).saturating_add(4).max(8);
        let comb = (((COMB_MS[1] + MAX_MOD_MS) * 0.001 * r).ceil() as usize).saturating_add(4).max(8);
        self.pre_buf = std::array::from_fn(|_| vec![0.0; pre]);
        self.comb_buf = std::array::from_fn(|_| vec![0.0; comb]);
        self.comb_len = [COMB_MS[0] * 0.001 * r, COMB_MS[1] * 0.001 * r];
        self.ap_buf = std::array::from_fn(|ch: usize| {
            std::array::from_fn(|k: usize| {
                let n = (AP_MS[ch][k] * 0.001 * r * SIZE_MAX).ceil() as usize;
                vec![0.0; n.saturating_add(4).max(8)]
            })
        });
        self.ap_len = std::array::from_fn(|ch: usize| std::array::from_fn(|k: usize| AP_MS[ch][k] * 0.001 * r));
        self.hp_a_to = (-TAU * 110.0 / r).exp();
        self.hp_a_now = self.hp_a_to;
        self.reset();
    }

    pub fn reset(&mut self) {
        for b in &mut self.pre_buf {
            b.fill(0.0);
        }
        for b in &mut self.comb_buf {
            b.fill(0.0);
        }
        for ch in 0..2 {
            for k in 0..4 {
                self.ap_buf[ch][k].fill(0.0);
            }
        }
        self.pre_at = [0; 2];
        self.comb_at = [0; 2];
        self.ap_at = [[0; 4]; 2];
        self.lp = [0.0; 2];
        self.hp = [0.0; 2];
        self.ls_l.reset();
        self.ls_r.reset();
        self.hs_l.reset();
        self.hs_r.reset();
        self.lfo = 0.0;
        self.early_env = 0.0;
        self.snap = true;
    }

    /// 处理一块。17 个参数顺序：decay, size, mod_depth, mod_rate, high_cut, low_cut, color, predelay, mix,
    /// highfreq, highshelf, bassfreq, bassmult, attack, early, late, mode。
    #[allow(clippy::too_many_arguments)]
    pub fn process(
        &mut self,
        left: &mut [f32],
        right: &mut [f32],
        decay: f32,
        size: f32,
        mod_depth: f32,
        mod_rate: f32,
        high_cut: f32,
        low_cut: f32,
        color: f32,
        predelay: f32,
        mix: f32,
        highfreq: f32,
        highshelf: f32,
        bassfreq: f32,
        bassmult: f32,
        attack: f32,
        early: f32,
        late: f32,
        mode: f32,
    ) {
        let n = left.len().min(right.len());
        if n == 0 {
            return;
        }
        let rate = self.rate;

        let color_i = clampf(f64::from(color), 0.0, 2.0).floor() as usize;
        let dark = COLOR_DARK[color_i];
        let modmul = COLOR_MOD[color_i];
        let mode_i = clampf(f64::from(mode), 0.0, 5.0).floor() as usize;
        let (mfb_lo, mfb_hi, map_scale) = MODES[mode_i];

        self.fb_to = mfb_lo + (mfb_hi - mfb_lo) * pct(decay);
        self.mod_to = pct(mod_depth) * modmul * MAX_MOD_MS * 0.001 * rate;
        let pre_cap = self.pre_buf[0].len().saturating_sub(3) as f64;
        self.pre_to = clampf(ms(predelay), 0.0, MAX_PRE_MS) * 0.001 * rate;
        self.pre_to = clampf(self.pre_to, 0.0, pre_cap);
        self.mix_to = pct(mix);
        self.size_to = (SIZE_MIN + (SIZE_MAX - SIZE_MIN) * pct(size)) * map_scale;
        let cut = CUT_MIN * (CUT_MAX / CUT_MIN).powf(pct(high_cut)) * dark;
        self.lp_to = clampf((-TAU * cut / rate).exp(), 0.0, 1.0);
        let hp_hz = HP_MIN * (HP_MAX / HP_MIN).powf(pct(low_cut));
        self.hp_a_to = clampf((-TAU * hp_hz / rate).exp(), 0.0, 1.0);
        let lfo_hz = MOD_HZ_MIN * (MOD_HZ_MAX / MOD_HZ_MIN).powf(pct(mod_rate));
        self.gain_to = WET * (1.0 - self.fb_to * self.fb_to).max(0.0).sqrt();
        self.early_to = pct(early);
        self.late_to = pct(late);

        let atk_ms = 5.0 + pct(attack) * 500.0;
        self.early_atk = (-1.0 / (atk_ms.max(1.0) * 0.001 * rate).max(1.0)).exp();
        self.early_rel = (-1.0 / (0.030 * rate).max(1.0)).exp();

        let hf = hz(highfreq, 2000.0, 20000.0);
        let hs_db = clampf(f64::from(highshelf), -24.0, 0.0);
        let bf = hz(bassfreq, 50.0, 1000.0);
        let bm_db = clampf(f64::from(bassmult), -12.0, 12.0);
        self.ls_l = Shelf::lowshelf(rate, bf, bm_db);
        self.ls_r = Shelf::lowshelf(rate, bf, bm_db);
        self.hs_l = Shelf::highshelf(rate, hf, hs_db);
        self.hs_r = Shelf::highshelf(rate, hf, hs_db);

        if self.snap {
            self.snap = false;
            self.fb_now = self.fb_to;
            self.mod_now = self.mod_to;
            self.pre_now = self.pre_to;
            self.mix_now = self.mix_to;
            self.lp_now = self.lp_to;
            self.hp_a_now = self.hp_a_to;
            self.gain_now = self.gain_to;
            self.size_now = self.size_to;
            self.lfo_hz = lfo_hz;
            self.early_now = self.early_to;
            self.late_now = self.late_to;
        }

        let k = 1.0 - (-1.0 / (SMOOTH_S * rate)).exp();

        for i in 0..n {
            self.fb_now += (self.fb_to - self.fb_now) * k;
            self.mod_now += (self.mod_to - self.mod_now) * k;
            self.pre_now += (self.pre_to - self.pre_now) * k;
            self.mix_now += (self.mix_to - self.mix_now) * k;
            self.lp_now += (self.lp_to - self.lp_now) * k;
            self.hp_a_now += (self.hp_a_to - self.hp_a_now) * k;
            self.lfo_hz += (lfo_hz - self.lfo_hz) * k;
            self.gain_now += (self.gain_to - self.gain_now) * k;
            self.size_now += (self.size_to - self.size_now) * k;
            self.early_now += (self.early_to - self.early_now) * k;
            self.late_now += (self.late_to - self.late_now) * k;

            let lfo_l = (TAU * self.lfo).sin();
            let lfo_r = (TAU * self.lfo).cos();
            self.lfo += self.lfo_hz / rate;
            if self.lfo >= 1.0 {
                self.lfo -= 1.0;
            }

            let dry_l = sane(f64::from(left[i]));
            let dry_r = sane(f64::from(right[i]));

            let level = dry_l.abs().max(dry_r.abs());
            self.early_env = if level > self.early_env {
                level + (self.early_env - level) * self.early_atk
            } else {
                level + (self.early_env - level) * self.early_rel
            };

            let wet_l = self.channel(0, dry_l, lfo_l);
            let wet_r = self.channel(1, dry_r, lfo_r);
            let m = self.mix_now;
            left[i] = (dry_l + (wet_l - dry_l) * m) as f32;
            right[i] = (dry_r + (wet_r - dry_r) * m) as f32;
        }
    }

    /// 一个声道的一整条链：预延迟 → 低切 → 梳状（早）→ 4 全通（晚）→ 早/晚混合 → 阻尼低通 → 低架 → 高架。
    fn channel(&mut self, ch: usize, x: f64, lfo: f64) -> f64 {
        let fb = self.fb_now;

        let plen = self.pre_buf[ch].len();
        if plen < 4 {
            return x;
        }
        let pw = self.pre_at[ch] % plen;
        self.pre_buf[ch][pw] = x;
        let d = clampf(self.pre_now, 0.0, (plen - 2) as f64);
        let at = (pw as f64 - d).rem_euclid(plen as f64);
        let i0 = (at.floor() as usize).min(plen - 1);
        let frac = at - i0 as f64;
        let a = self.pre_buf[ch][i0];
        let b = self.pre_buf[ch][(i0 + 1) % plen];
        let delayed = a + (b - a) * frac;
        self.pre_at[ch] = (pw + 1) % plen;

        let low = self.hp[ch] + (delayed - self.hp[ch]) * self.hp_a_now;
        self.hp[ch] = flush(low);
        let delayed = delayed - low;

        let cn = self.comb_buf[ch].len();
        if cn < 8 {
            return delayed;
        }
        let cw = self.comb_at[ch] % cn;
        let len = clampf(self.comb_len[ch] + self.mod_now * lfo, 1.0, (cn - 2) as f64);
        let at = (cw as f64 - len).rem_euclid(cn as f64);
        let ci = (at.floor() as usize).min(cn - 1);
        let cf = at - ci as f64;
        let y = self.comb_buf[ch][ci] * (1.0 - cf) + self.comb_buf[ch][(ci + 1) % cn] * cf;
        let y = flush(y);
        self.comb_buf[ch][cw] = flush(sat(x + y * fb));
        self.comb_at[ch] = (cw + 1) % cn;

        let mut s = y;
        for k in 0..4 {
            let an = self.ap_buf[ch][k].len();
            if an < 4 {
                continue;
            }
            let aw = self.ap_at[ch][k] % an;
            let len = clampf(self.ap_len[ch][k] * self.size_now, 1.0, (an - 2) as f64);
            let at = (aw as f64 - len).rem_euclid(an as f64);
            let i0 = (at.floor() as usize).min(an - 1);
            let frac = at - i0 as f64;
            let d = self.ap_buf[ch][k][i0] * (1.0 - frac) + self.ap_buf[ch][k][(i0 + 1) % an] * frac;
            let v = s + AP_G * d;
            self.ap_buf[ch][k][aw] = flush(v);
            self.ap_at[ch][k] = (aw + 1) % an;
            s = d - AP_G * v;
        }

        // 早 / 晚反射按 Early / Late 混合（早反射乘起音包络）。
        let early = y * self.early_now * self.early_env;
        let late = s * self.late_now;
        let s = early + late;

        // 阻尼低通
        let y = self.lp[ch] * self.lp_now + s * (1.0 - self.lp_now);
        self.lp[ch] = flush(y);

        // 低架 → 高架
        let y = if ch == 0 { self.ls_l.process(y) } else { self.ls_r.process(y) };
        let y = if ch == 0 { self.hs_l.process(y) } else { self.hs_r.process(y) };

        flush(y * self.gain_now)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 干湿比 0 时就是直通。
    #[test]
    fn zero_mix_is_a_passthrough() {
        let mut v = VintageVerb::new(48_000.0);
        v.reset();
        let n = 1_024;
        let input: Vec<f32> = (0..n).map(|i| (i as f32 * 0.013).sin() * 0.5).collect();
        let (mut left, mut right) = (input.clone(), input.clone());
        v.process(&mut left, &mut right, 55.0, 50.0, 30.0, 50.0, 55.0, 30.0, 1.0, 15.0, 0.0, 8000.0, 0.0, 700.0, 0.0, 0.0, 100.0, 100.0, 0.0);
        assert_eq!(left, input);
        assert_eq!(right, input);
    }

    /// 一个脉冲之后留得下尾巴。
    #[test]
    fn an_impulse_rings_on() {
        let mut v = VintageVerb::new(48_000.0);
        v.reset();
        let n = 48_000;
        let (mut left, mut right) = (vec![0.0f32; n], vec![0.0f32; n]);
        left[0] = 1.0;
        right[0] = 1.0;
        v.process(&mut left, &mut right, 80.0, 60.0, 30.0, 50.0, 60.0, 50.0, 1.0, 0.0, 100.0, 8000.0, 0.0, 700.0, 0.0, 0.0, 100.0, 100.0, 0.0);

        let energy = |s: &[f32]| s.iter().map(|x| x.abs()).sum::<f32>();
        let early = energy(&left[..2_400]);
        let late = energy(&left[n - 2_400..]);
        assert!(left.iter().chain(right.iter()).all(|x| x.is_finite()), "脉冲响应里出现了 NaN / inf");
        assert!(early > 1e-4, "脉冲之后一段没有声音：{early}");
        assert!(late > 1e-7, "0.95 s 之后尾巴已经没了：{late}");
        assert!(late < early, "尾巴没有衰减：{early} → {late}");
    }

    /// 调制扫到底也不炸。
    #[test]
    fn modulation_never_blows_up_or_clicks() {
        let mut v = VintageVerb::new(48_000.0);
        v.reset();
        let n = 24_000;
        let (mut left, mut right) = (vec![0.0f32; n], vec![0.0f32; n]);
        for i in 0..n {
            let s = (std::f32::consts::TAU * 440.0 * i as f32 / 48_000.0).sin() * 0.25;
            left[i] = s;
            right[i] = s;
        }
        let mut done = 0;
        for (b, chunk) in left.chunks_mut(64).enumerate() {
            let start = b * 64;
            let end = (start + chunk.len()).min(n);
            let m = (b as f32 * 8.0).min(100.0);
            v.process(chunk, &mut right[start..end], 70.0, 60.0, m, 50.0, 70.0, 50.0, 1.0, 20.0, 50.0, 8000.0, 0.0, 700.0, 0.0, 0.0, 100.0, 100.0, 0.0);
            done = end;
        }
        assert_eq!(done, n);
        assert!(left.iter().chain(right.iter()).all(|x| x.is_finite()), "调制之后出现了 NaN / inf");
        let peak = left.iter().chain(right.iter()).fold(0.0f32, |m, x| m.max(x.abs()));
        assert!(peak < 2.0, "输出涨到了 {peak}");
        let jump = left.windows(2).fold(0.0f32, |m, pair| m.max((pair[1] - pair[0]).abs()));
        assert!(jump < 0.2, "样点之间跳了 {jump}，这是爆音");
    }
}
