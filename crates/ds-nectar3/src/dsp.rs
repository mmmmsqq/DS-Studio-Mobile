//! DS Nectar 3 的 DSP：人声链。
//!
//! 信号流：高通 → 3 段 EQ → COMP 1 → COMP 2（并联）→ 去齿 → 门限 → 饱和 → 音高修正 / Formant / 和声 →
//! 延迟 → 混响 → Pan/Width → ALM 限幅（ALM TARGET 阈值 + CEILING 硬上限）→ 总 Mix。
//!
//! 音高修正用自相关做单音检测（降到约 12 kHz 再算），再用两抽头 Hann 交叉淡化的颗粒移调器做变调和修正；
//! `strength` 决定修正到调内音的程度，`speed` 是移调比例的跟随时间（ms）；`key` 决定调式（0 = 半音阶，
//! 1..12 = C..B 大调，13..24 = C..B 小调）；`calib` 是 A4 的校准频率。`formant` / `form_scale` 驱动一个三段
//! 共振峰滤波器组（中心随 formant 的半音比例移动），`harmony` 把输入再送进三个移调 + 短延迟的声部（-12 /
//! 三度 / 五度，按调式选大三度或小三度，左右摆开）。
//!
//! 电平表：`Meters::set` 写输入 / 输出峰值（dBFS）；`Meters::set_bands` 的三段字段被借用来传音高读数
//! （`band_in[0]` = 检测到的 Hz，`band_in[1]` = 音分偏差，`band_in[2]` = 当前修正的半音数），PITCH 页的
//! 音高刻度条读它们。

use std::sync::Arc;

use ds_kit::Meters;

/// 参数个数（= `ds_kit::MAX`）。
pub const N: usize = 32;

pub const HP: usize = 0;
pub const DEESSF: usize = 1;
pub const DEESS: usize = 2;
pub const THRESH: usize = 3;
pub const RATIO: usize = 4;
pub const EQL: usize = 5;
pub const EQM: usize = 6;
pub const EQH: usize = 7;
pub const SAT: usize = 8;
pub const REV: usize = 9;
pub const DLY: usize = 10;
pub const FB: usize = 11;
pub const DLYMIX: usize = 12;
pub const MIX: usize = 13;
pub const TRANSPOSE: usize = 14;
pub const STRENGTH: usize = 15;
pub const SPEED: usize = 16;
pub const FORMANT: usize = 17;
pub const FORM_SCALE: usize = 18;
pub const CALIB: usize = 19;
pub const KEY: usize = 20;
pub const COMP_ATTACK: usize = 21;
pub const COMP_RELEASE: usize = 22;
pub const COMP_MAKEUP: usize = 23;
pub const COMP2: usize = 24;
pub const GATE: usize = 25;
pub const HARMONY: usize = 26;
pub const ALM_TARGET: usize = 27;
pub const ALM_CEILING: usize = 28;
pub const PAN: usize = 29;
pub const WIDTH: usize = 30;
pub const MODULE: usize = 31;

const TAU: f64 = std::f64::consts::TAU;

fn clampf(x: f64, lo: f64, hi: f64) -> f64 {
    if x.is_finite() { x.clamp(lo, hi) } else { lo }
}

fn db_to_lin(db: f64) -> f64 {
    10f64.powf(db / 20.0)
}

/// 线性幅度换 dBFS（静音兜底 -120）。
fn lin_to_db(x: f64) -> f64 {
    if x > 1e-9 { 20.0 * x.log10() } else { -120.0 }
}

// ---------------------------------------------------------------------------------------------------------------
// 双二阶滤波器（RBJ cookbook）

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Biquad {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
    z1: f64,
    z2: f64,
}

impl Biquad {
    fn norm(b0: f64, b1: f64, b2: f64, a0: f64, a1: f64, a2: f64) -> Self {
        Self { b0: b0 / a0, b1: b1 / a0, b2: b2 / a0, a1: a1 / a0, a2: a2 / a0, z1: 0.0, z2: 0.0 }
    }

    /// 只换系数，保留滤波器状态（参数在播放中变化时不打嗝）。
    pub(crate) fn copy_coeffs(&mut self, o: &Biquad) {
        self.b0 = o.b0;
        self.b1 = o.b1;
        self.b2 = o.b2;
        self.a1 = o.a1;
        self.a2 = o.a2;
    }

    fn w0(sr: f64, f: f64) -> (f64, f64) {
        let w = TAU * clampf(f, 10.0, sr * 0.49) / sr;
        (w.cos(), w.sin())
    }

    pub(crate) fn lowpass(sr: f64, f: f64, q: f64) -> Self {
        let (co, si) = Self::w0(sr, f);
        let al = si / (2.0 * q.max(0.001));
        Self::norm((1.0 - co) / 2.0, 1.0 - co, (1.0 - co) / 2.0, 1.0 + al, -2.0 * co, 1.0 - al)
    }

    pub(crate) fn highpass(sr: f64, f: f64, q: f64) -> Self {
        let (co, si) = Self::w0(sr, f);
        let al = si / (2.0 * q.max(0.001));
        Self::norm((1.0 + co) / 2.0, -(1.0 + co), (1.0 + co) / 2.0, 1.0 + al, -2.0 * co, 1.0 - al)
    }

    pub(crate) fn peaking(sr: f64, f: f64, q: f64, gain_db: f64) -> Self {
        let (co, si) = Self::w0(sr, f);
        let al = si / (2.0 * q.max(0.001));
        let a = 10f64.powf(gain_db / 40.0);
        Self::norm(1.0 + al * a, -2.0 * co, 1.0 - al * a, 1.0 + al / a, -2.0 * co, 1.0 - al / a)
    }

