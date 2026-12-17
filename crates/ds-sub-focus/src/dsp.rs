//! DS Bass Focus 的 DSP：二阶 Butterworth 分频 → 低频单声道化与 tanh 饱和 → 和干声混合。
//!
//! 每个声道各有一套状态（低通 + 高通两只二阶节），逐样点算：
//!
//! 1. 分频：二阶 Butterworth 低通 / 高通（Q = 1/√2）把输入切成低频段与高频段；
//! 2. 低段：`mid = (low_l + low_r) / 2`，按 `focus` 把左右低频向 mid 靠——
//!    `low = low × (1 - focus) + mid × focus`，focus = 100 % 时左右低频完全相同（单声道）；
//! 3. 饱和：低频段乘 `1 + 5 × drive` 再过 `tanh`，drive = 0 时是增益 1 的软削波；
//! 4. 高频段：左右各自的高通结果，立体声一点也不碰；
//! 5. 混合：`out = dry × (1 - mix) + (低频段 + 高频段) × mix`。
//!
//! 系数每块算一次（不是每个样点），实时路径里没有分配、加锁和 panic。内部状态是 f64、进出是 f32；
//! 采样率非法（0、负数、非有限值）退回 48 kHz，分频点夹到 30..120 Hz 并保证在奈奎斯特频率以下。
//! 输出末尾还有一道 ±4 的硬安全网，坏样本（NaN / 无穷）不会传下去。

use std::f64::consts::{FRAC_1_SQRT_2, TAU};

/// 默认采样率：还没收到 `set_sample_rate`、或者采样率非法时用它。
const DEFAULT_RATE: f64 = 48_000.0;

/// Freq 的下限 / 上限（Hz），和界面上的范围一致。
const MIN_HZ: f64 = 30.0;
const MAX_HZ: f64 = 120.0;

/// 分频用的 Q：二阶 Butterworth 是 1/√2。
const BUTTER_Q: f64 = FRAC_1_SQRT_2;

/// Drive 满 100 % 时低频的饱和增益（1 + 5）。
const MAX_DRIVE: f64 = 5.0;

/// 输出的安全上限：正常信号远到不了这里，它只兜住病态输入和极端参数。
const LIMIT: f64 = 4.0;

/// 已归一化的二阶节系数（a0 已经除掉了）。
#[derive(Clone, Copy, Debug)]
struct Coeffs {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
}

impl Coeffs {
    /// 单位增益（直通）：a0 算不出来时用它兜底，保证永远有有限系数可用。
    const IDENTITY: Self = Self { b0: 1.0, b1: 0.0, b2: 0.0, a1: 0.0, a2: 0.0 };

    /// 把 RBJ 的原始系数按 a0 归一化；a0 非法时退化成直通。
    fn normalize(b0: f64, b1: f64, b2: f64, a0: f64, a1: f64, a2: f64) -> Self {
        if !a0.is_finite() || a0.abs() < 1.0e-12 {
            return Self::IDENTITY;
        }
        let inv = 1.0 / a0;
        let c = Self { b0: b0 * inv, b1: b1 * inv, b2: b2 * inv, a1: a1 * inv, a2: a2 * inv };
        if c.b0.is_finite()
            && c.b1.is_finite()
            && c.b2.is_finite()
            && c.a1.is_finite()
            && c.a2.is_finite()
        {
            c
        } else {
            Self::IDENTITY
        }
    }
}

/// 直接 II 转置型二阶节：五个系数 + 两个状态变量。
#[derive(Clone, Copy, Debug)]
struct Biquad {
    c: Coeffs,
    s1: f64,
    s2: f64,
}

impl Default for Biquad {
    fn default() -> Self {
        Self { c: Coeffs::IDENTITY, s1: 0.0, s2: 0.0 }
    }
}

impl Biquad {
    /// 只换系数、保留状态，所以调参数时不会把滤波器一下子打回零。
    fn set(&mut self, c: Coeffs) {
        self.c = c;
    }

    fn reset(&mut self) {
        self.s1 = 0.0;
        self.s2 = 0.0;
    }

    /// 过一个样本。
    #[inline]
    fn run(&mut self, x: f64) -> f64 {
        let y = self.c.b0 * x + self.s1;
        self.s1 = self.c.b1 * x - self.c.a1 * y + self.s2;
        self.s2 = self.c.b2 * x - self.c.a2 * y;
        // 长尾衰到极小值时按 0 处理，免得非规格化数拖慢实时线程。
        if y.abs() < 1.0e-20 { 0.0 } else { y }
    }
}

/// 一个声道的状态：低通 + 高通（分频的两半）。
#[derive(Clone, Copy, Debug, Default)]
struct Channel {
    low: Biquad,
    high: Biquad,
}

impl Channel {
    fn reset(&mut self) {
        self.low.reset();
        self.high.reset();
    }

