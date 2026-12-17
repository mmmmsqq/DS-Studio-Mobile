//! Gridline mini "Bands" 的三段 EQ DSP。
//!
//! 逐行对照 `gridline/Gridline-0.7.9/src/packs/mini/mini_tone_dsp.cpp` 里的 `class Bands`
//!（`namespace bands` 的参数在 `mini.h`，默认值与范围在 `mini_info.cpp`）：
//!
//! - 低/中分频 `f1 = LowSplit`，中/高分频 `f2 = max(f1 * 1.5, HighSplit)`（C++ 同一行）；
//! - 每个分频点都是 4 阶 Linkwitz-Riley：两个 Q = 1/√2 的 2 阶 Butterworth 低通/高通串联；
//! - 低段 = `LP4(f1)`，再过一个由 `LP4(f2) + HP4(f2)` 组成的全通，补偿它相对中/高段的相位；
//! - 中段 = `HP4(f1) → LP4(f2)`；高段 = `HP4(f1) → HP4(f2)`；
//! - 三段各乘自己平滑后的线性增益，直接相加；
//! - 分频点变化时重算系数、保留滤波器状态（C++ 每块重算，结果相同）；增益用 10 ms 的一阶平滑，
//!   逐样本推进。
//!
//! 因为 `LP4 + HP4` 是幅度恒为 1 的全通，三段都 0 dB 时
//! `低 × AP(f2) + 中 + 高 = AP(f1) × AP(f2)`，幅度完全平直，这是 0 dB 直通测试的依据。
//!
//! 全程 f64 运算，没有 `unsafe`，也没有堆分配。

use std::f64::consts::PI;

/// Butterworth 的 Q（C++ 里每次 `set` 传的 0.70710678）。
const Q_BUTTERWORTH: f64 = 0.707_106_78;

/// 低/中分频点的范围（Hz），对应 `mini_info.cpp` 里 `LowSplit` 的 `lg(..., 40, 1000, 250)`。
const MIN_LOW_SPLIT: f64 = 40.0;
const MAX_LOW_SPLIT: f64 = 1000.0;
const DEFAULT_LOW_SPLIT: f64 = 250.0;

/// 中/高分频点的范围（Hz），对应 `HighSplit` 的 `lg(..., 1000, 12000, 2500)`。
const MIN_HIGH_SPLIT: f64 = 1000.0;
const MAX_HIGH_SPLIT: f64 = 12_000.0;
const DEFAULT_HIGH_SPLIT: f64 = 2500.0;

/// 中/高分频点至少是低/中分频点的 1.5 倍（C++ 的 `std::max(f1 * 1.5, ...)`）。
const MIN_HIGH_RATIO: f64 = 1.5;

/// 增益平滑的时间常数（ms），对应 C++ `Smooth` 的默认参数。
const SMOOTH_MS: f64 = 10.0;

/// 采样率兜底值：宿主给了 0、负数或者 NaN 时按它算（C++ 用 48000）。
const FALLBACK_RATE: f64 = 48_000.0;

/// 比这更小的滤波器状态当作 0，避免 denormal（C++ 的 1e-20）。
const DENORMAL: f64 = 1e-20;

/// 采样率兜底。
fn sanitize_rate(rate: f64) -> f64 {
    if rate.is_finite() && rate > 0.0 { rate } else { FALLBACK_RATE }
}

/// dB 转线性增益（C++ `dbg()`：`pow(10, db / 20)`）。不是数字时按 0 dB 算，别把 NaN 带进音频。
fn db_to_gain(db: f64) -> f64 {
    if db.is_finite() { 10f64.powf(db / 20.0) } else { 1.0 }
}

/// 一阶平滑的系数：`SMOOTH_MS` 的时间常数（C++ `coefFor(sr, ms)`）。
fn smoothing(rate: f64) -> f64 {
    (-1.0 / (SMOOTH_MS * 0.001 * rate).max(1.0)).exp()
}

/// C++ `struct Smooth` 的逐行移植：逐样本朝目标值滑，第一次收到目标值时直接落上去。
#[derive(Clone, Copy, Debug)]
struct Smooth {
    v: f64,
    a: f64,
    init: bool,
}

impl Smooth {
    fn new(rate: f64) -> Self {
        Self { v: 0.0, a: smoothing(rate), init: false }
    }