    pub(crate) fn lowshelf(sr: f64, f: f64, gain_db: f64) -> Self {
        let (co, si) = Self::w0(sr, f);
        let a = 10f64.powf(gain_db / 40.0);
        let al = si / 2.0 * 2.0f64.sqrt();
        let tsa = 2.0 * a.sqrt() * al;
        Self::norm(
            a * ((a + 1.0) - (a - 1.0) * co + tsa),
            2.0 * a * ((a - 1.0) - (a + 1.0) * co),
            a * ((a + 1.0) - (a - 1.0) * co - tsa),
            (a + 1.0) + (a - 1.0) * co + tsa,
            -2.0 * ((a - 1.0) + (a + 1.0) * co),
            (a + 1.0) + (a - 1.0) * co - tsa,
        )
    }

    pub(crate) fn highshelf(sr: f64, f: f64, gain_db: f64) -> Self {
        let (co, si) = Self::w0(sr, f);
        let a = 10f64.powf(gain_db / 40.0);
        let al = si / 2.0 * 2.0f64.sqrt();
        let tsa = 2.0 * a.sqrt() * al;
        Self::norm(
            a * ((a + 1.0) + (a - 1.0) * co + tsa),
            -2.0 * a * ((a - 1.0) + (a + 1.0) * co),
            a * ((a + 1.0) + (a - 1.0) * co - tsa),
            (a + 1.0) - (a - 1.0) * co + tsa,
            2.0 * ((a - 1.0) - (a + 1.0) * co),
            (a + 1.0) - (a - 1.0) * co - tsa,
        )
    }

    pub(crate) fn bandpass(sr: f64, f: f64, q: f64) -> Self {
        let (co, si) = Self::w0(sr, f);
        let al = si / (2.0 * q.max(0.001));
        Self::norm(al, 0.0, -al, 1.0 + al, -2.0 * co, 1.0 - al)
    }

    #[inline]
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

    /// 频响幅度（给 EQ 页画曲线用）。
    pub(crate) fn mag(&self, sr: f64, f: f64) -> f64 {
        let w = TAU * f / sr;
        let (c1, s1) = (w.cos(), w.sin());
        let (c2, s2) = ((2.0 * w).cos(), (2.0 * w).sin());
        let nr = self.b0 + self.b1 * c1 + self.b2 * c2;
        let ni = -(self.b1 * s1 + self.b2 * s2);
        let dr = 1.0 + self.a1 * c1 + self.a2 * c2;
        let di = -(self.a1 * s1 + self.a2 * s2);
        ((nr * nr + ni * ni) / (dr * dr + di * di).max(1e-30)).sqrt()
    }
}

// ---------------------------------------------------------------------------------------------------------------
// 延迟线（带分数延迟读取）

struct Line {
    b: Vec<f32>,
    w: usize,
}

impl Line {
    fn new(n: usize) -> Self {
        Self { b: vec![0.0; n.max(2)], w: 0 }
    }
    fn push(&mut self, x: f32) {
        self.b[self.w] = x;
        self.w = (self.w + 1) % self.b.len();
    }
    fn at(&self, d: usize) -> f32 {
        let n = self.b.len();
        self.b[(self.w + n - (d % n)) % n]
    }
    fn read(&self, d: f64) -> f32 {
        let d = d.max(0.0);
        let i = d.floor() as usize;
        let f = (d - i as f64) as f32;
        let a = self.at(i);
        let b = self.at(i + 1);
        a + (b - a) * f
    }
    fn clear(&mut self) {
        self.b.iter_mut().for_each(|x| *x = 0.0);
        self.w = 0;
    }
}

// ---------------------------------------------------------------------------------------------------------------
// 包络 / 压缩器

#[derive(Clone, Copy, Debug, Default)]
struct Env {
    env: f64,
    atk: f64,
    rel: f64,
}

impl Env {
    fn times(&mut self, sr: f64, atk_ms: f64, rel_ms: f64) {
        self.atk = (-1.0 / (atk_ms.max(0.05) * 0.001 * sr).max(1.0)).exp();
        self.rel = (-1.0 / (rel_ms.max(0.05) * 0.001 * sr).max(1.0)).exp();
    }
    #[inline]
    fn follow(&mut self, level: f64) -> f64 {
        let c = if level > self.env { self.atk } else { self.rel };
        self.env = level + (self.env - level) * c;
        self.env
    }
    fn reset(&mut self) {
        self.env = 0.0;
    }
}

/// 带 6 dB 软拐点的压缩器；返回线性增益。
#[inline]
fn comp_gain(env: f64, thresh_db: f64, ratio: f64) -> f64 {
    let db = if env > 1e-9 { 20.0 * env.log10() } else { -120.0 };
    let over = db - thresh_db;
    let k = 6.0;
    let slope = 1.0 / ratio.max(1.0) - 1.0;
    let gr = if over * 2.0 <= -k {
        0.0
    } else if over * 2.0 < k {
        slope * (over + k / 2.0).powi(2) / (2.0 * k)
    } else {
        slope * over
    };
    10f64.powf(gr / 20.0)
}

// ---------------------------------------------------------------------------------------------------------------
// 颗粒移调器（两抽头 Hann 交叉淡化）

struct Shifter {
    buf: Vec<f32>,
    w: usize,
    phase: f64,
    win: f64,
}