    /// 一个样点：返回（低频段，高频段）。
    #[inline]
    fn split(&mut self, x: f64) -> (f64, f64) {
        (self.low.run(x), self.high.run(x))
    }
}

/// 左右声道各一套分频状态的低频聚焦器。
#[derive(Clone, Copy, Debug)]
pub struct SubFocus {
    rate: f64,
    ch: [Channel; 2],
}

impl SubFocus {
    /// 按采样率造一个；非法的采样率退回 48 kHz。
    pub fn new(rate: f64) -> Self {
        let mut s = Self { rate: clamp_rate(rate), ch: [Channel::default(); 2] };
        s.reset();
        s
    }

    pub fn set_sample_rate(&mut self, rate: f64) {
        self.rate = clamp_rate(rate);
        self.reset();
    }

    /// 忘掉滤波器状态（切采样率、宿主重定位时用）。
    pub fn reset(&mut self) {
        for ch in &mut self.ch {
            ch.reset();
        }
    }

    /// `freq` 分频点（Hz）；`focus` / `drive` / `mix` 都是界面上 0..100 的百分数。
    ///
    /// 块长为 0 时什么也不做；左右长度取短的那个。
    pub fn process(
        &mut self,
        left: &mut [f32],
        right: &mut [f32],
        freq: f64,
        focus: f64,
        drive: f64,
        mix: f64,
    ) {
        let n = left.len().min(right.len());
        if n == 0 {
            return;
        }
        let freq = clamp_freq(freq, self.rate);
        let focus = percent(focus) / 100.0;
        let drive = 1.0 + percent(drive) / 100.0 * MAX_DRIVE;
        let mix = percent(mix) / 100.0;
        let dry = 1.0 - mix;

        // 每块重算一次系数：调参数时立刻生效，样点循环里只剩乘加。
        let low = lowpass(self.rate, freq);
        let high = highpass(self.rate, freq);
        for ch in &mut self.ch {
            ch.low.set(low);
            ch.high.set(high);
        }

        for i in 0..n {
            let xl = left[i] as f64;
            let xr = right[i] as f64;
            let (low_l, high_l) = self.ch[0].split(xl);
            let (low_r, high_r) = self.ch[1].split(xr);
            // 低频段向单声道收：mid_low = lowpass((l + r) / 2)（低通是线性的，正好是两个低频段的平均）。
            // focus = 0 时原样，focus = 1 时左右都等于 mid_low。
            let mid_low = (low_l + low_r) * 0.5;
            let low_l = (low_l * (1.0 - focus) + mid_low * focus) * drive;
            let low_r = (low_r * (1.0 - focus) + mid_low * focus) * drive;
            // 高频段保持各自的立体声；两段相加后和干声按 mix 混合。
            let wet_l = low_l.tanh() + high_l;
            let wet_r = low_r.tanh() + high_r;
            left[i] = limit(dry * xl + mix * wet_l) as f32;
            right[i] = limit(dry * xr + mix * wet_r) as f32;
        }
    }
}

/// RBJ 二阶 Butterworth 低通（Q = 1/√2）：从输入里取出低频段。
fn lowpass(fs: f64, fc: f64) -> Coeffs {
    let (sin_w, cos_w) = (TAU * fc / fs).sin_cos();
    let alpha = sin_w / (2.0 * BUTTER_Q);

    let b0 = (1.0 - cos_w) * 0.5;
    let b1 = 1.0 - cos_w;
    let b2 = b0;
    let a0 = 1.0 + alpha;
    let a1 = -2.0 * cos_w;
    let a2 = 1.0 - alpha;

    Coeffs::normalize(b0, b1, b2, a0, a1, a2)
}

/// RBJ 二阶 Butterworth 高通（Q = 1/√2）：分频的另一半。
fn highpass(fs: f64, fc: f64) -> Coeffs {
    let (sin_w, cos_w) = (TAU * fc / fs).sin_cos();
    let alpha = sin_w / (2.0 * BUTTER_Q);

    let b0 = (1.0 + cos_w) * 0.5;
    let b1 = -(1.0 + cos_w);
    let b2 = b0;
    let a0 = 1.0 + alpha;
    let a1 = -2.0 * cos_w;
    let a2 = 1.0 - alpha;

    Coeffs::normalize(b0, b1, b2, a0, a1, a2)
}

/// 百分数消毒：非有限值当 0，其余夹到 0..100。
fn percent(v: f64) -> f64 {
    if v.is_finite() { v.clamp(0.0, 100.0) } else { 0.0 }
}

/// 采样率消毒：非有限值或 ≤ 0 一律退回 48 kHz。
fn clamp_rate(rate: f64) -> f64 {
    if rate.is_finite() && rate > 0.0 { rate } else { DEFAULT_RATE }
}

/// 频率消毒：非有限值按 60 Hz；夹到 30..120，再保证在奈奎斯特频率以下。
fn clamp_freq(freq: f64, rate: f64) -> f64 {
    let f = if freq.is_finite() { freq.clamp(MIN_HZ, MAX_HZ) } else { 60.0 };
    f.min((rate * 0.45).max(1.0))
}

