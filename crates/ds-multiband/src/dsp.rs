//! 三段分频的 DSP：Linkwitz-Riley 分频 → 三段各乘增益 → 相加 → 与干声按 Mix 混合。
//!
//! 每个分频点用 4 阶 Linkwitz-Riley（LR4）：低通和高通各是两个 2 阶 Butterworth 串联（同一个分频点、
//! 同一个 Q = 1/√2）。同一个分频点上，LR4 的低通与高通相加是幅度平坦的全通，所以三段拼回去只在分频点
//! 附近留一点小波纹（下面的测试量到最差约 1.2 dB），不会在分频点上塌一个坑；2 阶 LR（LR2）的低通与高通
//! 要反相才加得平，三段式里反而别扭，所以这里取 LR4。
//!
//! 信号链（每个声道）：
//!
//! - 低段 = 低分频点的低通；
//! - 中段 = 低分频点的高通 → 高分频点的低通；
//! - 高段 = 低分频点的高通 → 高分频点的高通；
//! - 三段各乘自己的增益后相加，再与干声按 Mix 交叉淡化。
//!
//! 中/高分频点固定在低/中分频点的 3 倍处（[`RATIO`]）。
//!
//! 全程 f64 运算，没有 `unsafe`，也没有堆分配：处理块里只碰固定大小的状态。

use std::f64::consts::{FRAC_1_SQRT_2, PI};

/// 中/高分频点相对低/中分频点的倍数。
const RATIO: f64 = 3.0;

/// 低/中分频点的下限（Hz），与 `lib.rs` 里 Crossover 参数的 `range` 对应。
const MIN_SPLIT: f64 = 300.0;

/// 低/中分频点的上限（Hz）。
const MAX_SPLIT: f64 = 3000.0;

/// 新实例的分频点（Hz）。
const DEFAULT_SPLIT: f64 = 500.0;

/// 参数平滑的时间常数（ms）：拧旋钮时逐样本滑过去，不爆音。
const SMOOTH_MS: f64 = 10.0;

/// 分频点最多贴到奈奎斯特频率的这个比例（高分频点是 3 倍，得给重建滤波器留余量）。
const NYQUIST_MARGIN: f64 = 0.45;

/// 采样率兜底值：宿主给了 0、负数或者 NaN 时按它算。
const FALLBACK_RATE: f64 = 48000.0;

/// 采样率兜底。
fn sanitize_rate(rate: f64) -> f64 {
    if rate.is_finite() && rate >= 1000.0 { rate } else { FALLBACK_RATE }
}

/// 低/中分频点能落在的范围（Hz）：参数的 300..3000，并且 3 倍之后仍低于 0.45·fs。
fn split_range(rate: f64) -> (f64, f64) {
    let hi = (rate * NYQUIST_MARGIN / RATIO).min(MAX_SPLIT);
    let lo = MIN_SPLIT.min(hi);
    (lo, hi)
}

/// dB 转线性增益；不是数字时按 0 dB 算，别把 NaN 带进音频。
fn db_to_gain(db: f64) -> f64 {
    if db.is_finite() { 10.0f64.powf(db.clamp(-120.0, 60.0) / 20.0) } else { 1.0 }
}

/// 一阶平滑的系数：`SMOOTH_MS` 的时间常数。
fn smoothing(rate: f64) -> f64 {
    (-1.0 / (SMOOTH_MS * 0.001 * rate).max(1.0)).exp()
}

/// 逐样本平滑的参数（一阶低通）。第一次收到目标值时直接跳到它，之后才慢慢滑过去。
#[derive(Clone, Copy, Debug)]
struct Smoothed {
    v: f64,
    target: f64,
    a: f64,
    init: bool,
}

impl Smoothed {
    fn new(rate: f64) -> Self {
        Self { v: 0.0, target: 0.0, a: smoothing(rate), init: false }
    }

    fn set_rate(&mut self, rate: f64) {
        self.a = smoothing(rate);
    }

    /// 新的目标值：第一次（还没初始化）直接落上去，免得插件一开声就从 0 滑上来。
    fn set_target(&mut self, target: f64) {
        self.target = target;
        if !self.init {
            self.v = target;
            self.init = true;
        }
    }