impl Shifter {
    fn new(sr: f64) -> Self {
        let win = (sr * 0.030).round().max(64.0);
        let n = (2.0 * win) as usize + 8;
        Self { buf: vec![0.0; n], w: 0, phase: 0.0, win }
    }
    fn reset(&mut self) {
        self.buf.iter_mut().for_each(|x| *x = 0.0);
        self.w = 0;
        self.phase = 0.0;
    }
    #[inline]
    fn tap(&self, d: f64) -> f64 {
        let n = self.buf.len();
        let i = d.floor() as usize;
        let f = d - i as f64;
        let a = self.buf[(self.w + n - (i % n)) % n] as f64;
        let b = self.buf[(self.w + n - ((i + 1) % n)) % n] as f64;
        a + (b - a) * f
    }
    #[inline]
    fn process(&mut self, x: f64, ratio: f64) -> f64 {
        self.buf[self.w] = x as f32;
        let p1 = self.phase;
        let p2 = (p1 + 0.5).fract();
        let g1 = 0.5 - 0.5 * (TAU * p1).cos();
        let g2 = 0.5 - 0.5 * (TAU * p2).cos();
        let y = g1 * self.tap(p1 * self.win) + g2 * self.tap(p2 * self.win);
        let ph = self.phase + (1.0 - ratio) / self.win;
        self.phase = ph - ph.floor();
        self.w = (self.w + 1) % self.buf.len();
        y
    }
}

// ---------------------------------------------------------------------------------------------------------------
// 音高检测（自相关，单音）

struct PitchDetect {
    ratio: usize,
    ds: f64,
    acc: f64,
    cnt: usize,
    buf: Vec<f32>,
    w: usize,
    win: usize,
    hop: usize,
    since: usize,
    r: Vec<f64>,
    /// 检测到的基频（Hz，0 = 没有）。
    f0: f64,
    /// 相对最近半音的偏差（音分）。
    cents: f64,
    /// 当前要修正的半音数（已经乘了 strength）。
    corr: f64,
    /// 连续无效帧计数：静音或清音很快回到未检测状态。
    miss: usize,
    /// 重采样用的低通（抗混叠）。
    lp_l: Biquad,
    lp_r: Biquad,
}

impl PitchDetect {
    fn new(sr: f64) -> Self {
        let ratio = ((sr / 12000.0).round() as usize).max(1);
        let ds = sr / ratio as f64;
        let win = ((0.045 * ds) as usize).max(128);
        let size = (win + (ds / 55.0) as usize + 8).next_power_of_two();
        Self {
            ratio,
            ds,
            acc: 0.0,
            cnt: 0,
            buf: vec![0.0; size],
            w: 0,
            win,
            hop: (win / 2).max(64),
            since: 0,
            r: vec![0.0; 512],
            f0: 0.0,
            cents: 0.0,
            corr: 0.0,
            miss: 0,
            lp_l: Biquad::lowpass(sr, 5000.0, 0.707),
            lp_r: Biquad::lowpass(sr, 5000.0, 0.707),
        }
    }
    fn reset(&mut self) {
        self.buf.iter_mut().for_each(|x| *x = 0.0);
        self.w = 0;
        self.acc = 0.0;
        self.cnt = 0;
        self.since = 0;
        self.f0 = 0.0;
        self.cents = 0.0;
        self.corr = 0.0;
        self.miss = 0;
        self.lp_l.reset();
        self.lp_r.reset();
    }

    /// 喂一个立体声采样；每半个窗口算一次自相关。
    #[inline]
    fn feed(&mut self, l: f64, r: f64, calib: f64, key: i32, strength: f64) {
        let m = 0.5 * (self.lp_l.process(l) + self.lp_r.process(r));
        self.acc += m;
        self.cnt += 1;
        if self.cnt < self.ratio {
            return;
        }
        let s = (self.acc / self.ratio as f64) as f32;
        self.acc = 0.0;
        self.cnt = 0;
        self.buf[self.w] = s;
        self.w = (self.w + 1) % self.buf.len();
        self.since += 1;
        if self.since >= self.hop {
            self.since = 0;
            self.detect(calib, key, strength);
        }
    }