    fn set_rate(&mut self, rate: f64) {
        self.a = smoothing(rate);
    }

    /// C++ `clear()` 里的 `init = false`：下一次 `next` 重新吸附到目标值。
    fn reset(&mut self) {
        self.init = false;
    }

    /// `next(target)`：第一次直接 `snap`，之后 `v = target + (v - target) * a`。
    fn next(&mut self, target: f64) -> f64 {
        if !self.init {
            self.v = target;
            self.init = true;
        }
        self.v = target + (self.v - target) * self.a;
        self.v
    }
}

/// RBJ 二阶节，Direct Form I，和 C++ `dsp::Biquad` 的系数与状态一一对应。
///
/// 这里只用低通 / 高通（`gainDb` 在 Bands 里恒为 0），所以只保留这两种分支。
#[derive(Clone, Copy, Debug)]
struct Biquad {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
    x1: f64,
    x2: f64,
    y1: f64,
    y2: f64,
}

impl Biquad {
    /// 按 C++ `Biquad::set(type, sr, hz, q, 0)` 算系数；`low` 为真做低通，否则做高通。
    fn design(rate: f64, hz: f64, low: bool) -> Self {
        // C++ 先把频率夹到 [10, sr * 0.49]，再走 RBJ cookbook。
        let max_hz = (rate * 0.49).max(10.0);
        let hz = hz.clamp(10.0, max_hz);
        let w = 2.0 * PI * hz / rate;
        let (sin_w, cos_w) = w.sin_cos();
        let alpha = sin_w / (2.0 * Q_BUTTERWORTH);
        let a0 = 1.0 + alpha;
        let (b0, b1, b2) = if low {
            let k = 1.0 - cos_w;
            (0.5 * k, k, 0.5 * k)
        } else {
            let k = 1.0 + cos_w;
            (0.5 * k, -k, 0.5 * k)
        };
        Self {
            b0: b0 / a0,
            b1: b1 / a0,
            b2: b2 / a0,
            a1: -2.0 * cos_w / a0,
            a2: (1.0 - alpha) / a0,
            x1: 0.0,
            x2: 0.0,
            y1: 0.0,
            y2: 0.0,
        }
    }

    /// 只换系数、留着状态（C++ 每块重新 `set`，滤波器里的声音不清）。
    fn retune(&mut self, rate: f64, hz: f64, low: bool) {
        let fresh = Self::design(rate, hz, low);
        self.b0 = fresh.b0;
        self.b1 = fresh.b1;
        self.b2 = fresh.b2;
        self.a1 = fresh.a1;
        self.a2 = fresh.a2;
    }

    /// 丢掉状态。
    fn reset(&mut self) {
        self.x1 = 0.0;
        self.x2 = 0.0;
        self.y1 = 0.0;
        self.y2 = 0.0;
    }

    /// C++ `Biquad::process`：Direct Form I，输出后把接近 0 的状态压成 0。
    fn process(&mut self, x: f64) -> f64 {
        let y = self.b0 * x + self.b1 * self.x1 + self.b2 * self.x2 - self.a1 * self.y1 - self.a2 * self.y2;
        self.x2 = self.x1;
        self.x1 = x;
        self.y2 = self.y1;
        self.y1 = y;
        if self.y1.abs() < DENORMAL {
            self.y1 = 0.0;
        }
        y
    }
}

/// 同一个分频点上的一对 2 阶节，串联起来就是 4 阶 Linkwitz-Riley。
fn lr4(rate: f64, hz: f64, low: bool) -> [Biquad; 2] {
    [Biquad::design(rate, hz, low), Biquad::design(rate, hz, low)]
}

/// 一个声道的三段分频器，对应 C++ `Bands` 里的六组滤波器：
/// `lo1/hi1` 在 f1，`lo2/hi2` 在 f2，`apL/apH` 是低段在 f2 的全通补偿。
#[derive(Clone, Copy, Debug)]
struct ChannelBands {
    lo1: [Biquad; 2],
    hi1: [Biquad; 2],
    lo2: [Biquad; 2],
    hi2: [Biquad; 2],
    ap_l: [Biquad; 2],
    ap_h: [Biquad; 2],
}