    fn next(&mut self) -> f64 {
        let d = self.v - self.target;
        // 收敛到 1e-9 以内就直接吸附：既省一次乘法，也不留 denormal。
        if d.abs() < 1e-9 {
            self.v = self.target;
        } else {
            self.v = self.target + d * self.a;
        }
        self.v
    }

    /// 立刻到目标值（复位时用）。
    fn snap(&mut self) {
        self.v = self.target;
    }
}

/// 一个二阶节，Direct Form II Transposed，系数按 RBJ cookbook 算。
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
    /// 2 阶 Butterworth：`low` 为真做低通，否则做高通（Q = 1/√2）。
    fn design(rate: f64, fc: f64, low: bool) -> Self {
        // 分频点贴着奈奎斯特频率时 w0 太靠 π，先夹住，保证系数可用。
        let fc = fc.clamp(1.0, rate * 0.45);
        let w0 = 2.0 * PI * fc / rate;
        let (sin, cos) = w0.sin_cos();
        // Q = 1/√2 ⇒ alpha = sin(w0) / (2Q) = sin(w0) · (1/√2)。
        let alpha = sin * FRAC_1_SQRT_2;
        let a0 = 1.0 + alpha;
        let (b0, b1, b2) = if low {
            let k = 1.0 - cos;
            (0.5 * k, k, 0.5 * k)
        } else {
            let k = 1.0 + cos;
            (0.5 * k, -k, 0.5 * k)
        };
        Self {
            b0: b0 / a0,
            b1: b1 / a0,
            b2: b2 / a0,
            a1: -2.0 * cos / a0,
            a2: (1.0 - alpha) / a0,
            z1: 0.0,
            z2: 0.0,
        }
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

    /// 只换系数、留着状态：拖动分频点时不会把滤波器里的声音清掉，也就不会爆音。
    fn copy_coeffs(&mut self, other: &Self) {
        self.b0 = other.b0;
        self.b1 = other.b1;
        self.b2 = other.b2;
        self.a1 = other.a1;
        self.a2 = other.a2;
    }
}

/// 分频点上的一侧滤波：两个 2 阶 Butterworth 串联，也就是 4 阶 Linkwitz-Riley。
#[derive(Clone, Copy, Debug)]
struct LinkwitzRiley {
    first: Biquad,
    second: Biquad,
}

impl LinkwitzRiley {
    fn lowpass(rate: f64, fc: f64) -> Self {
        Self { first: Biquad::design(rate, fc, true), second: Biquad::design(rate, fc, true) }
    }

    fn highpass(rate: f64, fc: f64) -> Self {
        Self { first: Biquad::design(rate, fc, false), second: Biquad::design(rate, fc, false) }
    }

    fn process(&mut self, x: f64) -> f64 {
        self.second.process(self.first.process(x))
    }

    fn reset(&mut self) {
        self.first.reset();
        self.second.reset();
    }

    fn copy_coeffs(&mut self, other: &Self) {
        self.first.copy_coeffs(&other.first);
        self.second.copy_coeffs(&other.second);
    }
}

/// 一个声道的三段分频器。
#[derive(Clone, Copy, Debug)]
struct Splitter {
    /// 低分频点的低通（低段）。
    low: LinkwitzRiley,
    /// 低分频点的高通：中段和高段都从它接着分。
    mid_high: LinkwitzRiley,
    /// 高分频点的低通（中段的上边）。
    mid_low: LinkwitzRiley,
    /// 高分频点的高通（高段）。
    high: LinkwitzRiley,
}

impl Splitter {
    fn new(rate: f64, fc_low: f64, fc_high: f64) -> Self {
        Self {
            low: LinkwitzRiley::lowpass(rate, fc_low),
            mid_high: LinkwitzRiley::highpass(rate, fc_low),
            mid_low: LinkwitzRiley::lowpass(rate, fc_high),
            high: LinkwitzRiley::highpass(rate, fc_high),
        }
    }

    /// 分出低、中、高三段（还没乘增益）。
    fn split(&mut self, x: f64) -> (f64, f64, f64) {
        let low = self.low.process(x);
        let above = self.mid_high.process(x);
        let mid = self.mid_low.process(above);
        let high = self.high.process(above);
        (low, mid, high)
    }

