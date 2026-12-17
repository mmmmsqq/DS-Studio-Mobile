//! 低频增强的 DSP：低通取低频 → tanh 饱和产生谐波 → 加回原信号 → 整体过 RBJ 低搁架。
//!
//! 每个声道各有一套状态（两个二阶节：低通与低搁架），逐样点算：
//!
//! 1. 低频段：二阶 Butterworth 低通（Q = 1/√2，截止 `freq`）从输入里取出低频；
//! 2. 谐波：低频乘上 `1 + harmonics × 3` 的驱动量过 `tanh` 软饱和，产生的谐波乘 `harmonics`
//!    加回原信号（`harmonics = 0` 时一点都不加）；
//! 3. 搁架：整个信号过 RBJ 低搁架（Q = 0.7，转折 `freq`，增益 `boost / 100 × 15` dB）；
//! 4. 干湿混合：和输入的干声按 `mix` 线性混合。
//!
//! 系数每块算一次（不是每个样点），实时路径里没有分配、加锁和 panic。内部状态是 f64、进出是 f32；
//! 采样率非法（0、负数、非有限值）退回 48 kHz，频率再夹到奈奎斯特频率以下，保证系数永远可算。
//! 输出末尾还有一道 ±4 的硬安全网，坏样本（NaN / 无穷）不会传下去。

use std::f64::consts::{FRAC_1_SQRT_2, TAU};

/// 默认采样率：还没收到 `set_sample_rate`、或者采样率非法时用它。
const DEFAULT_RATE: f64 = 48_000.0;

/// Freq 的下限 / 上限（Hz），和界面上的范围一致。
const MIN_HZ: f64 = 30.0;
const MAX_HZ: f64 = 300.0;

/// 低通的 Q：二阶 Butterworth 是 1/√2。
const LOWPASS_Q: f64 = FRAC_1_SQRT_2;

/// 低搁架的 Q。
const SHELF_Q: f64 = 0.7;

/// Boost 满 100 % 时的搁架提升量（dB）。
const MAX_BOOST_DB: f64 = 15.0;

