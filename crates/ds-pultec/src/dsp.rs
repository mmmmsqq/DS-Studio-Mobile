//! Pultec 风格 EQ 的 DSP：低频搁架提升 + 同频峰值衰减串联，高频搁架提升（带宽可调）+ 独立频点的一阶低通式衰减。
//!
//! 信号链（左右各一套，参数按块重算）：
//!
//! `输入增益（Input）→ 低频搁架（Q 0.7，0..+12 dB，转折点 Low Freq）→ 低频峰值衰减（Q 0.7，0..-14 dB，中心同 Low Freq）
//!  → 高频搁架（Q 由 Bandwidth 决定，0..+12 dB，转折点 High Freq）→ 高频衰减（一阶低通与干声混合，0..-14 dB，
//!  截止点 High Atten Freq）→ 输出增益 → 干湿混合`。
//!
//! 低频的搁架提升与峰值衰减**同频串联**，是 Pultec 同频 boost / atten 的关键：提升把低端整体抬起来，
//! 峰值衰减在同一个频点上挖一个谷，两者叠加后，在更低的频段留下一个“鼓包”，而不是简单的提升或衰减。
//!
//! 高频的衰减不是峰值，而是一个一阶低通和干声的混合：100 % 时高频端最多压到 -14 dB，截止频率跟着
//! High Atten Freq 走，所以它更像 Pultec 的 High Atten 搁架，而不是陡峭的低通；高频的提升是 Q 可变的高搁架，
//! Bandwidth 旋钮从 0（宽，Q 0.30）拧到 100（窄，Q 3.00），Q 越大转折点附近越“咬”。
//!
//! `input` 是进入滤波器之前的增益（±12 dB），`bypass` 打开时整个块原样直通（不跑滤波器、不碰样本）。
//!
//! 全程 f64 运算，内部没有堆分配、没有 `unsafe`、也没有会 panic 的 `unwrap`；采样率无效（0、负数、NaN）时
//! 退回 48 kHz，参数都先夹回范围。

use std::f64::consts::PI;

/// 低频段的 Q：面板上没有低频带宽旋钮，固定 0.7。
const LOW_Q: f64 = 0.7;

/// Bandwidth 旋钮的下限 Q（最宽）。
pub const Q_MIN: f64 = 0.3;

/// Bandwidth 旋钮的上限 Q（最窄）。
pub const Q_MAX: f64 = 3.0;

/// Low Boost / High Boost 拉满时的提升量（dB）。
const BOOST_DB: f64 = 12.0;

/// Low Atten / High Atten 拉满时的衰减量（dB，正数表示“压多少”）。
const ATTEN_DB: f64 = 14.0;

/// 一阶低通式高频衰减在 100 % 时的高频端深度：`1 - 10^(-14/20)`，即最多 -14 dB。
const HIGH_CUT_DEPTH: f64 = 0.800_473_77;

/// 采样率兜底值：0、负数或 NaN 都按 48 kHz 算。
const FALLBACK_RATE: f64 = 48_000.0;

/// 比这更小的滤波器状态当作 0，避免 denormal。
const DENORMAL: f64 = 1e-20;

/// 低频四个档位：20 / 30 / 60 / 100 Hz（同参考图的面板，存的是下标，不是 Hz）。
pub const LOW_HZ: [f64; 4] = [20.0, 30.0, 60.0, 100.0];

/// 高频提升七个档位：3k / 4k / 5k / 8k / 10k / 12k / 16k Hz（存下标）。
pub const HIGH_HZ: [f64; 7] = [3_000.0, 4_000.0, 5_000.0, 8_000.0, 10_000.0, 12_000.0, 16_000.0];

/// 高频衰减三个档位：5k / 10k / 20k Hz（参考图上 ATTEN FREQ 独立一排，存下标）。
pub const HIGH_ATTEN_HZ: [f64; 3] = [5_000.0, 10_000.0, 20_000.0];

