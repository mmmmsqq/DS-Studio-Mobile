//! DSP of DS Channel 4.
//!
//! 通道条顺序（和界面页签一致）：EQ（HP / LP 两只滤波器 + 8 段带增益的均衡 + TONE 倾斜）→ Compressor →
//! Transient → Exciter → Gate → Width / Pan → Limiter → Mix。
//!
//! 所有系数在参数变化时才重建（`set` 比较上一次的值），滤波器保留 z1 / z2 状态，拖旋钮不会每块重置状态。
//! 采样率变化时整条重建并清状态。

use crate::{
    ATTACK, BAND_FREQS, COMP_KNEE, COMP_MAKEUP, EQ2, EQ3, EQ5, EQ6, EQ7, EQH, EQL, EQM, EQ_Q, EXCITER, EXC_TONE,
    EXC_TYPE, GATE, GATE_ATTACK, GATE_RANGE, GATE_RELEASE, HP, LIM_BYPASS, LIM_CEILING, LP, MIX, N_PARAMS, PAN,
    PUNCH, RATIO, RELEASE, THRESH, TRANSIENT, TRANS_SUSTAIN, WIDTH,
};

fn clampf(x: f64, lo: f64, hi: f64) -> f64 {
    if x.is_finite() {
        x.clamp(lo, hi)
    } else {
        lo
    }
}

/// One-pole time constant for a time in milliseconds (the coefficient an envelope multiplies its old value by).
fn coef_ms(sr: f64, ms: f64) -> f64 {
    (-1.0 / (ms.max(0.01) * 0.001 * sr).max(1.0)).exp()
}

fn db_to_lin(db: f64) -> f64 {
    10f64.powf(db / 20.0)
}

/// 2nd-order biquad (RBJ cookbook), transposed direct form II.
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
        let a0 = if a0.abs() < 1e-12 { 1.0 } else { a0 };
        Self { b0: b0 / a0, b1: b1 / a0, b2: b2 / a0, a1: a1 / a0, a2: a2 / a0, z1: 0.0, z2: 0.0 }
    }

    fn w0(sr: f64, f: f64) -> (f64, f64) {
        let w = ds_dsp::TWO_PI * clampf(f, 5.0, sr * 0.49) / sr;
        (w.cos(), w.sin())
    }

    pub(crate) fn highpass(sr: f64, f: f64, q: f64) -> Self {
        let (co, si) = Self::w0(sr, f);
        let al = si / (2.0 * q.max(0.01));
        Self::norm((1.0 + co) / 2.0, -(1.0 + co), (1.0 + co) / 2.0, 1.0 + al, -2.0 * co, 1.0 - al)
    }

    pub(crate) fn lowpass(sr: f64, f: f64, q: f64) -> Self {
        let (co, si) = Self::w0(sr, f);
        let al = si / (2.0 * q.max(0.01));
        Self::norm((1.0 - co) / 2.0, 1.0 - co, (1.0 - co) / 2.0, 1.0 + al, -2.0 * co, 1.0 - al)
    }

    pub(crate) fn peaking(sr: f64, f: f64, q: f64, gain_db: f64) -> Self {
        let (co, si) = Self::w0(sr, f);
        let al = si / (2.0 * q.max(0.01));
        let a = 10f64.powf(clampf(gain_db, -40.0, 40.0) / 40.0);
        Self::norm(1.0 + al * a, -2.0 * co, 1.0 - al * a, 1.0 + al / a, -2.0 * co, 1.0 - al / a)
    }

    /// Low shelf with shelf slope S = 1 (RBJ).
    pub(crate) fn low_shelf(sr: f64, f: f64, gain_db: f64) -> Self {
        let (co, si) = Self::w0(sr, f);
        let a = 10f64.powf(clampf(gain_db, -40.0, 40.0) / 40.0);
        let al = si / 2.0 * 2f64.sqrt();
        let (sa, two) = (2.0 * a.sqrt() * al, 2.0);
        Self::norm(
            a * ((a + 1.0) - (a - 1.0) * co + sa),
            two * a * ((a - 1.0) - (a + 1.0) * co),
            a * ((a + 1.0) - (a - 1.0) * co - sa),
            (a + 1.0) + (a - 1.0) * co + sa,
            -two * ((a - 1.0) + (a + 1.0) * co),
            (a + 1.0) + (a - 1.0) * co - sa,
        )
    }

    /// High shelf with shelf slope S = 1 (RBJ).
    pub(crate) fn high_shelf(sr: f64, f: f64, gain_db: f64) -> Self {
        let (co, si) = Self::w0(sr, f);
        let a = 10f64.powf(clampf(gain_db, -40.0, 40.0) / 40.0);
        let al = si / 2.0 * 2f64.sqrt();
        let (sa, two) = (2.0 * a.sqrt() * al, 2.0);
        Self::norm(
            a * ((a + 1.0) + (a - 1.0) * co + sa),
            -two * a * ((a - 1.0) + (a + 1.0) * co),
            a * ((a + 1.0) + (a - 1.0) * co - sa),
            (a + 1.0) - (a - 1.0) * co + sa,
            two * ((a - 1.0) - (a + 1.0) * co),
            (a + 1.0) - (a - 1.0) * co - sa,
        )
    }

    pub(crate) fn process(&mut self, x: f64) -> f64 {
        let y = self.b0 * x + self.z1;
        self.z1 = self.b1 * x - self.a1 * y + self.z2;
        self.z2 = self.b2 * x - self.a2 * y;
        y
    }

    pub(crate) fn reset(&mut self) {
        self.z1 = 0.0;
        self.z2 = 0.0;
    }

    pub(crate) fn magnitude(&self, sr: f64, f: f64) -> f64 {
        let w = ds_dsp::TWO_PI * f / sr;
        let (c1, s1) = (w.cos(), w.sin());
        let (c2, s2) = ((2.0 * w).cos(), (2.0 * w).sin());
        let nr = self.b0 + self.b1 * c1 + self.b2 * c2;
        let ni = -(self.b1 * s1 + self.b2 * s2);
        let dr = 1.0 + self.a1 * c1 + self.a2 * c2;
        let di = -(self.a1 * s1 + self.a2 * s2);
        ((nr * nr + ni * ni) / (dr * dr + di * di).max(1e-30)).sqrt()
    }

    /// New coefficients, old state: the knob moves without the filter losing what it holds.
    fn retune(&mut self, other: Biquad) {
        let (z1, z2) = (self.z1, self.z2);
        *self = other;
        self.z1 = z1;
        self.z2 = z2;
    }
}

