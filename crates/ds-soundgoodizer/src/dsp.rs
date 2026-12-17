//! DS Soundgoodizer 的 DSP 内核：低频搁架加厚 + 中高频激励 + 输出补偿。
//!
//! 信号链是逐样本、左右声道各自独立的：
//! 1. RBJ 低搁架：按 Mode 选分频点，增益 = Amount × 该档最大提升量，把低频压厚；
//! 2. 3 kHz 二阶高通取出高频，乘上 `2.0 + 3.0 × Amount` 的驱动后过 `tanh` 软饱和，
//!    再按「模式高频混合比 × Amount」加回去，作为中高频的激励；
//! 3. 输出先乘 `10^(Output/20)` 和一个随 Amount 微微收敛的补偿，最后软削顶到 ±1。
//!
//! Amount = 0 时搁架增益是 0 dB（传递函数正好等于 1）、激励混合比也是 0，输出就只剩
//! Output 增益，和输入基本一致。实时路径里没有分配、加锁和 panic；采样率非法（0、负数、
//! 非有限值）时退回 48 kHz，分频点再夹到奈奎斯特频率以下，保证系数永远可算。

use std::f32::consts::{FRAC_1_SQRT_2, TAU};

/// 默认采样率：还没收到 `set_sample_rate` 时用它。
const DEFAULT_RATE: f32 = 48_000.0;

/// 高频支路的分频点，固定 3 kHz。
const HIGH_FC: f32 = 3_000.0;

/// 高通 / 低搁架的 Q 与搁架斜率：S = 1 时 alpha 只剩 `sin(w0) · √2 / 2`。
const Q: f32 = FRAC_1_SQRT_2;

/// 软削顶的拐点：|x| 不超过它时完全透明，超过后平滑压向 1.0。
const KNEE: f32 = 0.95;

/// 内部分支允许的绝对值上限，防止极端输入把滤波器状态推到无穷。
const INTERNAL_LIMIT: f32 = 4.0;

/// 一个模式档的参数：低频搁架分频点、该档最大提升量、高频混合比。
///
/// 档位越靠后低频越靠下、提升越多，高频也混得越多——A 最自然，D 最厚最亮。
/// 依次对应界面上的 A / B / C / D 四个按钮。
#[derive(Clone, Copy)]
struct ModeSpec {
    /// 低搁架的转折频率（Hz）。
    fc: f32,
    /// Amount = 1.0 时低搁架的最大提升量（dB）。
    boost_db: f32,
    /// Amount = 1.0 时高频激励的混合比。
    blend: f32,
}

/// 四个模式的参数表，下标就是 `mode`（A=0 … D=3）。
const MODES: [ModeSpec; 4] = [
    ModeSpec { fc: 150.0, boost_db: 4.5, blend: 0.35 }, // A：自然
    ModeSpec { fc: 110.0, boost_db: 6.0, blend: 0.50 }, // B：饱满
    ModeSpec { fc: 220.0, boost_db: 3.5, blend: 0.65 }, // C：明亮
    ModeSpec { fc: 90.0, boost_db: 7.5, blend: 0.80 },  // D：厚重
];

/// 归一化后的双二阶系数（已除过 a0），可直接装进 [`Biquad`]。
#[derive(Clone, Copy)]
struct Coeffs {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
}

impl Coeffs {
    /// 单位增益（直通）：分母算不出来时用它兜底，保证永远有有限系数可用。
    const IDENTITY: Self = Self { b0: 1.0, b1: 0.0, b2: 0.0, a1: 0.0, a2: 0.0 };

    /// 把 RBJ 的原始系数按 a0 归一化；a0 非法时退化成直通。
    fn normalize(b0: f32, b1: f32, b2: f32, a0: f32, a1: f32, a2: f32) -> Self {
        if !a0.is_finite() || a0.abs() < 1.0e-12 {
            return Self::IDENTITY;
        }
        let inv = 1.0 / a0;
        let c = Self { b0: b0 * inv, b1: b1 * inv, b2: b2 * inv, a1: a1 * inv, a2: a2 * inv };
        if c.b0.is_finite() && c.b1.is_finite() && c.b2.is_finite()
            && c.a1.is_finite() && c.a2.is_finite()
        {
            c
        } else {
            Self::IDENTITY
        }
    }
}