impl ChannelBands {
    fn new(rate: f64, f1: f64, f2: f64) -> Self {
        Self {
            lo1: lr4(rate, f1, true),
            hi1: lr4(rate, f1, false),
            lo2: lr4(rate, f2, true),
            hi2: lr4(rate, f2, false),
            ap_l: lr4(rate, f2, true),
            ap_h: lr4(rate, f2, false),
        }
    }

    /// 分频点变了：只换全部系数，保留状态。
    fn retune(&mut self, rate: f64, f1: f64, f2: f64) {
        for b in &mut self.lo1 {
            b.retune(rate, f1, true);
        }
        for b in &mut self.hi1 {
            b.retune(rate, f1, false);
        }
        for b in &mut self.lo2 {
            b.retune(rate, f2, true);
        }
        for b in &mut self.hi2 {
            b.retune(rate, f2, false);
        }
        for b in &mut self.ap_l {
            b.retune(rate, f2, true);
        }
        for b in &mut self.ap_h {
            b.retune(rate, f2, false);
        }
    }

    fn reset(&mut self) {
        for b in &mut self.lo1 {
            b.reset();
        }
        for b in &mut self.hi1 {
            b.reset();
        }
        for b in &mut self.lo2 {
            b.reset();
        }
        for b in &mut self.hi2 {
            b.reset();
        }
        for b in &mut self.ap_l {
            b.reset();
        }
        for b in &mut self.ap_h {
            b.reset();
        }
    }

    /// 分出低、中、高三段（还没乘增益），顺序与 C++ `run()` 里逐行一致。
    fn split(&mut self, x: f64) -> (f64, f64, f64) {
        // 低段：LP4(f1)，再补一个 LP4(f2) + HP4(f2) 的全通。
        let a = self.lo1[0].process(x);
        let mut low = self.lo1[1].process(a);

        // 低分频点以上的分支：HP4(f1)，中/高段都从它接着分。
        let b = self.hi1[0].process(x);
        let above = self.hi1[1].process(b);

        let c = self.ap_l[0].process(low);
        let d = self.ap_h[0].process(low);
        low = self.ap_l[1].process(c) + self.ap_h[1].process(d);

        // 中段：LP4(f2)；高段：HP4(f2)。
        let e = self.lo2[0].process(above);
        let mid = self.lo2[1].process(e);
        let f = self.hi2[0].process(above);
        let high = self.hi2[1].process(f);

        (low, mid, high)
    }
}

/// 三段 EQ：两级 Linkwitz-Riley 分频 → 三段各乘增益 → 相加。
#[derive(Clone, Copy, Debug)]
pub struct Bands {
    rate: f64,
    /// 低/中分频点（Hz）。
    low_split: f64,
    /// 实际使用的中/高分频点：`max(low_split * 1.5, HighSplit)`（Hz）。
    high_split: f64,
    /// 三段的目标线性增益，逐样本由 [`Smooth`] 滑过去。
    targets: [f64; 3],
    gains: [Smooth; 3],
    /// 左、右声道的分频器。
    channels: [ChannelBands; 2],
}

impl Bands {
    /// 新实例：默认分频点 250 Hz / 2500 Hz，三段都是 0 dB。
    pub fn new(rate: f64) -> Self {
        let rate = sanitize_rate(rate);
        let low_split = DEFAULT_LOW_SPLIT;
        let high_split = (low_split * MIN_HIGH_RATIO).max(DEFAULT_HIGH_SPLIT);
        Self {
            rate,
            low_split,
            high_split,
            targets: [1.0; 3],
            gains: [Smooth::new(rate); 3],
            channels: [ChannelBands::new(rate, low_split, high_split); 2],
        }
    }

    /// 当前实际生效的两个分频点（Hz）。界面画分频虚线时也用它，所以是公开的。
    pub fn split_points(&self) -> (f64, f64) {
        (self.low_split, self.high_split)
    }

    /// 换采样率：分频系数按新采样率重算，滤波器状态清空（C++ `clear()`）。
    pub fn set_sample_rate(&mut self, rate: f64) {
        let rate = sanitize_rate(rate);
        if (rate - self.rate).abs() < 0.5 {
            return;
        }
        self.rate = rate;
        self.low_split = self.low_split.clamp(MIN_LOW_SPLIT, MAX_LOW_SPLIT);
        self.high_split = (self.low_split * MIN_HIGH_RATIO)
            .max(self.high_split.clamp(MIN_HIGH_SPLIT, MAX_HIGH_SPLIT));
        for g in &mut self.gains {
            g.set_rate(rate);
            g.reset();
        }
        self.channels = [ChannelBands::new(rate, self.low_split, self.high_split); 2];
    }