/// 输出安全网：±4 以内原样，越界的硬夹住；NaN / 无穷当 0，不往下一级传。
#[inline]
fn limit(y: f64) -> f64 {
    if y.is_finite() { y.clamp(-LIMIT, LIMIT) } else { 0.0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f64 = 48_000.0;

    /// 一段正弦，左右各自给幅度（同相）。
    fn sine(hz: f64, amp: f64, n: usize) -> Vec<f32> {
        let phase = TAU * hz / RATE;
        (0..n).map(|i| (amp * (phase * i as f64).sin()) as f32).collect()
    }

    /// Mix = 0 时整条链是直通的：分频、单声道化、饱和都白算，输出和输入逐样点相同。
    #[test]
    fn mix_zero_is_a_pure_pass_through() {
        let n = 9_600;
        let dry_l = sine(70.0, 0.4, n);
        let dry_r = sine(45.0, 0.25, n);

        // 参数随便拉：Mix 为 0 时一个样点都不该变。
        for (freq, focus, drive, mix) in [(60.0, 70.0, 25.0, 0.0), (30.0, 100.0, 100.0, 0.0)] {
            let mut l = dry_l.clone();
            let mut r = dry_r.clone();
            let mut sf = SubFocus::new(RATE);
            sf.process(&mut l, &mut r, freq, focus, drive, mix);
            for i in 0..n {
                assert!((l[i] - dry_l[i]).abs() < 1e-6, "mix = 0 时左声道的样点 {i} 变了：{}", l[i]);
                assert!((r[i] - dry_r[i]).abs() < 1e-6, "mix = 0 时右声道的样点 {i} 变了：{}", r[i]);
            }
        }
    }

    /// Focus = 100 时低频段被拉到同一个 mid 上：左右输出只差高通留下的一点点泄漏。
    #[test]
    fn full_focus_collapses_the_low_band_to_mono() {
        let n = 48_000;
        // 5 Hz 的低频：高通在 120 Hz 上几乎全挡住，左右幅度不同，正好看单声道化。
        let make = || (sine(5.0, 0.8, n), sine(5.0, 0.2, n));

        let (mut l0, mut r0) = make();
        let mut wide = SubFocus::new(RATE);
        wide.process(&mut l0, &mut r0, 120.0, 0.0, 0.0, 100.0);
        let before = (0..n).map(|i| (l0[i] - r0[i]).abs()).fold(0.0f32, f32::max);
        assert!(before > 0.1, "focus = 0 时左右低频不该一样宽：{before}");

        let (mut l1, mut r1) = make();
        let mut mono = SubFocus::new(RATE);
        mono.process(&mut l1, &mut r1, 120.0, 100.0, 0.0, 100.0);
        // 前 1/4 段让滤波器稳定下来，之后逐样点比。
        let mut worst = 0.0f32;
        for i in n / 4..n {
            worst = worst.max((l1[i] - r1[i]).abs());
        }
        assert!(worst < 5e-3, "focus = 100 时低频左右还差 {worst}");
    }

    /// Drive 开到最大、输入又热又低时输出仍然有限、不越过 ±4；采样率 0 / NaN 退回 48 kHz，
    /// 越界和 NaN 的参数都被夹住。
    #[test]
    fn heavy_drive_stays_finite_and_inside_the_safety_net() {
        let n = 48_000;
        let mut l = sine(35.0, 0.95, n);
        let mut r: Vec<f32> = l.iter().map(|&x| -x).collect();
        let mut sf = SubFocus::new(RATE);
        sf.process(&mut l, &mut r, 30.0, 100.0, 100.0, 100.0);
        for i in 0..n {
            assert!(l[i].is_finite() && r[i].is_finite(), "样点 {i} 不是有限数");
            assert!(l[i].abs() <= 4.0 && r[i].abs() <= 4.0, "样点 {i} 越过 ±4：{}", l[i]);
        }

        // 采样率 0 / NaN 一律退回 48 kHz。
        let mut zero = SubFocus::new(0.0);
        assert_eq!(zero.rate, RATE);
        zero.set_sample_rate(f64::NAN);
        assert_eq!(zero.rate, RATE);

        // 分频点 NaN、Focus 为负、Drive 与 Mix 越界：夹住之后照样只出有限、不越界的样点。
        let mut l2 = sine(60.0, 0.5, 4_800);
        let mut r2 = sine(60.0, 0.5, 4_800);
        zero.process(&mut l2, &mut r2, f64::NAN, -50.0, 250.0, 500.0);
        for i in 0..4_800 {
            assert!(l2[i].is_finite() && r2[i].is_finite(), "样点 {i} 不是有限数");
            assert!(l2[i].abs() <= 4.0 && r2[i].abs() <= 4.0, "样点 {i} 越过 ±4：{}", l2[i]);
        }
    }
}