/// 直接 II 转置型双二阶：五个系数 + 两个状态变量，每个声道各存一份。
///
/// 用转置型是为了数值稳定、状态少；`run` 是实时路径里被调用最多的函数。
#[derive(Clone, Copy)]
struct Biquad {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    s1: f32,
    s2: f32,
}

impl Default for Biquad {
    /// 默认是单位增益直通（系数 1/0/0/0/0，状态清零）。
    fn default() -> Self {
        Self { b0: 1.0, b1: 0.0, b2: 0.0, a1: 0.0, a2: 0.0, s1: 0.0, s2: 0.0 }
    }
}

impl Biquad {
    /// 只换系数、保留状态，所以调参数时不会把滤波器一下子打回零。
    fn set(&mut self, c: Coeffs) {
        self.b0 = c.b0;
        self.b1 = c.b1;
        self.b2 = c.b2;
        self.a1 = c.a1;
        self.a2 = c.a2;
    }

    /// 清空内部状态（切采样率或宿主重定位时用）。
    fn reset(&mut self) {
        self.s1 = 0.0;
        self.s2 = 0.0;
    }

    /// 过一个样本。
    #[inline]
    fn run(&mut self, x: f32) -> f32 {
        let y = self.b0 * x + self.s1;
        self.s1 = self.b1 * x - self.a1 * y + self.s2;
        self.s2 = self.b2 * x - self.a2 * y;
        // 长尾音衰减到极小值时把它按 0 处理，避免非规格化数拖慢实时线程。
        if y.abs() < 1.0e-20 { 0.0 } else { y }
    }
}

/// 一个声道的全部状态：低搁架 + 高频支路。
#[derive(Clone, Copy, Default)]
struct Channel {
    shelf: Biquad,
    hp: Biquad,
}

impl Channel {
    fn reset(&mut self) {
        self.shelf.reset();
        self.hp.reset();
    }
}

/// RBJ 低搁架（shelf slope S = 1），`gain_db` 为 0 时系数正好是单位增益。
///
/// A = 10^(gain/40)；S = 1 让 `(1/S - 1)` 项消失，alpha 简化为 `sin(w0)·√2/2`。
fn low_shelf(fs: f32, fc: f32, gain_db: f32) -> Coeffs {
    let a = 10.0f32.powf(gain_db / 40.0);
    let (sin_w, cos_w) = (TAU * fc / fs).sin_cos();
    let alpha = sin_w * Q;
    let sqrt_a = a.sqrt();
    let ap1 = a + 1.0;
    let am1 = a - 1.0;
    let two_sqrt_a_alpha = 2.0 * sqrt_a * alpha;

    let b0 = a * (ap1 - am1 * cos_w + two_sqrt_a_alpha);
    let b1 = 2.0 * a * (am1 - ap1 * cos_w);
    let b2 = a * (ap1 - am1 * cos_w - two_sqrt_a_alpha);
    let a0 = ap1 + am1 * cos_w + two_sqrt_a_alpha;
    let a1 = -2.0 * (am1 + ap1 * cos_w);
    let a2 = ap1 + am1 * cos_w - two_sqrt_a_alpha;

    Coeffs::normalize(b0, b1, b2, a0, a1, a2)
}

/// RBJ 二阶高通（Q = 0.707）：把 3 kHz 以上的中高频单独取出来做激励。
fn highpass(fs: f32, fc: f32) -> Coeffs {
    let (sin_w, cos_w) = (TAU * fc / fs).sin_cos();
    let alpha = sin_w / (2.0 * Q);

    let b0 = (1.0 + cos_w) * 0.5;
    let b1 = -(1.0 + cos_w);
    let b2 = b0;
    let a0 = 1.0 + alpha;
    let a1 = -2.0 * cos_w;
    let a2 = 1.0 - alpha;

    Coeffs::normalize(b0, b1, b2, a0, a1, a2)
}