    fn detect(&mut self, calib: f64, key: i32, strength: f64) {
        let n = self.buf.len();
        let win = self.win.min(1024);
        // 最近 win 个采样，按时间顺序复制到栈上的窗口里（实时线程不作分配）。
        let mut x = [0.0f32; 1024];
        for (i, slot) in x.iter_mut().take(win).enumerate() {
            *slot = self.buf[(self.w + n - win + i) % n];
        }
        let mut energy = 0.0f64;
        for &v in x.iter().take(win) {
            energy += (v as f64) * (v as f64);
        }
        if energy / win as f64 <= 1e-7 {
            self.silence();
            return;
        }
        let min_lag = ((self.ds / 1000.0) as usize).max(4);
        let max_lag = ((self.ds / 60.0) as usize).min((win / 2).max(min_lag + 2));
        let count = (max_lag - min_lag + 1).min(self.r.len());
        let mut best = 0.0f64;
        let mut best_i = 0usize;
        for k in 0..count {
            let lag = min_lag + k;
            let (mut sum, mut e1, mut e2) = (0.0, 0.0, 0.0);
            for i in 0..win - lag {
                let a = x[i] as f64;
                let b = x[i + lag] as f64;
                sum += a * b;
                e1 += a * a;
                e2 += b * b;
            }
            let r = if e1 > 1e-12 && e2 > 1e-12 { sum / (e1 * e2).sqrt() } else { 0.0 };
            self.r[k] = r;
            if r > best {
                best = r;
                best_i = k;
            }
        }
        if best < 0.55 {
            self.miss += 1;
            if self.miss > 3 {
                self.silence();
            }
            return;
        }
        // 倍频误判：在最高峰之前找第一个超过 0.93 倍峰值的峰（更高的音）。
        let mut use_i = best_i;
        for k in 1..best_i {
            let r = self.r[k];
            if r >= best * 0.93 && r >= self.r[k - 1] && r >= self.r[k + 1] {
                use_i = k;
                break;
            }
        }
        // 抛物线插值。
        let mut lag = (min_lag + use_i) as f64;
        if use_i > 0 && use_i + 1 < count {
            let (a, b, c) = (self.r[use_i - 1], self.r[use_i], self.r[use_i + 1]);
            let den = a - 2.0 * b + c;
            if den.abs() > 1e-12 {
                lag += 0.5 * (a - c) / den;
            }
        }
        let f0 = self.ds / lag;
        if !(55.0..=1100.0).contains(&f0) {
            self.miss += 1;
            if self.miss > 3 {
                self.silence();
            }
            return;
        }
        self.miss = 0;
        self.f0 = f0;
        let midi = 69.0 + 12.0 * (f0 / calib.max(1.0)).log2();
        self.cents = (midi - midi.round()) * 100.0;
        let target = nearest_scale(midi, key);
        self.corr = ((target - midi) * (strength / 100.0)).clamp(-2.0, 2.0);
    }

    fn silence(&mut self) {
        self.f0 = 0.0;
        self.cents = 0.0;
        self.corr = 0.0;
    }
}

/// 调内最近的半音（MIDI 号）。`key`：0 = 半音阶，1..12 = 大调 C..B，13..24 = 小调 C..B。
pub(crate) fn nearest_scale(midi: f64, key: i32) -> f64 {
    if key <= 0 {
        return midi.round();
    }
    let root = ((key - 1) % 12 + 12) % 12;
    let minor = key > 12;
    let scale: [i32; 7] = if minor { [0, 2, 3, 5, 7, 8, 10] } else { [0, 2, 4, 5, 7, 9, 11] };
    let base = midi.floor() as i32;
    let mut best = midi.round();
    let mut bd = f64::MAX;
    for k in base - 3..=base + 4 {
        let pc = ((k - root) % 12 + 12) % 12;
        if scale.contains(&pc) {
            let d = (k as f64 - midi).abs();
            if d < bd - 1e-9 {
                bd = d;
                best = k as f64;
            }
        }
    }
    best
}

// ---------------------------------------------------------------------------------------------------------------
// 和声声部（移调 + 短延迟 + 声像）

struct HarmonyVoice {
    sh_l: Shifter,
    sh_r: Shifter,
    dl_l: Line,
    dl_r: Line,
    ratio: f64,
    interval: f64,
    pan: f64,
    delay_ms: f64,
}

impl HarmonyVoice {
    fn new(sr: f64, interval: f64, pan: f64, delay_ms: f64) -> Self {
        Self {
            sh_l: Shifter::new(sr),
            sh_r: Shifter::new(sr),
            dl_l: Line::new((sr * 0.1) as usize + 8),
            dl_r: Line::new((sr * 0.1) as usize + 8),
            ratio: 1.0,
            interval,
            pan,
            delay_ms,
        }
    }
    fn reset(&mut self) {
        self.sh_l.reset();
        self.sh_r.reset();
        self.dl_l.clear();
        self.dl_r.clear();
        self.ratio = 1.0;
    }
}

// ---------------------------------------------------------------------------------------------------------------
// 共振峰滤波器组

struct FormantBank {
    l: [Biquad; 3],
    r: [Biquad; 3],
    depth: f64,
    active: bool,
}

impl FormantBank {
    fn new() -> Self {
        Self { l: [Biquad::default(); 3], r: [Biquad::default(); 3], depth: 0.0, active: false }
    }
    fn configure(&mut self, sr: f64, formant_st: f64, form_scale: f64) {
        let ratio = 2f64.powf(formant_st.clamp(-24.0, 24.0) / 12.0);
        let centers = [650.0 * ratio, 1150.0 * ratio, 2600.0 * ratio];
        for i in 0..3 {
            let bp = Biquad::bandpass(sr, centers[i], 2.4);
            self.l[i].copy_coeffs(&bp);
            self.r[i].copy_coeffs(&bp);
        }
        self.active = formant_st.abs() > 0.01 || form_scale > 0.01;
        // form_scale 是「量」，formant 是「移调」；只有 formant 时也给 35% 的默认量，只动 form_scale
        // 时比值是 1（按原共振峰染色），这样两个旋钮各自都能听出变化。
        self.depth = if self.active { 0.35 + 0.55 * (form_scale / 100.0).clamp(0.0, 1.0) } else { 0.0 };
    }
    fn reset(&mut self) {
        for b in &mut self.l {
            b.reset();
        }
        for b in &mut self.r {
            b.reset();
        }
    }
    #[inline]
    fn process(&mut self, l: f64, r: f64) -> (f64, f64) {
        if !self.active {
            return (l, r);
        }
        let d = self.depth;
        let bl = self.l[0].process(l) + self.l[1].process(l) * 0.8 + self.l[2].process(l) * 0.6;
        let br = self.r[0].process(r) + self.r[1].process(r) * 0.8 + self.r[2].process(r) * 0.6;
        (l * (1.0 - d) + bl * d * 1.3, r * (1.0 - d) + br * d * 1.3)
    }
}