/// The EQ half of the strip: HP / LP filters, the 8 bands and the TONE tilt shelves.
#[derive(Clone, Copy, Debug)]
pub(crate) struct EqDesign {
    hp: Biquad,
    lp: Biquad,
    bands: [Biquad; 8],
    tilt_lo: Biquad,
    tilt_hi: Biquad,
}

impl EqDesign {
    pub(crate) fn new(sr: f64, v: &[i32]) -> Self {
        let get = |i: usize| v.get(i).copied().unwrap_or(0) as f64;
        let q = clampf(get(EQ_Q) / 100.0, 0.1, 20.0);
        let hp_f = clampf(get(HP), 8.0, sr * 0.45);
        let lp_f = clampf(get(LP), 8.0, sr * 0.45);
        let gain = |i: usize| clampf(get(i) / 10.0, -24.0, 24.0);
        let bands = [
            Biquad::low_shelf(sr, BAND_FREQS[0], gain(EQL)),
            Biquad::peaking(sr, BAND_FREQS[1], q, gain(EQ2)),
            Biquad::peaking(sr, BAND_FREQS[2], q, gain(EQ3)),
            Biquad::peaking(sr, BAND_FREQS[3], q, gain(EQM)),
            Biquad::peaking(sr, BAND_FREQS[4], q, gain(EQ5)),
            Biquad::peaking(sr, BAND_FREQS[5], q, gain(EQ6)),
            Biquad::peaking(sr, BAND_FREQS[6], q, gain(EQ7)),
            Biquad::high_shelf(sr, BAND_FREQS[7], gain(EQH)),
        ];
        let off = clampf((get(EXC_TONE) - 50.0) / 50.0, -1.0, 1.0);
        EqDesign {
            hp: Biquad::highpass(sr, hp_f, 0.707),
            lp: Biquad::lowpass(sr, lp_f, 0.707),
            bands,
            tilt_lo: Biquad::low_shelf(sr, 300.0, -3.0 * off),
            tilt_hi: Biquad::high_shelf(sr, 3000.0, 3.0 * off),
        }
    }