/// 谐波支路的驱动量：`harmonics = 1` 时低频被放大到 4 倍再过 tanh。
const HARMONIC_DRIVE: f64 = 3.0;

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

    /// 这个二阶节在 `hz` 处的幅度（线性，不是 dB）。
    fn magnitude(self, hz: f64, fs: f64) -> f64 {
        let w = TAU * hz / fs;
        let (sin_w, cos_w) = w.sin_cos();
        let (sin_2w, cos_2w) = (2.0 * w).sin_cos();
        // 分子：b0 + b1·z⁻¹ + b2·z⁻²，z⁻¹ = e^{-jw}。
        let num_re = self.b0 + self.b1 * cos_w + self.b2 * cos_2w;
        let num_im = -(self.b1 * sin_w + self.b2 * sin_2w);
        // 分母：1 + a1·z⁻¹ + a2·z⁻²。
        let den_re = 1.0 + self.a1 * cos_w + self.a2 * cos_2w;
        let den_im = -(self.a1 * sin_w + self.a2 * sin_2w);
        let num = (num_re * num_re + num_im * num_im).sqrt();
        let den = (den_re * den_re + den_im * den_im).sqrt();
        if den > 1.0e-12 { num / den } else { 1.0 }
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

/// 一个声道的状态：取低频的低通 + 整体的低搁架。
#[derive(Clone, Copy, Debug, Default)]
struct Channel {
    low: Biquad,
    shelf: Biquad,
}

impl Channel {
    fn reset(&mut self) {
        self.low.reset();
        self.shelf.reset();
    }

    /// 一个样点：低通取低频 → tanh 饱和出谐波 → 和原信号相加 → 整体过搁架。
    #[inline]
    fn step(&mut self, x: f64, drive: f64, amount: f64) -> f64 {
        let low = self.low.run(x);
        let shaped = (low * drive).tanh() * amount;
        self.shelf.run(x + shaped)
    }
}

/// 左右声道各自独立的低频增强器。
#[derive(Clone, Copy, Debug)]
pub struct BassBoost {
    rate: f64,
    ch: [Channel; 2],
}

impl BassBoost {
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

    /// `freq` 转折频率（Hz）、`boost` / `harmonics` / `mix` 都是界面上 0..100 的百分数。
    ///
    /// 块长为 0 时什么也不做；左右长度取短的那个。
    pub fn process(
        &mut self,
        left: &mut [f32],
        right: &mut [f32],
        freq: f64,
        boost: f64,
        harmonics: f64,
        mix: f64,
    ) {
        let n = left.len().min(right.len());
        if n == 0 {
            return;
        }
        let freq = clamp_freq(freq, self.rate);
        let boost = percent(boost);
        let harmonics = percent(harmonics);
        let mix = percent(mix) / 100.0;
        let dry = 1.0 - mix;

        // 每块重算一次系数：调参数时立刻生效，样点循环里只剩乘加。
        let low = lowpass(self.rate, freq);
        let shelf = low_shelf(self.rate, freq, boost / 100.0 * MAX_BOOST_DB);
        let drive = 1.0 + harmonics / 100.0 * HARMONIC_DRIVE;
        let amount = harmonics / 100.0;
        for ch in &mut self.ch {
            ch.low.set(low);
            ch.shelf.set(shelf);
        }

        for i in 0..n {
            let xl = left[i] as f64;
            let xr = right[i] as f64;
            let wl = self.ch[0].step(xl, drive, amount);
            let wr = self.ch[1].step(xr, drive, amount);
            left[i] = limit(dry * xl + mix * wl) as f32;
            right[i] = limit(dry * xr + mix * wr) as f32;
        }
    }
}

/// 画图用：`boost` 百分数、转折 `freq` 的低搁架在 `hz` 处的幅度（dB）。
///
/// 和 DSP 用同一份 RBJ 系数，井里的曲线不会和听到的声音对不上。
pub fn shelf_db(hz: f64, freq: f64, boost: f64, rate: f64) -> f64 {
    let rate = clamp_rate(rate);
    let freq = clamp_freq(freq, rate);
    let boost_db = percent(boost) / 100.0 * MAX_BOOST_DB;
    let c = low_shelf(rate, freq, boost_db);
    // 采样率再低也要留出一个能比的区间（夹取的下限不能高过上限）。
    let top = (rate * 0.49).max(2.0);
    let hz = if hz.is_finite() { hz.clamp(1.0, top) } else { 100.0 };
    20.0 * c.magnitude(hz, rate).max(1.0e-9).log10()
}

/// RBJ 二阶 Butterworth 低通（Q = 1/√2）：从输入里取出低频段。
fn lowpass(fs: f64, fc: f64) -> Coeffs {
    let (sin_w, cos_w) = (TAU * fc / fs).sin_cos();
    let alpha = sin_w / (2.0 * LOWPASS_Q);

    let b0 = (1.0 - cos_w) * 0.5;
    let b1 = 1.0 - cos_w;
    let b2 = b0;
    let a0 = 1.0 + alpha;
    let a1 = -2.0 * cos_w;
    let a2 = 1.0 - alpha;

    Coeffs::normalize(b0, b1, b2, a0, a1, a2)
}

/// RBJ 低搁架（Q = 0.7）：`gain_db` 为 0 时系数正好是单位增益，一点不碰信号。
fn low_shelf(fs: f64, fc: f64, gain_db: f64) -> Coeffs {
    let a = 10f64.powf(gain_db / 40.0);
    let (sin_w, cos_w) = (TAU * fc / fs).sin_cos();
    let alpha = sin_w / (2.0 * SHELF_Q);
    let sqrt_a = a.sqrt();
    let (ap1, am1) = (a + 1.0, a - 1.0);
    let two_sqrt_a_alpha = 2.0 * sqrt_a * alpha;

    let b0 = a * (ap1 - am1 * cos_w + two_sqrt_a_alpha);
    let b1 = 2.0 * a * (am1 - ap1 * cos_w);
    let b2 = a * (ap1 - am1 * cos_w - two_sqrt_a_alpha);
    let a0 = ap1 + am1 * cos_w + two_sqrt_a_alpha;
    let a1 = -2.0 * (am1 + ap1 * cos_w);
    let a2 = ap1 + am1 * cos_w - two_sqrt_a_alpha;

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

/// 频率消毒：非有限值按 80 Hz；夹到 30..300，再保证在奈奎斯特频率以下。
fn clamp_freq(freq: f64, rate: f64) -> f64 {
    let f = if freq.is_finite() { freq.clamp(MIN_HZ, MAX_HZ) } else { 80.0 };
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

    /// 一段正弦，左右相同。
    fn sine(hz: f64, amp: f64, n: usize) -> (Vec<f32>, Vec<f32>) {
        let phase = std::f64::consts::TAU * hz / RATE;
        let x: Vec<f32> = (0..n).map(|i| (amp * (phase * i as f64).sin()) as f32).collect();
        (x.clone(), x)
    }

    /// 均方根。
    fn rms(x: &[f32]) -> f64 {
        if x.is_empty() {
            return 0.0;
        }
        (x.iter().map(|&v| (v as f64) * (v as f64)).sum::<f64>() / x.len() as f64).sqrt()
    }

    /// Boost 和 Harmonics 都关掉时整条链是直通的：搁架 0 dB 正好是单位增益、谐波一点都不加，
    /// 和 Mix 多少无关；只把谐波打开就不再直通。
    #[test]
    fn zero_boost_and_zero_harmonics_pass_the_signal_through() {
        let n = 9_600;
        let (mut l, mut r) = sine(60.0, 0.4, n);
        let (dry_l, dry_r) = (l.clone(), r.clone());

        let mut bb = BassBoost::new(RATE);
        bb.process(&mut l, &mut r, 80.0, 0.0, 0.0, 100.0);
        for i in 0..n {
            assert!((l[i] - dry_l[i]).abs() < 1e-6, "样点 {i}：{} 应等于 {}", l[i], dry_l[i]);
            assert!((r[i] - dry_r[i]).abs() < 1e-6, "样点 {i}：{} 应等于 {}", r[i], dry_r[i]);
        }

        // 干湿混合的两边是同一个信号，Mix 换一个值也一样。
        let (mut l2, mut r2) = (dry_l.clone(), dry_r.clone());
        bb.reset();
        bb.process(&mut l2, &mut r2, 120.0, 0.0, 0.0, 35.0);
        for i in 0..n {
            assert!((l2[i] - dry_l[i]).abs() < 1e-6, "Mix 35% 时样点 {i}：{}", l2[i]);
            assert!((r2[i] - dry_r[i]).abs() < 1e-6);
        }

        // 只开谐波：低频被 tanh 饱和过再叠回去，肯定和干声不一样。
        let (mut l3, mut r3) = (dry_l.clone(), dry_r.clone());
        bb.reset();
        bb.process(&mut l3, &mut r3, 80.0, 0.0, 60.0, 100.0);
        assert!((0..n).any(|i| (l3[i] - dry_l[i]).abs() > 1e-3), "谐波一点没加进去");
    }

    /// Boost 在 60 Hz 处真的把低频抬起来了，抬多少和画图用的那条曲线对得上。
    #[test]
    fn boost_lifts_60_hz() {
        let n = 48_000;
        let (mut l, mut r) = sine(60.0, 0.25, n);
        let dry = rms(&l);
        assert!(dry > 0.1);

        let mut bb = BassBoost::new(RATE);
        bb.process(&mut l, &mut r, 80.0, 100.0, 0.0, 100.0);
        let gain = rms(&l[n - 12_000..]) / dry;
        // 80 Hz、+15 dB 的低搁架在 60 Hz 上大约 +10.7 dB（×3.4）：至少要 2 倍，也不该多到离谱。
        assert!(gain > 2.0, "60 Hz 只抬了 {gain:.2} 倍");
        assert!(gain < 6.0, "60 Hz 抬得太多：{gain:.2} 倍");
        // 左右各走各的状态，但输入一样，输出也该一样。
        let right = rms(&r[n - 12_000..]);
        assert!((right - gain * dry).abs() < 1e-6, "左右不一致：{right} 对 {gain:.4}");
        // 和画图用的响应曲线一致（2 % 以内）。
        let plotted = 10f64.powf(shelf_db(60.0, 80.0, 100.0, RATE) / 20.0);
        assert!((gain / plotted - 1.0).abs() < 0.02, "曲线 {plotted:.2} 倍，声音 {gain:.2} 倍");
    }

    /// 谐波开到最大、输入又响又低时输出仍然有限、不越过 ±4；采样率 0 / NaN 退回 48 kHz，
    /// 越界和 NaN 的参数都被夹住。
    #[test]
    fn heavy_harmonics_stay_finite_and_inside_the_safety_net() {
        let n = 48_000;
        let (mut l, mut r) = sine(45.0, 0.95, n);
        let mut bb = BassBoost::new(RATE);
        bb.process(&mut l, &mut r, 45.0, 100.0, 100.0, 100.0);
        for i in 0..n {
            assert!(l[i].is_finite() && r[i].is_finite(), "样点 {i} 不是有限数");
            assert!(l[i].abs() <= 4.0 && r[i].abs() <= 4.0, "样点 {i} 越过 ±4：{}", l[i]);
        }

        // 采样率 0 / NaN 一律退回 48 kHz。
        let mut zero = BassBoost::new(0.0);
        assert_eq!(zero.rate, RATE);
        zero.set_sample_rate(f64::NAN);
        assert_eq!(zero.rate, RATE);

        // 频率 NaN、Boost 为负、Harmonics 与 Mix 越界：夹住之后照样只出有限、不越界的样点。
        let (mut l2, mut r2) = sine(60.0, 0.5, 4_800);
        zero.process(&mut l2, &mut r2, f64::NAN, -50.0, 250.0, 500.0);
        for i in 0..4_800 {
            assert!(l2[i].is_finite() && r2[i].is_finite(), "样点 {i} 不是有限数");
            assert!(l2[i].abs() <= 4.0 && r2[i].abs() <= 4.0, "样点 {i} 越过 ±4：{}", l2[i]);
        }
    }
}