/// 软削顶：|x| ≤ [`KNEE`] 时完全透明，超过后平滑地压向 ±1，不会硬切。
#[inline]
fn soft_clip(x: f32) -> f32 {
    if !x.is_finite() {
        // NaN / 无穷来自上游的坏样本：给个有限的确定值，别让它继续传播。
        return if x > 0.0 {
            1.0
        } else if x < 0.0 {
            -1.0
        } else {
            0.0
        };
    }
    let a = x.abs();
    if a <= KNEE {
        return x;
    }
    let over = a - KNEE;
    let y = KNEE + (1.0 - KNEE) * over / (over + (1.0 - KNEE));
    if x.is_sign_negative() { -y } else { y }
}

/// 处理一个样本：低搁架 + 高通激励，再乘输出增益、夹紧、软削顶。
#[inline]
fn shape(ch: &mut Channel, x: f32, drive: f32, blend: f32, gain: f32) -> f32 {
    // 低频：整段信号过搁架，只有低频被抬起来。
    let low = ch.shelf.run(x);
    // 高频：从原始信号里取出 3 kHz 以上，驱动量随 Amount 变大，tanh 做软饱和。
    let high = ch.hp.run(x);
    let exciter = (high * drive).tanh() * blend;

    // 输出补偿：Amount 越大，混进去的能量越多，增益随之下收一点。
    let y = (low + exciter) * gain;
    soft_clip(y.clamp(-INTERNAL_LIMIT, INTERNAL_LIMIT))
}

/// 把 Amount 夹到 0..1；NaN 当 0 处理。
fn clamp_amount(amount: f64) -> f32 {
    if amount.is_finite() { amount.clamp(0.0, 1.0) as f32 } else { 0.0 }
}

/// 把 Output 夹到 -24..12 dB；NaN 当 0 dB 处理。
fn clamp_output_db(db: f64) -> f32 {
    if db.is_finite() { db.clamp(-24.0, 12.0) as f32 } else { 0.0 }
}

/// 采样率消毒：非有限值或 ≤ 0 一律退回 48 kHz。
fn clamp_rate(rate: f64) -> f32 {
    if rate.is_finite() && rate > 0.0 { rate as f32 } else { DEFAULT_RATE }
}

/// Soundgoodizer 的处理器状态：采样率 + 两个声道各一组滤波器。
///
/// 参数（Amount / Mode / Output）每次 [`Soundgoodizer::process`] 都会重新换算系数，
/// 所以这里不存它们，也就不会出现「改完参数忘了刷新」的问题。
pub struct Soundgoodizer {
    /// 当前采样率（已消毒，永远 > 0）。
    rate: f32,
    /// 左右两个声道，索引 0 = 左，1 = 右。
    channels: [Channel; 2],
}

impl Default for Soundgoodizer {
    fn default() -> Self {
        Self { rate: DEFAULT_RATE, channels: [Channel::default(); 2] }
    }
}

impl Soundgoodizer {
    /// 设置采样率并清空滤波器状态；0 / 负数 / NaN 都安全地退回 48 kHz。
    pub fn set_sample_rate(&mut self, rate: f64) {
        self.rate = clamp_rate(rate);
        self.reset();
    }

    /// 清空两个声道的滤波器状态，系数保留（下次 `process` 会重算）。
    pub fn reset(&mut self) {
        for ch in &mut self.channels {
            ch.reset();
        }
    }