// ---------------------------------------------------------------------------------------------------------------
// 整条链

pub struct Chain {
    sr: f64,
    meters: Option<Arc<Meters>>,
    /// 最近的参数副本。
    v: [i32; N],

    // 滤波器
    hp_l: Biquad,
    hp_r: Biquad,
    eq_low_l: Biquad,
    eq_low_r: Biquad,
    eq_mid_l: Biquad,
    eq_mid_r: Biquad,
    eq_high_l: Biquad,
    eq_high_r: Biquad,

    // 压缩
    comp1: Env,
    comp2: Env,
    comp1_thresh: f64,
    comp1_ratio: f64,
    comp1_makeup: f64,
    comp2_amt: f64,

    // 去齿
    deess_hp_l: Biquad,
    deess_hp_r: Biquad,
    deess_env: Env,
    deess_amt: f64,

    // 门限
    gate_env: Env,
    gate_amt: f64,
    gate_gain: f64,

    // 饱和
    sat: f64,

    // 音高
    detect: PitchDetect,
    sh_l: Shifter,
    sh_r: Shifter,
    pitch_ratio: f64,
    speed_coef: f64,
    pitch_on: bool,
    transpose: f64,
    strength: f64,
    formant: FormantBank,

    // 和声
    voices: Vec<HarmonyVoice>,
    harm_amt: f64,
    key: i32,

    // 延迟
    dl: Line,
    dr: Line,
    dly_smp: f64,
    fb: f64,
    dly_mix: f64,

    // 混响
    rev: ds_dsp::Reverb,
    rev_mix: f64,

    // ALM
    alm_target: f64,
    alm_ceiling: f64,
    alm_env: Env,
    alm_gain: f64,

    pan: f64,
    width: f64,
    mix: f64,

    // 临时缓冲（干声 / 输入）
    dry_l: Vec<f64>,
    dry_r: Vec<f64>,

    // 读数
    in_peak: f32,
    out_peak: f32,
    gr_db: f32,
    f0: f32,
    cents: f32,
    corr: f32,
}

impl Chain {
    pub fn new(sr: f64) -> Self {
        let mut s = Self {
            sr,
            meters: None,
            v: [0; N],
            hp_l: Biquad::default(),
            hp_r: Biquad::default(),
            eq_low_l: Biquad::default(),
            eq_low_r: Biquad::default(),
            eq_mid_l: Biquad::default(),
            eq_mid_r: Biquad::default(),
            eq_high_l: Biquad::default(),
            eq_high_r: Biquad::default(),
            comp1: Env::default(),
            comp2: Env::default(),
            comp1_thresh: -18.0,
            comp1_ratio: 3.0,
            comp1_makeup: 0.0,
            comp2_amt: 0.0,
            deess_hp_l: Biquad::default(),
            deess_hp_r: Biquad::default(),
            deess_env: Env::default(),
            deess_amt: 0.0,
            gate_env: Env::default(),
            gate_amt: 0.0,
            gate_gain: 1.0,
            sat: 0.0,
            detect: PitchDetect::new(sr),
            sh_l: Shifter::new(sr),
            sh_r: Shifter::new(sr),
            pitch_ratio: 1.0,
            speed_coef: 0.999,
            pitch_on: false,
            transpose: 0.0,
            strength: 0.0,
            formant: FormantBank::new(),
            voices: Vec::new(),
            harm_amt: 0.0,
            key: 0,
            dl: Line::new(48000),
            dr: Line::new(48000),
            dly_smp: 12000.0,
            fb: 0.3,
            dly_mix: 0.0,
            rev: ds_dsp::Reverb::default(),
            rev_mix: 0.0,
            alm_target: 0.126,
            alm_ceiling: 0.989,
            alm_env: Env::default(),
            alm_gain: 1.0,
            pan: 0.0,
            width: 0.0,
            mix: 1.0,
            dry_l: Vec::new(),
            dry_r: Vec::new(),
            in_peak: 0.0,
            out_peak: 0.0,
            gr_db: 0.0,
            f0: 0.0,
            cents: 0.0,
            corr: 0.0,
        };
        s.rev.set_sample_rate(sr);
        s.build_voices();
        s.configure(&[0; N]);
        s
    }

    fn build_voices(&mut self) {
        // 三个和声声部：低八度、三度、五度。三度的大 / 小在 configure 里按调式选。
        self.voices = vec![
            HarmonyVoice::new(self.sr, -12.0, -0.35, 18.0),
            HarmonyVoice::new(self.sr, 4.0, -0.10, 28.0),
            HarmonyVoice::new(self.sr, 7.0, 0.35, 38.0),
        ];
    }

    pub fn set_meters(&mut self, m: Arc<Meters>) {
        self.meters = Some(m);
    }

    pub fn set_sample_rate(&mut self, sr: f64) {
        self.sr = sr;
        self.detect = PitchDetect::new(sr);
        self.sh_l = Shifter::new(sr);
        self.sh_r = Shifter::new(sr);
        self.formant = FormantBank::new();
        self.rev.set_sample_rate(sr);
        self.build_voices();
        self.dl = Line::new(((sr * 0.25) as usize).next_power_of_two().max(4096));
        self.dr = Line::new(((sr * 0.25) as usize).next_power_of_two().max(4096));
        self.reset();
        let v = self.v;
        self.configure(&v);
    }