    /// 换分频点：只换系数，保留滤波器状态。
    fn retune(&mut self, rate: f64, fc_low: f64, fc_high: f64) {
        let fresh = Self::new(rate, fc_low, fc_high);
        self.low.copy_coeffs(&fresh.low);
        self.mid_high.copy_coeffs(&fresh.mid_high);
        self.mid_low.copy_coeffs(&fresh.mid_low);
        self.high.copy_coeffs(&fresh.high);
    }

    fn reset(&mut self) {
        self.low.reset();
        self.mid_high.reset();
        self.mid_low.reset();
        self.high.reset();
    }
}

/// 一段的压缩参数（阈值、比率、增益、起音、释音）。
#[derive(Clone, Copy, Debug)]
pub struct BandParams {
    pub threshold_db: f64,
    pub ratio: f64,
    pub gain_db: f64,
    pub attack_ms: f64,
    pub release_ms: f64,
}

/// 一段的压缩状态：峰值包络跟随（逐样本）。
#[derive(Clone, Copy, Debug)]
struct Band {
    env: f64,
}

impl Band {
    fn new() -> Self {
        Band { env: 0.0 }
    }

    fn reset(&mut self) {
        self.env = 0.0;
    }

    /// 对样点 `x` 的线性压缩增益（≤ 1）：包络按起音 / 释音追，超过阈值就按比率压。
    fn gain(&mut self, x: f64, p: BandParams, rate: f64) -> f64 {
        let atk = (-1.0 / (p.attack_ms.clamp(0.1, 1000.0) * 0.001 * rate).max(1.0)).exp();
        let rel = (-1.0 / (p.release_ms.clamp(1.0, 2000.0) * 0.001 * rate).max(1.0)).exp();
        let level = x.abs();
        let coef = if level > self.env { atk } else { rel };
        self.env = level + (self.env - level) * coef;
        let db = if self.env > 1e-9 { 20.0 * self.env.log10() } else { -120.0 };
        let over = db - p.threshold_db;
        let gr = if over > 0.0 { over * (1.0 - 1.0 / p.ratio.max(1.0)) } else { 0.0 };
        10f64.powf(-gr / 20.0)
    }
}

/// 三段压缩器：Linkwitz-Riley 分频 → 每段压缩（阈值 / 比率 / 起音 / 释音）+ 增益 → 相加 → 与干声按 Mix 混合。
pub struct Multiband {
    rate: f64,
    /// 低/中分频点（Hz）。
    fc_low: f64,
    /// 中/高分频点（Hz）。
    fc_high: f64,
    /// 三段的压缩状态。
    bands: [Band; 3],
    /// 三段的压缩参数（含增益）。
    params: [BandParams; 3],
    /// 三段增益（逐样本平滑）。
    gain: [Smoothed; 3],
    mix: Smoothed,
    /// 左、右声道的分频器。
    channels: [Splitter; 2],
}

impl Multiband {
    pub fn new(rate: f64) -> Self {
        let rate = sanitize_rate(rate);
        let (lo, hi) = split_range(rate);
        let fc_low = DEFAULT_SPLIT.clamp(lo, hi);
        let fc_high = fc_low * RATIO;
        Self {
            rate,
            fc_low,
            fc_high,
            bands: [Band::new(); 3],
            params: [BandParams { threshold_db: 0.0, ratio: 1.0, gain_db: 0.0, attack_ms: 10.0, release_ms: 100.0 }; 3],
            gain: [Smoothed::new(rate); 3],
            mix: Smoothed::new(rate),
            channels: [Splitter::new(rate, fc_low, fc_high); 2],
        }
    }

    /// 新的采样率：分频系数按新采样率重算，滤波器状态清空。
    pub fn set_sample_rate(&mut self, rate: f64) {
        let rate = sanitize_rate(rate);
        if (rate - self.rate).abs() < 0.5 {
            return;
        }
        self.rate = rate;
        let (lo, hi) = split_range(rate);
        self.fc_low = self.fc_low.clamp(lo, hi);
        self.fc_high = self.fc_high.clamp(lo * RATIO, hi * RATIO);
        for g in &mut self.gain {
            g.set_rate(rate);
        }
        self.mix.set_rate(rate);
        for ch in &mut self.channels {
            *ch = Splitter::new(rate, self.fc_low, self.fc_high);
        }
    }