    /// 新参数：三段增益（dB）、低/中分频点（Hz）、中/高分频点（Hz）。
    ///
    /// C++ 每块都会重算全部系数；这里分频点没变时跳过，结果完全一样，少几次三角函数。
    pub fn set(&mut self, low_db: f64, mid_db: f64, high_db: f64, low_split_hz: f64, high_split_hz: f64) {
        let low_split = if low_split_hz.is_finite() {
            low_split_hz.clamp(MIN_LOW_SPLIT, MAX_LOW_SPLIT)
        } else {
            self.low_split
        };
        let high_split = if high_split_hz.is_finite() {
            high_split_hz.clamp(MIN_HIGH_SPLIT, MAX_HIGH_SPLIT)
        } else {
            self.high_split
        };
        // C++: `const double f2 = std::max(f1 * 1.5, pv(s, bands::HighSplit));`
        let high_split = (low_split * MIN_HIGH_RATIO).max(high_split);

        if (low_split - self.low_split).abs() > 0.01 || (high_split - self.high_split).abs() > 0.01 {
            self.low_split = low_split;
            self.high_split = high_split;
            for ch in &mut self.channels {
                ch.retune(self.rate, low_split, high_split);
            }
        }

        // C++ 的 `t[3] = {dbg(Low), dbg(Mid), dbg(High)}`。
        self.targets = [db_to_gain(low_db), db_to_gain(mid_db), db_to_gain(high_db)];
    }

    /// 忘掉滤波器里的残留与平滑器的进度（一首歌从头开始的时候）。
    pub fn reset(&mut self) {
        for ch in &mut self.channels {
            ch.reset();
        }
        for g in &mut self.gains {
            g.reset();
        }
    }