    pub fn reset(&mut self) {
        self.hp_l.reset();
        self.hp_r.reset();
        self.eq_low_l.reset();
        self.eq_low_r.reset();
        self.eq_mid_l.reset();
        self.eq_mid_r.reset();
        self.eq_high_l.reset();
        self.eq_high_r.reset();
        self.comp1.reset();
        self.comp2.reset();
        self.deess_hp_l.reset();
        self.deess_hp_r.reset();
        self.deess_env.reset();
        self.gate_env.reset();
        self.gate_gain = 1.0;
        self.detect.reset();
        self.sh_l.reset();
        self.sh_r.reset();
        self.pitch_ratio = 1.0;
        self.formant.reset();
        for v in &mut self.voices {
            v.reset();
        }
        self.dl.clear();
        self.dr.clear();
        self.rev.reset();
        self.alm_env.reset();
        self.alm_gain = 1.0;
        self.in_peak = 0.0;
        self.out_peak = 0.0;
        self.gr_db = 0.0;
        self.f0 = 0.0;
        self.cents = 0.0;
        self.corr = 0.0;
    }

    /// 参数变化：只换系数 / 缓存，不重置状态。
    pub fn configure(&mut self, v: &[i32]) {
        for (i, slot) in self.v.iter_mut().enumerate() {
            *slot = v.get(i).copied().unwrap_or(0);
        }
        let f = |i: usize| self.v[i] as f64;
        let sr = self.sr;

        // 高通
        let hp = Biquad::highpass(sr, f(HP).max(20.0), 0.707);
        self.hp_l.copy_coeffs(&hp);
        self.hp_r.copy_coeffs(&hp);

        // 3 段 EQ
        let low = Biquad::lowshelf(sr, 160.0, f(EQL) / 10.0);
        let mid = Biquad::peaking(sr, 1200.0, 0.9, f(EQM) / 10.0);
        let high = Biquad::highshelf(sr, 6500.0, f(EQH) / 10.0);
        self.eq_low_l.copy_coeffs(&low);
        self.eq_low_r.copy_coeffs(&low);
        self.eq_mid_l.copy_coeffs(&mid);
        self.eq_mid_r.copy_coeffs(&mid);
        self.eq_high_l.copy_coeffs(&high);
        self.eq_high_r.copy_coeffs(&high);

        // 压缩 1
        self.comp1_thresh = f(THRESH) / 10.0;
        self.comp1_ratio = (f(RATIO) / 10.0).max(1.0);
        self.comp1_makeup = db_to_lin(f(COMP_MAKEUP) / 10.0);
        self.comp1.times(sr, f(COMP_ATTACK).max(0.1), f(COMP_RELEASE).max(1.0));
        // 压缩 2（并联）
        self.comp2_amt = (f(COMP2) / 100.0).clamp(0.0, 1.0);
        self.comp2.times(sr, 5.0, 80.0);

        // 去齿
        let dh = Biquad::highpass(sr, f(DEESSF).clamp(1000.0, 14000.0), 0.707);
        self.deess_hp_l.copy_coeffs(&dh);
        self.deess_hp_r.copy_coeffs(&dh);
        self.deess_env.times(sr, 1.0, 60.0);
        self.deess_amt = (f(DEESS) / 100.0).clamp(0.0, 1.0);

        // 门限
        self.gate_env.times(sr, 1.0, 70.0);
        self.gate_amt = (f(GATE) / 100.0).clamp(0.0, 1.0);

        self.sat = (f(SAT) / 100.0).clamp(0.0, 1.0);

        // 音高
        self.transpose = f(TRANSPOSE).clamp(-24.0, 24.0);
        self.strength = (f(STRENGTH) / 100.0).clamp(0.0, 1.0);
        let speed = f(SPEED).max(0.5);
        self.speed_coef = (-1.0 / (speed * 0.001 * sr).max(1.0)).exp();
        self.key = self.v[KEY];
        let formant_st = f(FORMANT) / 10.0;
        self.formant.configure(sr, formant_st, f(FORM_SCALE));
        self.pitch_on = self.strength > 0.0 || self.transpose != 0.0 || self.harm_any() || self.formant.active;
        self.harm_amt = (f(HARMONY) / 100.0).clamp(0.0, 1.0);
        let third = if self.key > 12 { 3.0 } else { 4.0 };
        if let Some(v) = self.voices.get_mut(1) {
            v.interval = third;
        }

        // 延迟
        let d = ((f(DLY) / 1000.0) * sr).max(8.0);
        let need = (d as usize + 8).next_power_of_two().max(1024);
        if self.dl.b.len() < need || (d - self.dly_smp).abs() > 1.0 {
            if self.dl.b.len() != need {
                self.dl = Line::new(need);
                self.dr = Line::new(need);
            }
            self.dly_smp = d;
        }
        self.fb = (f(FB) / 100.0).clamp(0.0, 0.95);
        self.dly_mix = (f(DLYMIX) / 100.0).clamp(0.0, 1.0);

        // 混响
        self.rev_mix = (f(REV) / 100.0).clamp(0.0, 1.0);

        // ALM
        self.alm_target = db_to_lin(f(ALM_TARGET) / 10.0);
        self.alm_ceiling = db_to_lin(f(ALM_CEILING) / 10.0);
        self.alm_env.times(sr, 0.5, 80.0);

        self.pan = (f(PAN) / 100.0).clamp(-1.0, 1.0);
        self.width = (f(WIDTH) / 100.0).clamp(-1.0, 1.0);
        self.mix = (f(MIX) / 100.0).clamp(0.0, 1.0);
    }