    /// 处理一块立体声：左右各自独立跑一遍信号链。
    ///
    /// `amount` 是 0..1 的 Amount，`mode` 是 0..3 的 A/B/C/D（自动夹紧），
    /// `output_db` 是 -24..12 dB 的输出增益。实时路径里没有分配。
    pub fn process(
        &mut self,
        left: &mut [f32],
        right: &mut [f32],
        amount: f64,
        mode: i32,
        output_db: f64,
    ) {
        let amount = clamp_amount(amount);
        let mode = mode.clamp(0, MODES.len() as i32 - 1) as usize;
        let output_db = clamp_output_db(output_db);
        let spec = MODES[mode];

        // 分频点不能越过奈奎斯特频率，采样率很低时（或 0 被消毒成 48 kHz 之前）
        // 也能算出有限系数。
        let nyquist_guard = self.rate * 0.45;
        let shelf_fc = spec.fc.min(nyquist_guard);
        let high_fc = HIGH_FC.min(nyquist_guard);

        // 每块只算一次系数（几次 sin/cos，不在样本循环里）。
        let shelf = low_shelf(self.rate, shelf_fc, amount * spec.boost_db);
        let hp = highpass(self.rate, high_fc);
        for ch in &mut self.channels {
            ch.shelf.set(shelf);
            ch.hp.set(hp);
        }

        // tanh 的驱动量：Amount 越大越用力，激励也越明显。
        let drive = 2.0 + 3.0 * amount;
        let blend = spec.blend * amount;
        // Output 增益 + 随 Amount 微收的补偿（最多收 10%）。
        let gain = 10.0f32.powf(output_db / 20.0) * (1.0 - 0.1 * amount);

        let frames = left.len().min(right.len());
        {
            let [l_ch, r_ch] = &mut self.channels;
            for i in 0..frames {
                left[i] = shape(l_ch, left[i], drive, blend, gain);
                right[i] = shape(r_ch, right[i], drive, blend, gain);
            }
        }

        // 宿主偶尔会给不等长的缓冲区：剩下的样本按单声道各自处理，不丢音。
        if left.len() > frames {
            let ch = &mut self.channels[0];
            for x in &mut left[frames..] {
                *x = shape(ch, *x, drive, blend, gain);
            }
        }
        if right.len() > frames {
            let ch = &mut self.channels[1];
            for x in &mut right[frames..] {
                *x = shape(ch, *x, drive, blend, gain);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Amount = 0、Output = 0 时应该就是直通（误差只来自浮点舍入）。
    #[test]
    fn amount_zero_passes_through() {
        let mut g = Soundgoodizer::default();
        g.set_sample_rate(48_000.0);
        let input: Vec<f32> = (0..512).map(|i| 0.5 * (i as f32 * 0.01).sin()).collect();
        let mut left = input.clone();
        let mut right = input.clone();
        g.process(&mut left, &mut right, 0.0, 3, 0.0);
        for (out, want) in left.iter().zip(input.iter()) {
            assert!((out - want).abs() < 1.0e-5, "左声道不够直通：{out} vs {want}");
        }
    }

    /// 采样率 0、参数越界也不该 panic，输出必须是有限值。
    #[test]
    fn zero_rate_and_out_of_range_params_are_safe() {
        let mut g = Soundgoodizer::default();
        g.set_sample_rate(0.0);
        let mut left = [0.25f32; 64];
        let mut right = [-0.25f32; 64];
        g.process(&mut left, &mut right, 5.0, 99, 100.0);
        for s in left.iter().chain(right.iter()) {
            assert!(s.is_finite());
            assert!(s.abs() <= 1.0);
        }
    }

    /// 四个模式各跑一遍，输出都应在 ±1 之内。
    #[test]
    fn every_mode_stays_within_the_soft_clip() {
        let mut g = Soundgoodizer::default();
        g.set_sample_rate(44_100.0);
        for mode in 0..4 {
            let mut left = [0.8f32; 128];
            let mut right = [-0.8f32; 128];
            g.process(&mut left, &mut right, 1.0, mode, 12.0);
            for s in left.iter().chain(right.iter()) {
                assert!(s.is_finite() && s.abs() <= 1.0);
            }
        }
    }
}