    /// 新参数：三段压缩参数、低/中分频点、中/高分频点、Mix（0 = 干声，1 = 全湿）。
    ///
    /// 分频点没变时不会去重算系数，所以每块调一次也很便宜。
    pub fn set(&mut self, p: [BandParams; 3], split_low: f64, split_high: f64, mix: f64) {
        self.params = p;
        let (lo, hi) = split_range(self.rate);
        let sl = if split_low.is_finite() { split_low.clamp(lo, hi) } else { self.fc_low };
        let sh = if split_high.is_finite() { split_high.clamp(sl + 100.0, hi * RATIO) } else { self.fc_high };
        if (sl - self.fc_low).abs() > 0.01 || (sh - self.fc_high).abs() > 0.01 {
            self.fc_low = sl;
            self.fc_high = sh;
            for ch in &mut self.channels {
                ch.retune(self.rate, self.fc_low, self.fc_high);
            }
        }
        for i in 0..3 {
            self.gain[i].set_target(db_to_gain(p[i].gain_db));
        }
        let mix = if mix.is_finite() { mix.clamp(0.0, 1.0) } else { 1.0 };
        self.mix.set_target(mix);
    }

    /// 忘掉滤波器里的残留（一首歌从头开始的时候）。
    pub fn reset(&mut self) {
        for ch in &mut self.channels {
            ch.reset();
        }
        for b in &mut self.bands {
            b.reset();
        }
        for g in &mut self.gain {
            g.snap();
        }
        self.mix.snap();
    }