/// low_freq 下标 → Hz（越界按 60 Hz 算，不 panic）。
pub fn low_freq_hz(idx: i32) -> f64 {
    match idx {
        0 => LOW_HZ[0],
        1 => LOW_HZ[1],
        3 => LOW_HZ[3],
        _ => LOW_HZ[2],
    }
}

/// high_freq 下标 → Hz（越界按 10 kHz 算）。
pub fn high_freq_hz(idx: i32) -> f64 {
    match idx {
        0 => HIGH_HZ[0],
        1 => HIGH_HZ[1],
        2 => HIGH_HZ[2],
        3 => HIGH_HZ[3],
        5 => HIGH_HZ[5],
        6 => HIGH_HZ[6],
        _ => HIGH_HZ[4],
    }
}

/// high_atten_freq 下标 → Hz（越界按 10 kHz 算）。
pub fn high_atten_freq_hz(idx: i32) -> f64 {
    match idx {
        0 => HIGH_ATTEN_HZ[0],
        2 => HIGH_ATTEN_HZ[2],
        _ => HIGH_ATTEN_HZ[1],
    }
}

/// Bandwidth 旋钮的 0..100 → Q 0.30..3.00（旋钮上显示的就是这个 Q）。
pub fn bandwidth_q(v: i32) -> f64 {
    Q_MIN + v.clamp(0, 100) as f64 / 100.0 * (Q_MAX - Q_MIN)
}

/// 一次处理要用的十二个整数：界面存的就是这些（百分比、频点下标、0.1 dB），顺序同插件里的 `SETTINGS`。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Settings {
    pub low_boost: i32,
    pub low_atten: i32,
    pub low_freq: i32,
    pub high_boost: i32,
    pub high_atten: i32,
    pub high_freq: i32,
    pub high_atten_freq: i32,
    pub bandwidth: i32,
    /// 输出增益，0.1 dB 一格（-120..120 即 ±12 dB）。
    pub output: i32,
    /// 干湿比，0..100 %。
    pub mix: i32,
    /// 输入增益，0.1 dB 一格（-120..120 即 ±12 dB），在滤波器之前。
    pub input: i32,
    /// 旁通：0 处理，1 原样直通。
    pub bypass: i32,
}

impl Settings {
    /// 参数个数。
    pub const N: usize = 12;

    /// 中性的一份：没有提升、没有衰减，低频 60 Hz、高频提升 10 kHz、高频衰减 10 kHz，Q 0.70，
    /// 输入 / 输出 0 dB，Mix 100 %，旁通关（与插件里各参数的默认值一致）。
    pub const fn neutral() -> Self {
        Self {
            low_boost: 0,
            low_atten: 0,
            low_freq: 2,
            high_boost: 0,
            high_atten: 0,
            high_freq: 4,
            high_atten_freq: 1,
            bandwidth: 15,
            output: 0,
            mix: 100,
            input: 0,
            bypass: 0,
        }
    }

    /// 界面存的十二个整数直接摊开（数组定长，取下标不会越界）。
    pub fn from_slots(v: &[i32; Self::N]) -> Self {
        Self {
            low_boost: v[0],
            low_atten: v[1],
            low_freq: v[2],
            high_boost: v[3],
            high_atten: v[4],
            high_freq: v[5],
            high_atten_freq: v[6],
            bandwidth: v[7],
            output: v[8],
            mix: v[9],
            input: v[10],
            bypass: v[11],
        }
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self::neutral()
    }
}

/// 采样率兜底。
fn sanitize_rate(rate: f64) -> f64 {
    if rate.is_finite() && rate > 0.0 { rate } else { FALLBACK_RATE }
}

/// 滤波器频率夹到 `[10, rate * 0.49]`，保证双线性变换后系数稳定。
fn clamp_freq(rate: f64, hz: f64) -> f64 {
    let top = (rate * 0.49).max(20.0);
    if hz.is_finite() { hz.clamp(10.0, top) } else { 1_000.0 }
}

/// 0..100 的百分比 → 提升量（0..+12 dB）。
fn boost_db(v: i32) -> f64 {
    v.clamp(0, 100) as f64 / 100.0 * BOOST_DB
}