    /// 处理一块立体声；两个声道长度不同时只处理较短的那个长度。
    pub fn process(&mut self, left: &mut [f32], right: &mut [f32]) {
        let n = left.len().min(right.len());
        for i in 0..n {
            // C++ 在每帧开头取三个平滑后的增益，左右声道共用。
            let gl = self.gains[0].next(self.targets[0]);
            let gm = self.gains[1].next(self.targets[1]);
            let gh = self.gains[2].next(self.targets[2]);

            let x = left[i] as f64;
            let (low, mid, high) = self.channels[0].split(x);
            left[i] = (low * gl + mid * gm + high * gh) as f32;

            let x = right[i] as f64;
            let (low, mid, high) = self.channels[1].split(x);
            right[i] = (low * gl + mid * gm + high * gh) as f32;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::TAU;

    /// 测试采样率；0.25 s，前面 0.0625 s 的滤波器过渡不算。
    const RATE: f64 = 48_000.0;
    const FRAMES: usize = 12_000;
    const SKIP: usize = 3_000;

    /// 单频正弦。
    fn sine(hz: f64, rate: f64, frames: usize) -> Vec<f32> {
        (0..frames).map(|i| (TAU * hz * i as f64 / rate).sin() as f32).collect()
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

    /// 用给定参数跑一段单频正弦，返回（输入 RMS，输出 RMS）。
    ///
    /// 测量窗口取整数个周期：正弦的 RMS 只在这时与相位无关，不会把全通的相移误算成幅度变化。
    fn run(hz: f64, gains_db: [f64; 3], f1: f64, f2: f64) -> (f64, f64) {
        let input = sine(hz, RATE, FRAMES);
        let mut left = input.clone();
        let mut right = input.clone();
        let mut bands = Bands::new(RATE);
        bands.set(gains_db[0], gains_db[1], gains_db[2], f1, f2);
        bands.process(&mut left, &mut right);

        let available = FRAMES - SKIP;
        let period = RATE / hz;
        let cycles = (available as f64 / period).floor().max(1.0);
        let len = ((cycles * period).round() as usize).min(available);
        let window = SKIP..(SKIP + len);
        (rms(&input[window.clone()]), rms(&left[window]))
    }

    /// 输出相对输入的 dB。
    fn response(hz: f64, gains_db: [f64; 3], f1: f64, f2: f64) -> f64 {
        let (input, out) = run(hz, gains_db, f1, f2);
        db(out) - db(input)
    }

    /// 三段都 0 dB 时直通：LR4 的低段全通补偿让三段相加成为两个全通串联，幅度平直。
    #[test]
    fn zero_db_is_flat() {
        for &hz in &[30.0, 60.0, 100.0, 250.0, 500.0, 1000.0, 2500.0, 5000.0, 10_000.0, 16_000.0] {
            let d = response(hz, [0.0; 3], 250.0, 2500.0);
            assert!(d.abs() < 0.05, "{hz} Hz 处 0 dB 直通的偏差是 {d:+.3} dB");
        }
    }

    /// 提升某一段，该频段的能量就上升；同样地，衰减某一段，该频段就下降。
    #[test]
    fn boosting_a_band_raises_that_band() {
        // (测试频率, 段下标)：100 Hz 在低段，1 kHz 在中段，8 kHz 在高段。
        for &(hz, band) in &[(100.0, 0usize), (1000.0, 1), (8000.0, 2)] {
            let flat = response(hz, [0.0; 3], 250.0, 2500.0);
            let mut gains = [0.0; 3];
            gains[band] = 12.0;
            let boosted = response(hz, gains, 250.0, 2500.0);
            assert!(
                boosted - flat > 10.0,
                "{hz} Hz：第 {band} 段 +12 dB 只让电平变了 {:+.2} dB",
                boosted - flat
            );

            gains[band] = -12.0;
            let cut = response(hz, gains, 250.0, 2500.0);
            assert!(
                cut - flat < -10.0,
                "{hz} Hz：第 {band} 段 -12 dB 只让电平变了 {:+.2} dB",
                cut - flat
            );
        }
    }

    /// 中/高分频点确实取 `max(f1 * 1.5, HighSplit)`，不会被设到 1.5 倍以下。
    #[test]
    fn upper_split_follows_one_and_a_half_times_the_lower() {
        let mut bands = Bands::new(RATE);
        // f1 = 800 Hz 时 1.5 倍是 1200 Hz：HighSplit 就算给 1000 Hz 也要抬到 1200 Hz。
        bands.set(0.0, 0.0, 0.0, 800.0, 1000.0);
        assert_eq!(bands.split_points(), (800.0, 1200.0), "HighSplit 低于 1.5 倍时要被抬到 1200 Hz");
        // HighSplit 高于 1.5 倍时原样使用。
        bands.set(0.0, 0.0, 0.0, 500.0, 1200.0);
        assert_eq!(bands.split_points(), (500.0, 1200.0), "HighSplit 高于 1.5 倍时用 HighSplit");
        // 正好等于 1.5 倍也原样使用。
        bands.set(0.0, 0.0, 0.0, 500.0, 1000.0);
        assert_eq!(bands.split_points(), (500.0, 1000.0));
    }

    /// reset 之后滤波器里没有残留。
    #[test]
    fn reset_clears_the_filters() {
        let mut bands = Bands::new(RATE);
        bands.set(12.0, -6.0, 6.0, 250.0, 2500.0);
        let mut left = sine(1000.0, RATE, 2048);
        let mut right = left.clone();
        bands.process(&mut left, &mut right);

        bands.reset();
        let mut tail_left = vec![0.0f32; 512];
        let mut tail_right = vec![0.0f32; 512];
        bands.process(&mut tail_left, &mut tail_right);
        assert!(rms(&tail_left) < 1e-9 && rms(&tail_right) < 1e-9, "reset 后还有残留");
    }

    /// 分频点取上下限、三段都 +18 dB 时输出有限、不发散。
    #[test]
    fn stays_finite_at_the_extremes() {
        for &(f1, f2) in &[(40.0, 1000.0), (1000.0, 12_000.0)] {
            for &hz in &[30.0, 100.0, 1000.0, 8000.0, 16_000.0] {
                let (input, out) = run(hz, [18.0; 3], f1, f2);
                assert!(out.is_finite() && out > 0.0, "分频点 {f1}/{f2} Hz、{hz} Hz：输出 {out}");
                let d = db(out) - db(input);
                assert!(
                    (10.0..30.0).contains(&d),
                    "分频点 {f1}/{f2} Hz、{hz} Hz：三段 +18 dB 量到 {d:+.2} dB"
                );
            }
        }
    }
}