    /// New values, keeping every biquad's state.
    pub(crate) fn retune(&mut self, sr: f64, v: &[i32]) {
        let mut next = EqDesign::new(sr, v);
        next.hp.retune(self.hp);
        next.lp.retune(self.lp);
        for (n, o) in next.bands.iter_mut().zip(self.bands.iter()) {
            n.retune(*o);
        }
        next.tilt_lo.retune(self.tilt_lo);
        next.tilt_hi.retune(self.tilt_hi);
        *self = next;
    }

    pub(crate) fn process(&mut self, x: f64) -> f64 {
        let mut y = self.hp.process(x);
        y = self.lp.process(y);
        for b in &mut self.bands {
            y = b.process(y);
        }
        y = self.tilt_lo.process(y);
        self.tilt_hi.process(y)
    }

    pub(crate) fn reset(&mut self) {
        self.hp.reset();
        self.lp.reset();
        for b in &mut self.bands {
            b.reset();
        }
        self.tilt_lo.reset();
        self.tilt_hi.reset();
    }

    /// Magnitude response in dB of the whole EQ (HP, LP, 8 bands, TONE tilt) at `f`.
    pub(crate) fn response_db(&self, sr: f64, f: f64) -> f64 {
        let mut mag = self.hp.magnitude(sr, f) * self.lp.magnitude(sr, f);
        mag *= self.tilt_lo.magnitude(sr, f) * self.tilt_hi.magnitude(sr, f);
        for b in &self.bands {
            mag *= b.magnitude(sr, f);
        }
        20.0 * mag.max(1e-12).log10()
    }
}

/// 激励器的三种饱和曲线（输入已高通、已驱动）。
fn shape(kind: i32, x: f64) -> f64 {
    match kind {
        // Tube：带直流偏置的 tanh，偶次谐波多一点。
        0 => {
            let b = 0.18;
            (x + b).tanh() - b.tanh()
        }
        // Tape：对称的软饱和，输出略收一点。
        1 => (x * 0.85).tanh() * 1.05,
        // Warm：更圆的无记忆压缩曲线。
        _ => x / (1.0 + 0.7 * x.abs()),
    }
}

pub(crate) struct NeutronDsp {
    sr: f64,
    v: [i32; N_PARAMS],
    eq_l: EqDesign,
    eq_r: EqDesign,
    // compressor
    thresh_db: f64,
    ratio: f64,
    knee_db: f64,
    makeup_db: f64,
    comp_atk: f64,
    comp_rel: f64,
    comp_env: f64,
    // transient
    trans_amt: f64,
    sus_amt: f64,
    punch_off: f64,
    t_fast: f64,
    t_slow: f64,
    tf_atk: f64,
    tf_rel: f64,
    ts_atk: f64,
    ts_rel: f64,
    // exciter
    exc_amount: f64,
    exc_type: i32,
    exc_hp_l: Biquad,
    exc_hp_r: Biquad,
    // gate
    gate_thresh_lin: f64,
    gate_range_lin: f64,
    gate_atk: f64,
    gate_rel: f64,
    gate_env: f64,
    gate_gain: f64,
    gate_open: bool,
    // output
    width_factor: f64,
    pan: f64,
    mix: f64,
    lim_ceiling_lin: f64,
    lim_bypass: bool,
    lim_rel: f64,
    lim_gain: f64,
    // metering
    comp_gr: f64,
    lim_gr: f64,
}