/// 0..100 的百分比 → 衰减量（0..-14 dB）。
fn atten_db(v: i32) -> f64 {
    v.clamp(0, 100) as f64 / 100.0 * -ATTEN_DB
}

/// 0..100 的百分比 → 一阶低通衰减的湿量（0..`HIGH_CUT_DEPTH`）。
fn atten_wet(v: i32) -> f64 {
    v.clamp(0, 100) as f64 / 100.0 * HIGH_CUT_DEPTH
}

/// 一阶低通的系数：截止 `hz`、采样率 `rate` 时，每个样点把差值吃掉这么多。
fn lowpass_k(rate: f64, hz: f64) -> f64 {
    let fc = clamp_freq(rate, hz);
    1.0 - (-2.0 * PI * fc / rate).exp()
}

/// 由 Q 旋钮来的 Q 夹到能算的范围（坏值退回 0.7）。
fn clamp_q(q: f64) -> f64 {
    if q.is_finite() { q.clamp(0.1, 20.0) } else { LOW_Q }
}

/// RBJ 二阶节（Direct Form II Transposed），左右声道各一份状态。
#[derive(Clone, Copy, Debug)]
struct Biquad {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
    z1: f64,
    z2: f64,
}

impl Biquad {
    /// 直通：`b0 = 1`，其余系数与状态都是 0。增益为 0 dB 时用它，保证逐样点完全直通。
    const fn identity() -> Self {
        Self { b0: 1.0, b1: 0.0, b2: 0.0, a1: 0.0, a2: 0.0, z1: 0.0, z2: 0.0 }
    }

    /// 丢掉滤波器状态，系数不动。
    fn reset(&mut self) {
        self.z1 = 0.0;
        self.z2 = 0.0;
    }

    /// 归一化并做一次有限性检查，坏系数退回直通。
    fn normalized(b0: f64, b1: f64, b2: f64, a0: f64, a1: f64, a2: f64) -> Self {
        if !a0.is_finite() || a0.abs() < 1e-12 {
            return Self::identity();
        }
        let inv = 1.0 / a0;
        let c = Self { b0: b0 * inv, b1: b1 * inv, b2: b2 * inv, a1: a1 * inv, a2: a2 * inv, z1: 0.0, z2: 0.0 };
        if c.b0.is_finite() && c.b1.is_finite() && c.b2.is_finite() && c.a1.is_finite() && c.a2.is_finite() {
            c
        } else {
            Self::identity()
        }
    }

    /// RBJ low shelf（`high == false`）或 high shelf（`high == true`），转折点 `hz`、增益 `gain_db`、带宽 `q`。
    fn design_shelf(rate: f64, hz: f64, gain_db: f64, q: f64, high: bool) -> Self {
        let gain_db = if gain_db.is_finite() { gain_db.clamp(-24.0, 24.0) } else { 0.0 };
        if gain_db.abs() < 1e-9 {
            return Self::identity();
        }
        let a = 10f64.powf(gain_db / 40.0);
        let w = 2.0 * PI * clamp_freq(rate, hz) / rate;
        let (sin_w, cos_w) = w.sin_cos();
        let alpha = sin_w / (2.0 * clamp_q(q));
        let sqrt_a = a.sqrt();
        let tsaa = 2.0 * sqrt_a * alpha;
        if high {
            let b0 = a * ((a + 1.0) + (a - 1.0) * cos_w + tsaa);
            let b1 = -2.0 * a * ((a - 1.0) + (a + 1.0) * cos_w);
            let b2 = a * ((a + 1.0) + (a - 1.0) * cos_w - tsaa);
            let a0 = (a + 1.0) - (a - 1.0) * cos_w + tsaa;
            let a1 = 2.0 * ((a - 1.0) - (a + 1.0) * cos_w);
            let a2 = (a + 1.0) - (a - 1.0) * cos_w - tsaa;
            Self::normalized(b0, b1, b2, a0, a1, a2)
        } else {
            let b0 = a * ((a + 1.0) - (a - 1.0) * cos_w + tsaa);
            let b1 = 2.0 * a * ((a - 1.0) - (a + 1.0) * cos_w);
            let b2 = a * ((a + 1.0) - (a - 1.0) * cos_w - tsaa);
            let a0 = (a + 1.0) + (a - 1.0) * cos_w + tsaa;
            let a1 = -2.0 * ((a - 1.0) + (a + 1.0) * cos_w);
            let a2 = (a + 1.0) + (a - 1.0) * cos_w - tsaa;
            Self::normalized(b0, b1, b2, a0, a1, a2)
        }
    }