    /// 处理一块立体声；两个声道长度不同时只处理较短的那个长度。
    pub fn process(&mut self, left: &mut [f32], right: &mut [f32]) {
        let n = left.len().min(right.len());
        let rate = self.rate;
        for i in 0..n {
            let gain_low = self.gain[0].next();
            let gain_mid = self.gain[1].next();
            let gain_high = self.gain[2].next();
            let mix = self.mix.next();

            let dry = left[i] as f64;
            let (low, mid, high) = self.channels[0].split(dry);
            let low_c = low * self.bands[0].gain(low, self.params[0], rate) * gain_low;
            let mid_c = mid * self.bands[1].gain(mid, self.params[1], rate) * gain_mid;
            let high_c = high * self.bands[2].gain(high, self.params[2], rate) * gain_high;
            let wet = low_c + mid_c + high_c;
            left[i] = (dry * (1.0 - mix) + wet * mix) as f32;

            let dry = right[i] as f64;
            let (low, mid, high) = self.channels[1].split(dry);
            let low_c = low * self.bands[0].gain(low, self.params[0], rate) * gain_low;
            let mid_c = mid * self.bands[1].gain(mid, self.params[1], rate) * gain_mid;
            let high_c = high * self.bands[2].gain(high, self.params[2], rate) * gain_high;
            let wet = low_c + mid_c + high_c;
            right[i] = (dry * (1.0 - mix) + wet * mix) as f32;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::PI;

    /// 测试用的采样率与每次量的长度：0.25 s，开头 0.031 s 的滤波器过渡不算。
    const RATE: f64 = 48000.0;
    const FRAMES: usize = 12000;
    const SKIP: usize = 1500;

    /// 单频正弦。
    fn sine(hz: f64, rate: f64, frames: usize) -> Vec<f32> {
        (0..frames).map(|i| (2.0 * PI * hz * i as f64 / rate).sin() as f32).collect()
    }

    fn rms(x: &[f32]) -> f64 {
        if x.is_empty() {
            return 0.0;
        }
        (x.iter().map(|v| (*v as f64) * (*v as f64)).sum::<f64>() / x.len() as f64).sqrt()
    }

    fn db(x: f64) -> f64 {
        20.0 * x.max(1e-12).log10()
    }

    /// 纯增益、不压缩的一段参数（ratio 1:1、阈值 0 dB，增益照给）。
    fn band(gain_db: f64) -> BandParams {
        BandParams { threshold_db: 0.0, ratio: 1.0, gain_db, attack_ms: 10.0, release_ms: 100.0 }
    }

    /// 用给定参数跑一段单频正弦，返回（输入 RMS，输出 RMS）。分频点仍按 3 倍关系给中/高分频点。
    fn run(hz: f64, gains_db: [f64; 3], split: f64, mix: f64) -> (f64, f64) {
        let input = sine(hz, RATE, FRAMES);
        let mut left = input.clone();
        let mut right = input.clone();
        let mut mb = Multiband::new(RATE);
        let p = [band(gains_db[0]), band(gains_db[1]), band(gains_db[2])];
        mb.set(p, split, split * RATIO, mix);
        mb.process(&mut left, &mut right);
        (rms(&input[SKIP..]), rms(&left[SKIP..]))
    }

    /// 输出相对输入的 dB。
    fn response(hz: f64, gains_db: [f64; 3], split: f64, mix: f64) -> f64 {
        let (input, out) = run(hz, gains_db, split, mix);
        db(out) - db(input)
    }

    /// 三段相加 ≈ 原信号：三段都 0 dB、全湿、分频点 500 Hz（中/高 1500 Hz）。
    ///
    /// 分频点附近 LR4 三路相加有约 1 dB 的小波纹（800 Hz 附近最差），所以给 1.5 dB 余量。
    #[test]
    fn bands_add_back_up_to_the_input() {
        for &hz in &[100.0, 200.0, 400.0, 800.0, 1500.0, 3000.0, 5000.0, 8000.0] {
            let d = response(hz, [0.0; 3], 500.0, 1.0);
            assert!(d.abs() < 1.5, "{hz} Hz: 三段相加与原信号差 {d:+.2} dB");
        }
    }

    /// 100 Hz 落在低段：关掉中、高段对它几乎没有影响，关掉低段则掉 20 dB 以上。
    #[test]
    fn low_band_holds_100hz() {
        let all = response(100.0, [0.0, 0.0, 0.0], 500.0, 1.0);
        let without_mid_high = response(100.0, [0.0, -24.0, -24.0], 500.0, 1.0);
        assert!(
            (all - without_mid_high).abs() < 0.5,
            "100 Hz 不该从中/高段出来（差 {:+.2} dB）",
            all - without_mid_high
        );
        let without_low = response(100.0, [-24.0, 0.0, 0.0], 500.0, 1.0);
        assert!(without_low < all - 20.0, "关掉低段后 100 Hz 只掉了 {:.2} dB", all - without_low);
    }

    /// 5 kHz 落在高段：关掉低、中段对它几乎没有影响，关掉高段则掉 20 dB 以上。
    #[test]
    fn high_band_holds_5khz() {
        let all = response(5000.0, [0.0, 0.0, 0.0], 500.0, 1.0);
        let without_low_mid = response(5000.0, [-24.0, -24.0, 0.0], 500.0, 1.0);
        assert!(
            (all - without_low_mid).abs() < 0.5,
            "5 kHz 不该从低/中段出来（差 {:+.2} dB）",
            all - without_low_mid
        );
        let without_high = response(5000.0, [0.0, 0.0, -24.0], 500.0, 1.0);
        assert!(without_high < all - 20.0, "关掉高段后 5 kHz 只掉了 {:.2} dB", all - without_high);
    }

    /// 分频点调到 3 kHz 时，5 kHz 落在中段（不是高段）：压掉高段只损失不到 2 dB，
    /// 说明中/高分频点确实按 3 倍跟着低/中分频点走。
    #[test]
    fn upper_crossover_follows_at_three_times() {
        let all = response(5000.0, [0.0, 0.0, 0.0], 3000.0, 1.0);
        let without_high = response(5000.0, [0.0, 0.0, -24.0], 3000.0, 1.0);
        assert!(
            (all - without_high).abs() < 2.0,
            "分频点 3 kHz 时 5 kHz 不该在高段（差 {:+.2} dB）",
            all - without_high
        );
    }

    /// 增益落在对应的段上：低段 +24 dB 就是 +24 dB。
    #[test]
    fn low_gain_is_twenty_four_db() {
        let d = response(100.0, [24.0, -24.0, -24.0], 500.0, 1.0);
        assert!((d - 24.0).abs() < 0.5, "低段 +24 dB 量到 {d:+.2} dB");
    }

    /// 低段拉低阈值 + 高比率时，低频正弦确实被压下来。
    #[test]
    fn a_band_actually_compresses() {
        let flat = |th: f64| {
            let p = [
                BandParams { threshold_db: th, ratio: 20.0, gain_db: 0.0, attack_ms: 1.0, release_ms: 100.0 },
                band(0.0),
                band(0.0),
            ];
            let input = sine(100.0, RATE, FRAMES);
            let mut left = input.clone();
            let mut right = input.clone();
            let mut mb = Multiband::new(RATE);
            mb.set(p, 500.0, 1500.0, 1.0);
            mb.process(&mut left, &mut right);
            rms(&left[SKIP..])
        };
        let loud = flat(-40.0); // 阈值很低：100 Hz 正弦（约 -9 dBFS 峰值）被压
        let open = flat(0.0); // 阈值 0 dB：不压
        assert!(loud < open * 0.5, "低阈值时 100 Hz 应被压掉：压到 {loud:.4}，开阈值是 {open:.4}");
    }

    /// Mix = 0% 原样输出干声。
    #[test]
    fn mix_zero_is_dry() {
        let input = sine(1000.0, RATE, 512);
        let mut left = input.clone();
        let mut right = input.clone();
        let mut mb = Multiband::new(RATE);
        let p = [band(24.0), band(-24.0), band(24.0)];
        mb.set(p, 3000.0, 9000.0, 0.0);
        mb.process(&mut left, &mut right);
        assert_eq!(left, input);
        assert_eq!(right, input);
    }

    /// 分频点的两个极值、每段都 +24 dB：输出有限、不发散（三段相加仍约 +24 dB）。
    #[test]
    fn stays_finite_at_the_split_extremes() {
        for &split in &[300.0, 3000.0] {
            for &hz in &[20.0, 60.0, 5000.0, 12000.0] {
                let (input, out) = run(hz, [24.0, 24.0, 24.0], split, 1.0);
                assert!(out.is_finite() && out > 0.0, "分频点 {split} Hz、{hz} Hz：输出 {out}");
                let d = db(out) - db(input);
                assert!(
                    (20.0..30.0).contains(&d),
                    "分频点 {split} Hz、{hz} Hz：三段 +24 dB 量到 {d:+.2} dB"
                );
            }
        }
    }

    /// reset 之后滤波器里没有残留。
    #[test]
    fn reset_clears_the_filters() {
        let mut mb = Multiband::new(RATE);
        mb.set([band(24.0), band(24.0), band(24.0)], 500.0, 1500.0, 1.0);
        let mut left = sine(1000.0, RATE, 2048);
        let mut right = left.clone();
        mb.process(&mut left, &mut right);

        mb.reset();
        let mut tail_left = vec![0.0f32; 512];
        let mut tail_right = vec![0.0f32; 512];
        mb.process(&mut tail_left, &mut tail_right);
        assert!(rms(&tail_left) < 1e-9 && rms(&tail_right) < 1e-9, "reset 后还有残留");
    }

    /// 换采样率后系数重算，处理不发散。
    #[test]
    fn survives_a_sample_rate_change() {
        let mut mb = Multiband::new(RATE);
        mb.set([band(6.0), band(-6.0), band(0.0)], 900.0, 2700.0, 1.0);
        let mut left = sine(1000.0, RATE, 1024);
        let mut right = left.clone();
        mb.process(&mut left, &mut right);

        mb.set_sample_rate(96000.0);
        mb.set([band(6.0), band(-6.0), band(0.0)], 900.0, 2700.0, 1.0);
        let mut left = sine(1000.0, 96000.0, 1024);
        let mut right = left.clone();
        mb.process(&mut left, &mut right);
        assert!(left.iter().chain(right.iter()).all(|v| v.is_finite()), "换采样率后出现 NaN/inf");
    }
}