impl NeutronDsp {
    pub(crate) fn new(sr: f64, v: &[i32]) -> Self {
        let vals: [i32; N_PARAMS] = std::array::from_fn(|i| v.get(i).copied().unwrap_or(crate::SETTINGS[i].start));
        let eq_l = EqDesign::new(sr, &vals);
        let mut d = Self {
            sr,
            v: vals,
            eq_l,
            eq_r: eq_l,
            thresh_db: -18.0,
            ratio: 3.0,
            knee_db: 6.0,
            makeup_db: 0.0,
            comp_atk: coef_ms(sr, 10.0),
            comp_rel: coef_ms(sr, 120.0),
            comp_env: 0.0,
            trans_amt: 0.0,
            sus_amt: 0.0,
            punch_off: 0.0,
            t_fast: 0.0,
            t_slow: 0.0,
            tf_atk: coef_ms(sr, 0.5),
            tf_rel: coef_ms(sr, 15.0),
            ts_atk: coef_ms(sr, 5.0),
            ts_rel: coef_ms(sr, 120.0),
            exc_amount: 0.0,
            exc_type: 0,
            exc_hp_l: Biquad::highpass(sr, 2500.0, 0.707),
            exc_hp_r: Biquad::highpass(sr, 2500.0, 0.707),
            gate_thresh_lin: 0.001,
            gate_range_lin: 0.001,
            gate_atk: coef_ms(sr, 1.0),
            gate_rel: coef_ms(sr, 80.0),
            gate_env: 0.0,
            gate_gain: 1.0,
            gate_open: false,
            width_factor: 1.0,
            pan: 0.0,
            mix: 1.0,
            lim_ceiling_lin: db_to_lin(-0.3),
            lim_bypass: false,
            lim_rel: coef_ms(sr, 80.0),
            lim_gain: 1.0,
            comp_gr: 0.0,
            lim_gr: 0.0,
        };
        d.apply();
        d
    }

    /// New settings; coefficients are rebuilt only when something actually moved.
    pub(crate) fn set(&mut self, v: &[i32]) {
        let mut changed = false;
        for (i, slot) in self.v.iter_mut().enumerate() {
            let x = v.get(i).copied().unwrap_or(*slot);
            if x != *slot {
                *slot = x;
                changed = true;
            }
        }
        if changed {
            self.apply();
        }
    }

    pub(crate) fn set_sample_rate(&mut self, rate: u32) {
        let sr = f64::from(rate.max(8000));
        if (sr - self.sr).abs() > 0.5 {
            self.sr = sr;
            self.eq_l = EqDesign::new(sr, &self.v);
            self.eq_r = self.eq_l;
            self.exc_hp_l = Biquad::highpass(sr, 2500.0, 0.707);
            self.exc_hp_r = self.exc_hp_l;
            self.apply();
            self.reset();
        }
    }

    /// Rebuilds coefficients from `self.v`; filter state is kept (except at `set_sample_rate`, which resets).
    fn apply(&mut self) {
        let g = |i: usize| self.v[i] as f64;
        self.eq_l.retune(self.sr, &self.v);
        self.eq_r.retune(self.sr, &self.v);
        self.thresh_db = clampf(g(THRESH) / 10.0, -120.0, 0.0);
        self.ratio = clampf(g(RATIO) / 10.0, 1.0, 100.0);
        self.knee_db = clampf(g(COMP_KNEE), 0.0, 48.0);
        self.makeup_db = clampf(g(COMP_MAKEUP) / 10.0, -60.0, 60.0);
        self.comp_atk = coef_ms(self.sr, clampf(g(ATTACK), 0.0, 1000.0));
        self.comp_rel = coef_ms(self.sr, clampf(g(RELEASE), 0.1, 5000.0));
        self.trans_amt = clampf(g(TRANSIENT), -100.0, 100.0);
        self.sus_amt = clampf(g(TRANS_SUSTAIN), -100.0, 100.0);
        self.punch_off = clampf((g(PUNCH) - 50.0) / 50.0, -1.0, 1.0);
        self.exc_amount = clampf(g(EXCITER) / 100.0, 0.0, 1.0);
        self.exc_type = self.v[EXC_TYPE].clamp(0, 2);
        let tone = clampf(g(EXC_TONE), 0.0, 100.0);
        let tscale = match self.exc_type {
            1 => 0.8,
            2 => 0.6,
            _ => 1.0,
        };
        let cut = 800.0 * 10f64.powf(tone / 100.0) * tscale;
        self.exc_hp_l.retune(Biquad::highpass(self.sr, cut, 0.707));
        self.exc_hp_r.retune(Biquad::highpass(self.sr, cut, 0.707));
        self.gate_thresh_lin = db_to_lin(clampf(g(GATE) / 10.0, -90.0, 0.0));
        self.gate_range_lin = db_to_lin(clampf(g(GATE_RANGE) / 10.0, -90.0, 0.0));
        self.gate_atk = coef_ms(self.sr, clampf(g(GATE_ATTACK), 0.0, 500.0));
        self.gate_rel = coef_ms(self.sr, clampf(g(GATE_RELEASE), 0.1, 5000.0));
        self.tf_atk = coef_ms(self.sr, 0.5);
        self.tf_rel = coef_ms(self.sr, 15.0);
        self.ts_atk = coef_ms(self.sr, 5.0);
        self.ts_rel = coef_ms(self.sr, 120.0);
        self.width_factor = clampf(g(WIDTH) / 100.0, 0.0, 3.0);
        self.pan = clampf(g(PAN) / 100.0, -1.0, 1.0);
        self.mix = clampf(g(MIX) / 100.0, 0.0, 1.0);
        self.lim_ceiling_lin = db_to_lin(clampf(g(LIM_CEILING) / 10.0, -60.0, 0.0));
        self.lim_bypass = self.v[LIM_BYPASS] != 0;
        self.lim_rel = coef_ms(self.sr, 80.0);
        if self.lim_bypass {
            self.lim_gain = 1.0;
        }
    }