    /// RBJ peaking EQ，中心 `hz`、增益 `gain_db`、带宽 `q`。
    fn design_peak(rate: f64, hz: f64, gain_db: f64, q: f64) -> Self {
        let gain_db = if gain_db.is_finite() { gain_db.clamp(-24.0, 24.0) } else { 0.0 };
        if gain_db.abs() < 1e-9 {
            return Self::identity();
        }
        let a = 10f64.powf(gain_db / 40.0);
        let w = 2.0 * PI * clamp_freq(rate, hz) / rate;
        let (sin_w, cos_w) = w.sin_cos();
        let alpha = sin_w / (2.0 * clamp_q(q));
        let b0 = 1.0 + alpha * a;
        let b1 = -2.0 * cos_w;
        let b2 = 1.0 - alpha * a;
        let a0 = 1.0 + alpha / a;
        let a1 = -2.0 * cos_w;
        let a2 = 1.0 - alpha / a;
        Self::normalized(b0, b1, b2, a0, a1, a2)
    }

    /// 只换 shelf 系数，保留状态；增益为 0 时换回直通并清状态。
    fn set_shelf(&mut self, rate: f64, hz: f64, gain_db: f64, q: f64, high: bool) {
        if gain_db.abs() < 1e-9 {
            *self = Self::identity();
            return;
        }
        let fresh = Self::design_shelf(rate, hz, gain_db, q, high);
        self.b0 = fresh.b0;
        self.b1 = fresh.b1;
        self.b2 = fresh.b2;
        self.a1 = fresh.a1;
        self.a2 = fresh.a2;
    }

    /// 只换峰值系数，保留状态；增益为 0 时换回直通并清状态。
    fn set_peak(&mut self, rate: f64, hz: f64, gain_db: f64, q: f64) {
        if gain_db.abs() < 1e-9 {
            *self = Self::identity();
            return;
        }
        let fresh = Self::design_peak(rate, hz, gain_db, q);
        self.b0 = fresh.b0;
        self.b1 = fresh.b1;
        self.b2 = fresh.b2;
        self.a1 = fresh.a1;
        self.a2 = fresh.a2;
    }

    /// 一个样点：Direct Form II Transposed。
    #[inline]
    fn process(&mut self, x: f64) -> f64 {
        let y = self.b0 * x + self.z1;
        self.z1 = self.b1 * x - self.a1 * y + self.z2;
        self.z2 = self.b2 * x - self.a2 * y;
        if self.z1.abs() < DENORMAL {
            self.z1 = 0.0;
        }
        if self.z2.abs() < DENORMAL {
            self.z2 = 0.0;
        }
        y
    }
}

/// Pultec 风格的立体声 EQ。
#[derive(Clone, Debug)]
pub struct Pultec {
    rate: f64,
    /// 低频搁架提升（左 / 右）。
    low_shelf: [Biquad; 2],
    /// 低频峰值衰减（左 / 右）。
    low_cut: [Biquad; 2],
    /// 高频搁架提升（左 / 右），Q 由 Bandwidth 决定。
    high_shelf: [Biquad; 2],
    /// 一阶低通的状态（左 / 右），截止点跟着 High Atten Freq。
    lowpass: [f64; 2],
    /// 一阶低通的系数与高频衰减湿量，每块重算。
    lowpass_k: f64,
    high_wet: f64,
    /// 输入 / 输出增益（线性），每块重算。
    in_gain: f64,
    out_gain: f64,
}