    fn harm_any(&self) -> bool {
        self.v[HARMONY] > 0
    }

    pub fn process(&mut self, left: &mut [f32], right: &mut [f32]) {
        let n = left.len().min(right.len());
        if n == 0 {
            return;
        }
        let (sr, sat, transpose, strength) = (self.sr, self.sat, self.transpose, self.strength);
        let calib = self.v[CALIB] as f64;
        let key = self.key;
        let speed_coef = self.speed_coef;
        let comp1_thresh = self.comp1_thresh;
        let comp1_ratio = self.comp1_ratio;
        let comp1_makeup = self.comp1_makeup;
        let comp2_amt = self.comp2_amt;
        let deess_amt = self.deess_amt;
        let gate_amt = self.gate_amt;
        let dly_smp = self.dly_smp;
        let fb = self.fb;
        let dly_mix = self.dly_mix;
        let harm_amt = self.harm_amt;
        let pitch_on = self.pitch_on;
        let formant_on = self.formant.active;

        self.in_peak = left[..n].iter().chain(right[..n].iter()).fold(0.0f32, |m, &x| m.max(x.abs()));
        self.dry_l.clear();
        self.dry_r.clear();
        self.dry_l.extend(left[..n].iter().map(|&x| x as f64));
        self.dry_r.extend(right[..n].iter().map(|&x| x as f64));
        self.gr_db = 0.0;

        for i in 0..n {
            let (xl0, xr0) = (left[i] as f64, right[i] as f64);
            // 高通 + EQ
            let mut xl = self.eq_high_l.process(self.eq_mid_l.process(self.eq_low_l.process(self.hp_l.process(xl0))));
            let mut xr = self.eq_high_r.process(self.eq_mid_r.process(self.eq_low_r.process(self.hp_r.process(xr0))));

            // 压缩 1 + makeup
            let level = xl.abs().max(xr.abs());
            let env1 = self.comp1.follow(level);
            let g1 = comp_gain(env1, comp1_thresh, comp1_ratio);
            if g1 < 0.999 {
                let gr = -20.0 * g1.log10();
                if gr as f32 > self.gr_db {
                    self.gr_db = gr as f32;
                }
            }
            xl *= g1 * comp1_makeup;
            xr *= g1 * comp1_makeup;

            // 压缩 2：并联压缩，固定 -28 dB / 4:1 / +6 dB，按 comp2 混合。
            if comp2_amt > 0.0 {
                let env2 = self.comp2.follow(level);
                let g2 = comp_gain(env2, -28.0, 4.0);
                let yl = xl * g2 * 2.0;
                let yr = xr * g2 * 2.0;
                xl = xl * (1.0 - comp2_amt) + yl * comp2_amt;
                xr = xr * (1.0 - comp2_amt) + yr * comp2_amt;
            }

            // 去齿：高频段超过 -30 dBFS 时压缩高频段。
            if deess_amt > 0.0 {
                let hl = self.deess_hp_l.process(xl);
                let hr = self.deess_hp_r.process(xr);
                let env = self.deess_env.follow(hl.abs().max(hr.abs()));
                let over = if env > 1e-9 { 20.0 * env.log10() + 30.0 } else { 0.0 };
                if over > 0.0 {
                    let gr_db = over * 0.75 * deess_amt;
                    let g = 10f64.powf(-gr_db / 20.0);
                    xl = (xl - hl) + hl * g;
                    xr = (xr - hr) + hr * g;
                }
            }

            // 门限：输入低于 -45 dBFS 时按 gate 的深度关掉；开合平滑。
            if gate_amt > 0.0 {
                let env = self.gate_env.follow(level);
                let thr = 0.005623; // -45 dBFS
                let target = if env < thr { 1.0 - 0.92 * gate_amt } else { 1.0 };
                let c = if target < self.gate_gain { 0.1 } else { 0.9998 };
                self.gate_gain = target + (self.gate_gain - target) * c;
                xl *= self.gate_gain;
                xr *= self.gate_gain;
            }

            // 饱和
            if sat > 0.0 {
                let k = 1.0 + sat * 8.0;
                xl = xl * (1.0 - sat) + (xl * k).tanh() * sat * 0.85;
                xr = xr * (1.0 - sat) + (xr * k).tanh() * sat * 0.85;
            }

            // 音高检测（显示 + 修正量）
            self.detect.feed(xl, xr, calib, key, strength);

            if pitch_on {
                let target = 2f64.powf((transpose + self.detect.corr).clamp(-24.0, 24.0) / 12.0);
                self.pitch_ratio = target + (self.pitch_ratio - target) * speed_coef;
                let ratio = self.pitch_ratio;
                let sl = self.sh_l.process(xl, ratio);
                let sr_ = self.sh_r.process(xr, ratio);
                let mut ol = sl;
                let mut or = sr_;
                // 和声声部从原始（饱和后）信号取。
                if harm_amt > 0.0 {
                    let gain = harm_amt * 0.42;
                    for v in self.voices.iter_mut() {
                        let vt = 2f64.powf((transpose + v.interval).clamp(-36.0, 36.0) / 12.0);
                        v.ratio = vt + (v.ratio - vt) * speed_coef;
                        let vl = v.sh_l.process(xl, v.ratio);
                        let vr = v.sh_r.process(xr, v.ratio);
                        let dl = v.dl_l.read(v.delay_ms * 0.001 * sr) as f64;
                        let dr = v.dl_r.read(v.delay_ms * 0.001 * sr) as f64;
                        v.dl_l.push(vl as f32);
                        v.dl_r.push(vr as f32);
                        let (s, c) = ((v.pan + 1.0) * std::f64::consts::FRAC_PI_4).sin_cos();
                        ol += (dl * c + dr * c * 0.35) * gain;
                        or += (dr * s + dl * s * 0.35) * gain;
                    }
                }
                xl = ol;
                xr = or;
                if formant_on {
                    let (fl, fr) = self.formant.process(xl, xr);
                    xl = fl;
                    xr = fr;
                }
            } else if formant_on {
                let (fl, fr) = self.formant.process(xl, xr);
                xl = fl;
                xr = fr;
            }

            // 延迟
            if dly_mix > 0.0 {
                let dl = self.dl.read(dly_smp) as f64;
                let dr = self.dr.read(dly_smp) as f64;
                self.dl.push((xl + dl * fb) as f32);
                self.dr.push((xr + dr * fb) as f32);
                xl = xl * (1.0 - dly_mix) + dl * dly_mix;
                xr = xr * (1.0 - dly_mix) + dr * dly_mix;
            }

            left[i] = xl as f32;
            right[i] = xr as f32;
        }

        // 混响（块级）
        if self.rev_mix > 0.0 {
            self.rev.process(left, right, 0.6, 0.5, 1.0, self.rev_mix);
        }

        // 输出段：Pan / Width → ALM → Mix
        let mut out_peak = 0.0f32;
        let (pan, width, mix) = (self.pan, self.width, self.mix);
        let alm_target = self.alm_target;
        let alm_ceiling = self.alm_ceiling;
        for i in 0..n {
            let mut xl = left[i] as f64;
            let mut xr = right[i] as f64;
            // width: 中/侧，±100% 对应侧声道 0..2 倍；pan: 平衡。
            if width != 0.0 {
                let m = 0.5 * (xl + xr);
                let s = 0.5 * (xl - xr) * (1.0 + width);
                xl = m + s;
                xr = m - s;
            }
            if pan != 0.0 {
                if pan > 0.0 {
                    xl *= 1.0 - pan;
                } else {
                    xr *= 1.0 + pan;
                }
            }
            // ALM：阈值限幅 + ceiling 硬上限。
            let peak = xl.abs().max(xr.abs());
            let env = self.alm_env.follow(peak);
            let want = if env > alm_target { alm_target / env } else { 1.0 };
            let c = if want < self.alm_gain { self.alm_env.atk } else { self.alm_env.rel };
            self.alm_gain = want + (self.alm_gain - want) * c;
            xl *= self.alm_gain;
            xr *= self.alm_gain;
            xl = xl.clamp(-alm_ceiling, alm_ceiling);
            xr = xr.clamp(-alm_ceiling, alm_ceiling);
            // 总 Mix
            if mix < 1.0 {
                xl = self.dry_l[i] * (1.0 - mix) + xl * mix;
                xr = self.dry_r[i] * (1.0 - mix) + xr * mix;
            }
            left[i] = xl as f32;
            right[i] = xr as f32;
            out_peak = out_peak.max(xl.abs() as f32).max(xr.abs() as f32);
        }
        self.out_peak = out_peak;

        let in_db = if self.in_peak > 0.0 { (20.0 * self.in_peak.log10()).max(ds_kit::SILENT) } else { ds_kit::SILENT };
        let out_db = if out_peak > 0.0 { (20.0 * out_peak.log10()).max(ds_kit::SILENT) } else { ds_kit::SILENT };
        self.f0 = self.detect.f0 as f32;
        self.cents = self.detect.cents as f32;
        self.corr = self.detect.corr as f32;
        if let Some(m) = &self.meters {
            m.set(self.gr_db, in_db, out_db);
            // 借用三段字段传音高读数（Hz / 音分 / 修正半音）。
            m.set_bands([0.0, self.gr_db, 0.0], [self.f0, self.cents, self.corr]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nearest_scale_snaps_to_the_key() {
        // C 大调：B3 附近的 59.2 应该吸到 B3 (59)；C#4 (61) 吸到最近的调内音（C4 / D4 等距，取低的 C4）。
        assert!((nearest_scale(59.2, 1) - 59.0).abs() < 1e-9);
        assert!((nearest_scale(61.0, 1) - 60.0).abs() < 1e-9);
        // 半音阶：就近取整。
        assert!((nearest_scale(60.4, 0) - 60.0).abs() < 1e-9);
        // A 小调（key = 13 + 9 = 22）里 G# 不是调内音（A 小调有 G）。
        assert!((nearest_scale(68.0, 22) - 67.0).abs() < 1e-9);
    }

    #[test]
    fn shifter_holds_pitch_when_ratio_is_one() {
        let mut s = Shifter::new(48000.0);
        // ratio = 1：只延迟，不变调。正弦过零率应保持 220 Hz 附近。
        let mut out = Vec::new();
        for i in 0..48000 {
            let x = (TAU * 220.0 * i as f64 / 48000.0).sin();
            out.push(s.process(x, 1.0));
        }
        let tail = &out[24000..];
        let zc = tail.windows(2).filter(|w| (w[0] <= 0.0) != (w[1] <= 0.0)).count();
        let hz = zc as f64 / 2.0 / (tail.len() as f64 / 48000.0);
        assert!((hz - 220.0).abs() < 6.0, "hz={hz}");
    }
}