    pub(crate) fn reset(&mut self) {
        self.eq_l.reset();
        self.eq_r.reset();
        self.comp_env = 0.0;
        self.t_fast = 0.0;
        self.t_slow = 0.0;
        self.exc_hp_l.reset();
        self.exc_hp_r.reset();
        self.gate_env = 0.0;
        self.gate_gain = 1.0;
        self.gate_open = false;
        self.lim_gain = 1.0;
        self.comp_gr = 0.0;
        self.lim_gr = 0.0;
    }

    /// Gain reduction of the compressor (dB, positive) during the last block.
    pub(crate) fn comp_gr(&self) -> f64 {
        self.comp_gr
    }

    /// Gain reduction of the limiter (dB, positive) during the last block.
    pub(crate) fn lim_gr(&self) -> f64 {
        self.lim_gr
    }

    pub(crate) fn process(&mut self, left: &mut [f32], right: &mut [f32]) {
        let n = left.len().min(right.len());
        let (thresh_db, ratio, knee_db, makeup_db) = (self.thresh_db, self.ratio, self.knee_db, self.makeup_db);
        let (comp_atk, comp_rel) = (self.comp_atk, self.comp_rel);
        let (trans_amt, sus_amt, punch_off) = (self.trans_amt, self.sus_amt, self.punch_off);
        let (tf_atk, tf_rel, ts_atk, ts_rel) = (self.tf_atk, self.tf_rel, self.ts_atk, self.ts_rel);
        let (exc_amount, exc_type) = (self.exc_amount, self.exc_type);
        let (gate_thresh, gate_range, gate_atk, gate_rel) = (self.gate_thresh_lin, self.gate_range_lin, self.gate_atk, self.gate_rel);
        let (width_factor, pan, mix) = (self.width_factor, self.pan, self.mix);
        let (ceiling_lin, lim_bypass, lim_rel) = (self.lim_ceiling_lin, self.lim_bypass, self.lim_rel);
        let mut comp_gr_max = 0.0f64;
        let mut lim_gr_max = 0.0f64;

        for i in 0..n {
            let (xl0, xr0) = (left[i] as f64, right[i] as f64);

            // ---- EQ (HP / LP / 8 bands / TONE tilt) ----
            let mut xl = self.eq_l.process(xl0);
            let mut xr = self.eq_r.process(xr0);

            // ---- Compressor (stereo-linked peak detector, soft knee, makeup) ----
            let peak = xl.abs().max(xr.abs());
            let c = if peak > self.comp_env { comp_atk } else { comp_rel };
            self.comp_env = peak + (self.comp_env - peak) * c;
            let env_db = if self.comp_env > 1e-9 { 20.0 * self.comp_env.log10() } else { -120.0 };
            let over = env_db - thresh_db;
            let k = knee_db.max(0.0);
            let gain_db = if over <= -k / 2.0 {
                0.0
            } else if over < k / 2.0 {
                if k > 1e-9 {
                    (1.0 / ratio - 1.0) * (over + k / 2.0).powi(2) / (2.0 * k)
                } else {
                    0.0
                }
            } else {
                (1.0 / ratio - 1.0) * over
            };
            if gain_db < 0.0 {
                comp_gr_max = comp_gr_max.max(-gain_db);
            }
            let makeup = makeup_db + 1.5 * punch_off;
            let cg = 10f64.powf((gain_db + makeup) / 20.0);
            xl *= cg;
            xr *= cg;

            // ---- Transient: fast / slow envelope, attack on the difference, sustain on the body ----
            let pk = xl.abs().max(xr.abs());
            self.t_fast = if pk > self.t_fast { pk + (self.t_fast - pk) * tf_atk } else { pk + (self.t_fast - pk) * tf_rel };
            self.t_slow = if pk > self.t_slow { pk + (self.t_slow - pk) * ts_atk } else { pk + (self.t_slow - pk) * ts_rel };
            let diff = ((self.t_fast - self.t_slow) / (self.t_slow + 1e-5)).clamp(0.0, 1.0);
            let body = (self.t_slow / (self.t_fast + 1e-5)).clamp(0.0, 1.0);
            let a = (trans_amt + 30.0 * punch_off).clamp(-100.0, 100.0) / 100.0;
            let s = (sus_amt + 20.0 * punch_off).clamp(-100.0, 100.0) / 100.0;
            let tg = (1.0 + 1.6 * a * diff + 0.8 * s * body).clamp(0.2, 4.0);
            xl *= tg;
            xr *= tg;

            // ---- Exciter: high-passed drive, three shapes, amount mixed in ----
            let hp_l = self.exc_hp_l.process(xl);
            let hp_r = self.exc_hp_r.process(xr);
            if exc_amount > 0.0 {
                let drive = 1.0 + exc_amount * 5.0;
                xl += exc_amount * 0.5 * shape(exc_type, hp_l * drive);
                xr += exc_amount * 0.5 * shape(exc_type, hp_r * drive);
            }

            // ---- Gate: peak detector with 3 dB hysteresis, range as the closed attenuation ----
            let pk = xl.abs().max(xr.abs());
            let gcoef = if pk > self.gate_env { gate_atk } else { gate_rel };
            self.gate_env = pk + (self.gate_env - pk) * gcoef;
            if !self.gate_open {
                if self.gate_env > gate_thresh {
                    self.gate_open = true;
                }
            } else if self.gate_env < gate_thresh * 0.7 {
                self.gate_open = false;
            }
            let target = if self.gate_open { 1.0 } else { gate_range };
            let gs = if target > self.gate_gain { gate_atk } else { gate_rel };
            self.gate_gain = target + (self.gate_gain - target) * gs;
            xl *= self.gate_gain;
            xr *= self.gate_gain;

            // ---- Width (mid / side) then Pan (balance) ----
            let mid = 0.5 * (xl + xr);
            let side = 0.5 * (xl - xr) * width_factor;
            xl = mid + side;
            xr = mid - side;
            if pan > 0.0 {
                xl *= 1.0 - pan;
            } else if pan < 0.0 {
                xr *= 1.0 + pan;
            }

            // ---- Limiter: stereo-linked brickwall with instant attack and 80 ms release ----
            if !lim_bypass {
                let pk = xl.abs().max(xr.abs());
                let desired = if pk > ceiling_lin { ceiling_lin / pk } else { 1.0 };
                if desired < self.lim_gain {
                    self.lim_gain = desired;
                } else {
                    self.lim_gain = desired + (self.lim_gain - desired) * lim_rel;
                }
                let g = self.lim_gain.clamp(0.0, 1.0);
                xl *= g;
                xr *= g;
                let l = ceiling_lin;
                xl = xl.clamp(-l, l);
                xr = xr.clamp(-l, l);
                if g < 1.0 {
                    lim_gr_max = lim_gr_max.max(-20.0 * g.log10());
                }
            } else {
                self.lim_gain = 1.0;
            }

            // ---- Mix (dry is the untouched input) ----
            let out_l = xl0 * (1.0 - mix) + xl * mix;
            let out_r = xr0 * (1.0 - mix) + xr * mix;
            left[i] = sanitize(out_l) as f32;
            right[i] = sanitize(out_r) as f32;
        }
        self.comp_gr = comp_gr_max;
        self.lim_gr = lim_gr_max;
    }
}

fn sanitize(x: f64) -> f64 {
    if x.is_finite() {
        x.clamp(-8.0, 8.0)
    } else {
        0.0
    }
}