impl Pultec {
    /// 新实例：48 kHz 兜底，所有滤波器直通。
    pub fn new(rate: f64) -> Self {
        Self {
            rate: sanitize_rate(rate),
            low_shelf: [Biquad::identity(); 2],
            low_cut: [Biquad::identity(); 2],
            high_shelf: [Biquad::identity(); 2],
            lowpass: [0.0; 2],
            lowpass_k: 0.0,
            high_wet: 0.0,
            in_gain: 1.0,
            out_gain: 1.0,
        }
    }

    /// 换采样率并清空状态。
    pub fn set_sample_rate(&mut self, rate: f64) {
        self.rate = sanitize_rate(rate);
        self.reset();
    }

    /// 忘掉所有滤波器里的残留（一首歌开头的时候）。
    pub fn reset(&mut self) {
        for b in &mut self.low_shelf {
            b.reset();
        }
        for b in &mut self.low_cut {
            b.reset();
        }
        for b in &mut self.high_shelf {
            b.reset();
        }
        self.lowpass = [0.0; 2];
    }

    /// 每块开头按当前参数重算系数。
    fn configure(&mut self, s: Settings) {
        let lf = low_freq_hz(s.low_freq);
        let hf = high_freq_hz(s.high_freq);
        let af = high_atten_freq_hz(s.high_atten_freq);
        let q = bandwidth_q(s.bandwidth);
        let lb = boost_db(s.low_boost);
        let la = atten_db(s.low_atten);
        let hb = boost_db(s.high_boost);
        for ch in 0..2 {
            self.low_shelf[ch].set_shelf(self.rate, lf, lb, LOW_Q, false);
            self.low_cut[ch].set_peak(self.rate, lf, la, LOW_Q);
            self.high_shelf[ch].set_shelf(self.rate, hf, hb, q, true);
        }
        self.lowpass_k = lowpass_k(self.rate, af);
        self.high_wet = atten_wet(s.high_atten);
        // 输入 / 输出存的是 0.1 dB，换成线性增益；夹在 ±24 dB 内，指数不会溢出。
        let in_db = s.input.clamp(-240, 240) as f64 / 10.0;
        self.in_gain = 10f64.powf(in_db / 20.0);
        let db = s.output.clamp(-240, 240) as f64 / 10.0;
        self.out_gain = 10f64.powf(db / 20.0);
    }

    /// 处理一块立体声；两个声道长度不同时只处理较短的长度。旁通时原样返回（不跑滤波器）。
    pub fn process(&mut self, left: &mut [f32], right: &mut [f32], s: Settings) {
        if s.bypass != 0 {
            return;
        }
        self.configure(s);
        let mix = s.mix.clamp(0, 100) as f64 / 100.0;
        let dry = 1.0 - mix;
        let wet = self.high_wet;
        let k = self.lowpass_k;
        let in_gain = self.in_gain;
        let gain = self.out_gain;
        let n = left.len().min(right.len());
        for i in 0..n {
            let x = left[i] as f64 * in_gain;
            let mut y = self.low_shelf[0].process(x);
            y = self.low_cut[0].process(y);
            y = self.high_shelf[0].process(y);
            self.lowpass[0] += k * (y - self.lowpass[0]);
            if self.lowpass[0].abs() < DENORMAL {
                self.lowpass[0] = 0.0;
            }
            y += wet * (self.lowpass[0] - y);
            left[i] = ((x * dry + y * mix) * gain) as f32;

            let x = right[i] as f64 * in_gain;
            let mut y = self.low_shelf[1].process(x);
            y = self.low_cut[1].process(y);
            y = self.high_shelf[1].process(y);
            self.lowpass[1] += k * (y - self.lowpass[1]);
            if self.lowpass[1].abs() < DENORMAL {
                self.lowpass[1] = 0.0;
            }
            y += wet * (self.lowpass[1] - y);
            right[i] = ((x * dry + y * mix) * gain) as f32;
        }
    }
}
