//! Gridline mini "Sieve" 的多模式滤波器 DSP。
//!
//! 逐行对照 `gridline/Gridline-0.7.9/src/packs/mini/mini_tone_dsp.cpp` 里的 `class Sieve`
//!（参数下标在 `mini.h` 的 `namespace sieve`，范围与默认值在 `mini_info.cpp`）：
//!
//! - 七个模式（Low pass / High pass / Band pass / Notch / Peak / Low shelf / High shelf），映射到
//!   C++ `Sieve::typeOf` 那张 `BQ::Type map[7]`；
//! - 前四个模式才有斜率：`stages = clamp(Slope, 0, 3) + 1`（1..4 级串联，每级 12 dB/oct）；
//!   Peak 与两个 shelf 无论 Slope 选什么都只有一级（C++ 同一行三元表达式）；
//! - 每一级都是一个 RBJ 二阶节；第一级用参数里的 Q，后面每一级固定 Q = 1/√2
//!   （C++ `k == 0 ? q : 0.70710678`）；
//! - 系数**每块算一次**（C++ 在 `run()` 里逐块 `set`），块内不变，滤波器状态一直保留；
//! - 左右声道各一套四级滤波器，逐样本依次串过去。
//!
//! 二阶节的系数公式、频率与 Q 的夹取、以及 denormal 的处理都照抄
//! `gridline/Gridline-0.7.9/src/engine/Dsp.h` 的 `struct Biquad`（Direct Form I）。
//!
//! 全程 f64 运算，没有 `unsafe`，也不分配内存。

use std::f64::consts::PI;

/// 采样率兜底：宿主给了 0、负数或者 NaN 时按它算（C++ 的 `sr_` 在构造时就定下来了）。
const FALLBACK_RATE: f64 = 48_000.0;

/// 二阶节里频率的下限（Hz），C++ `Biquad::set` 的 `std::clamp(hz, 10.0, sr * 0.49)`。
const MIN_HZ: f64 = 10.0;

/// 二阶节里频率的上限占采样率的比例，同上（`sr * 0.49`）。
const MAX_HZ_RATIO: f64 = 0.49;

/// Q 的下限，C++ `Biquad::set` 的 `std::max(q, 0.05)`。
const MIN_Q: f64 = 0.05;

/// 除第一级之外每一级的 Q（C++ 里写死的 `0.70710678`，即 1/√2 的 Butterworth Q）。
const BUTTERWORTH_Q: f64 = 0.707_106_78;

/// 比这更小的输出状态当作 0，压掉 denormal（C++ `Biquad::process` 的 1e-20）。
const DENORMAL: f64 = 1e-20;

/// 每个声道最多几级（C++ 的 `Biquad st_[2][4]`）。
pub const MAX_STAGES: usize = 4;

/// 采样率兜底。
fn sanitize_rate(rate: f64) -> f64 {
    if rate.is_finite() && rate > 0.0 { rate } else { FALLBACK_RATE }
}

/// 七种滤波器，顺序就是 C++ `Sieve::typeOf` 的映射表（也是 Choice 的档位顺序）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// 低通，档位 0。
    LowPass,
    /// 高通，档位 1。
    HighPass,
    /// 带通（峰值增益 0 dB），档位 2。
    BandPass,
    /// 陷波，档位 3。
    Notch,
    /// 峰值（钟形），档位 4。
    Peak,
    /// 低架，档位 5。
    LowShelf,
    /// 高架，档位 6。
    HighShelf,
}

impl Kind {
    /// C++ `Sieve::typeOf(int t)`：下标夹到 0..6 再查表。
    pub fn from_index(index: i32) -> Self {
        const MAP: [Kind; 7] = [
            Kind::LowPass,
            Kind::HighPass,
            Kind::BandPass,
            Kind::Notch,
            Kind::Peak,
            Kind::LowShelf,
            Kind::HighShelf,
        ];
        MAP[index.clamp(0, 6) as usize]
    }

    /// 这个模式在 C++ 里走不走斜率选择（`type <= 3`）。
    pub fn has_slope(self) -> bool {
        matches!(self, Kind::LowPass | Kind::HighPass | Kind::BandPass | Kind::Notch)
    }
}

/// RBJ 二阶节，Direct Form I，系数与状态和 C++ `dsp::Biquad` 一一对应。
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
    /// C++ `Biquad` 的默认状态：直通（b0 = 1），状态全 0。
    const ZERO: Self = Self { b0: 1.0, b1: 0.0, b2: 0.0, a1: 0.0, a2: 0.0, x1: 0.0, x2: 0.0, y1: 0.0, y2: 0.0 };

    /// 按 C++ `Biquad::set(type, sr, hz, q, gainDb)` 算一组系数，状态清零。
    fn design(kind: Kind, rate: f64, hz: f64, q: f64, gain_db: f64) -> Self {
        // C++: `hz = std::clamp(hz, 10.0, sr * 0.49)`。Rust 的 clamp 在 lo > hi 时会 panic，
        // 所以上限也抬到 10 Hz —— 只有采样率低到 20 Hz 以下时两者才不一样。
        let max_hz = (rate * MAX_HZ_RATIO).max(MIN_HZ);
        let hz = hz.clamp(MIN_HZ, max_hz);
        // C++: `double A = std::pow(10.0, gainDb / 40.0);`
        let a = 10f64.powf(gain_db / 40.0);
        // C++: `w = kTwoPi * hz / sr`，`cw = cos(w)`，`sw = sin(w)`。
        let w = 2.0 * PI * hz / rate;
        let (sw, cw) = w.sin_cos();
        // C++: `alpha = sw / (2.0 * std::max(q, 0.05));`
        let alpha = sw / (2.0 * q.max(MIN_Q));

        // 未归一化的分子、分母系数，逐分支照抄 Dsp.h。
        let (nb0, nb1, nb2, na0, na1, na2) = match kind {
            Kind::Peak => (
                1.0 + alpha * a,
                -2.0 * cw,
                1.0 - alpha * a,
                1.0 + alpha / a,
                -2.0 * cw,
                1.0 - alpha / a,
            ),
            Kind::LowShelf => {
                let s = 2.0 * a.sqrt() * alpha;
                (
                    a * ((a + 1.0) - (a - 1.0) * cw + s),
                    2.0 * a * ((a - 1.0) - (a + 1.0) * cw),
                    a * ((a + 1.0) - (a - 1.0) * cw - s),
                    (a + 1.0) + (a - 1.0) * cw + s,
                    -2.0 * ((a - 1.0) + (a + 1.0) * cw),
                    (a + 1.0) + (a - 1.0) * cw - s,
                )
            }
            Kind::HighShelf => {
                let s = 2.0 * a.sqrt() * alpha;
                (
                    a * ((a + 1.0) + (a - 1.0) * cw + s),
                    -2.0 * a * ((a - 1.0) + (a + 1.0) * cw),
                    a * ((a + 1.0) + (a - 1.0) * cw - s),
                    (a + 1.0) - (a - 1.0) * cw + s,
                    2.0 * ((a - 1.0) - (a + 1.0) * cw),
                    (a + 1.0) - (a - 1.0) * cw - s,
                )
            }
            Kind::LowPass => {
                let k = 1.0 - cw;
                (0.5 * k, k, 0.5 * k, 1.0 + alpha, -2.0 * cw, 1.0 - alpha)
            }
            Kind::BandPass => (alpha, 0.0, -alpha, 1.0 + alpha, -2.0 * cw, 1.0 - alpha),
            Kind::Notch => (1.0, -2.0 * cw, 1.0, 1.0 + alpha, -2.0 * cw, 1.0 - alpha),
            Kind::HighPass => {
                let k = 1.0 + cw;
                (0.5 * k, -k, 0.5 * k, 1.0 + alpha, -2.0 * cw, 1.0 - alpha)
            }
        };

        Self {
            b0: nb0 / na0,
            b1: nb1 / na0,
            b2: nb2 / na0,
            a1: na1 / na0,
            a2: na2 / na0,
            x1: 0.0,
            x2: 0.0,
            y1: 0.0,
            y2: 0.0,
        }
    }

    /// 只换系数、留着状态（C++ 每块重新 `set`，滤波器里的声音不清）。
    fn retune(&mut self, kind: Kind, rate: f64, hz: f64, q: f64, gain_db: f64) {
        let fresh = Self::design(kind, rate, hz, q, gain_db);
        self.b0 = fresh.b0;
        self.b1 = fresh.b1;
        self.b2 = fresh.b2;
        self.a1 = fresh.a1;
        self.a2 = fresh.a2;
    }

    /// 丢掉状态（C++ `Biquad::clear`）。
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

/// 一个模式 + 一条斜率的多模式滤波器，对应 C++ `class Sieve`。
#[derive(Clone, Copy, Debug)]
pub struct Sieve {
    rate: f64,
    /// 当前模式。
    kind: Kind,
    /// 当前串联的级数，1..=4。
    stages: usize,
    /// 当前截止/中心频率（Hz），换采样率时重算系数用。
    cutoff: f64,
    /// 第一级的 Q。
    q: f64,
    /// 峰值 / shelf 的增益（dB）。
    gain_db: f64,
    /// 左、右声道各四级。
    filters: [[Biquad; MAX_STAGES]; 2],
}

impl Sieve {
    /// 新实例：参数取 `mini_info.cpp` 里 `sieve` 的默认值（Low pass、1000 Hz、Q 0.707、0 dB、12 dB）。
    pub fn new(rate: f64) -> Self {
        let rate = sanitize_rate(rate);
        let mut sieve = Self {
            rate,
            kind: Kind::LowPass,
            stages: 1,
            cutoff: 1000.0,
            q: 0.707,
            gain_db: 0.0,
            filters: [[Biquad::ZERO; MAX_STAGES]; 2],
        };
        sieve.design();
        sieve
    }

    /// 当前模式。
    pub fn kind(&self) -> Kind {
        self.kind
    }

    /// 当前串联的级数（1..=4）。
    pub fn stages(&self) -> usize {
        self.stages
    }

    /// 当前截止/中心频率（Hz），已经是夹好的值。
    pub fn cutoff(&self) -> f64 {
        self.cutoff
    }

    /// 换采样率：状态清空（C++ 的 `clear()`），系数按新采样率重算。
    pub fn set_sample_rate(&mut self, rate: f64) {
        let rate = sanitize_rate(rate);
        if (rate - self.rate).abs() < 0.5 {
            return;
        }
        self.rate = rate;
        for channel in &mut self.filters {
            for filter in channel {
                filter.reset();
            }
        }
        self.design();
    }

    /// 新参数：模式下标（0..6）、截止频率（Hz）、Q、增益（dB）、斜率下标（0..3）。
    ///
    /// C++ 在每块 `run()` 的开头读参数并重算系数，所以这里也整块覆盖，不做平滑。
    pub fn set(&mut self, kind: i32, cutoff_hz: f64, q: f64, gain_db: f64, slope: i32) {
        self.kind = Kind::from_index(kind);
        // C++：`stages = type <= 3 ? clamp(Slope, 0, 3) + 1 : 1;`
        self.stages = if self.kind.has_slope() { slope.clamp(0, 3) as usize + 1 } else { 1 };
        // 参数来自整数，正常总是有限；万一不是，就沿用上一次的值，别把 NaN 带进系数。
        if cutoff_hz.is_finite() {
            self.cutoff = cutoff_hz;
        }
        if q.is_finite() {
            self.q = q;
        }
        if gain_db.is_finite() {
            self.gain_db = gain_db;
        }
        self.design();
    }

    /// 忘掉滤波器里的残留（一首歌从头开始的时候）。
    pub fn reset(&mut self) {
        for channel in &mut self.filters {
            for filter in channel {
                filter.reset();
            }
        }
    }

    /// 把当前参数写成各级的系数。
    ///
    /// C++ 只给前 `stages` 级写系数，多出来的级不动；这里一样，级数变少再变多时它们的旧状态还在。
    fn design(&mut self) {
        for channel in &mut self.filters {
            for k in 0..self.stages {
                let q = if k == 0 { self.q } else { BUTTERWORTH_Q };
                channel[k].retune(self.kind, self.rate, self.cutoff, q, self.gain_db);
            }
        }
    }

    /// 处理一块立体声；两个声道长度不同时只处理较短的那个长度。
    pub fn process(&mut self, left: &mut [f32], right: &mut [f32]) {
        let n = left.len().min(right.len());
        for i in 0..n {
            let mut l = left[i] as f64;
            let mut r = right[i] as f64;
            for k in 0..self.stages {
                l = self.filters[0][k].process(l);
                r = self.filters[1][k].process(r);
            }
            left[i] = l as f32;
            right[i] = r as f32;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::TAU;

    /// 测试采样率与长度：0.5 s，前 0.2 s 的滤波器过渡不算。
    const RATE: f64 = 48_000.0;
    const FRAMES: usize = 24_000;
    const SKIP: usize = 9_600;

    /// 单频正弦。
    fn sine(hz: f64, frames: usize) -> Vec<f32> {
        (0..frames).map(|i| (TAU * hz * i as f64 / RATE).sin() as f32).collect()
    }

    fn rms(x: &[f32]) -> f64 {
        if x.is_empty() {
            return 0.0;
        }
        (x.iter().map(|v| (*v as f64) * (*v as f64)).sum::<f64>() / x.len() as f64).sqrt()
    }

    fn db(x: f64) -> f64 {
        20.0 * x.max(1e-30).log10()
    }

    /// 用给定参数跑一段单频正弦，返回输出相对输入的 dB。
    ///
    /// 测量窗口取整数个周期：正弦的 RMS 只在这时与相位无关，不会把滤波器的相移误算成幅度变化。
    fn response(kind: i32, cutoff: f64, q: f64, gain_db: f64, slope: i32, hz: f64) -> f64 {
        let input = sine(hz, FRAMES);
        let mut left = input.clone();
        let mut right = input.clone();
        let mut sieve = Sieve::new(RATE);
        sieve.set(kind, cutoff, q, gain_db, slope);
        sieve.process(&mut left, &mut right);

        let available = FRAMES - SKIP;
        let period = RATE / hz;
        let cycles = (available as f64 / period).floor().max(1.0);
        let len = ((cycles * period).round() as usize).min(available);
        let window = SKIP..(SKIP + len);
        let measured = db(rms(&left[window.clone()]));
        let reference = db(rms(&input[window]));
        // 顺带确认左右声道完全一致（同一个滤波器、同一串样本）。
        assert_eq!(left, right, "左右声道应该走同一套滤波器");
        measured - reference
    }

    /// 低通：通带平直，每级 12 dB/oct，四个斜率一格比一格陡。
    #[test]
    fn low_pass_is_twelve_db_per_octave_per_stage() {
        // 单个 2 阶节：100 Hz 几乎不衰减，1 kHz 处 -3 dB，8 kHz 处约 -37.8 dB。
        let pass = response(0, 1000.0, 0.707, 0.0, 0, 100.0);
        assert!(pass.abs() < 0.1, "100 Hz 处应该平直，量到 {pass:+.2} dB");
        let corner = response(0, 1000.0, 0.707, 0.0, 0, 1000.0);
        assert!((corner + 3.0).abs() < 0.5, "1 kHz 处应该约 -3 dB，量到 {corner:+.2} dB");

        // 每一级多衰减 36 dB（8 kHz 在 1 kHz 之上三倍频程），四档依次更陡。
        let mut previous = 0.0;
        for slope in 0..4 {
            let cut = response(0, 1000.0, 0.707, 0.0, slope, 8000.0);
            assert!(cut < previous - 30.0, "斜率 {slope} 档只比上一档多衰减 {:.1} dB", previous - cut);
            previous = cut;
        }
        // 12 dB 档（一级）的绝对值：-37.8 dB 左右。
        let first = response(0, 1000.0, 0.707, 0.0, 0, 8000.0);
        assert!((first + 37.8).abs() < 1.5, "12 dB 档在 8 kHz 应该约 -37.8 dB，量到 {first:+.2} dB");
    }

    /// 高通是低通的镜像：高频直通，低频按级数衰减。
    #[test]
    fn high_pass_is_the_mirror_of_the_low_pass() {
        let pass = response(1, 1000.0, 0.707, 0.0, 0, 8000.0);
        assert!(pass.abs() < 0.1, "8 kHz 处应该平直，量到 {pass:+.2} dB");
        let corner = response(1, 1000.0, 0.707, 0.0, 0, 1000.0);
        assert!((corner + 3.0).abs() < 0.5, "1 kHz 处应该约 -3 dB，量到 {corner:+.2} dB");

        let mut previous = 0.0;
        for slope in 0..4 {
            // 这里只要 25 dB：四级 48 dB 档在 100 Hz 已经衰减到 -160 dB，f32 输出的噪声底
            // （约 -153 dB）会把最后一级的差值吃掉一点。
            let cut = response(1, 1000.0, 0.707, 0.0, slope, 100.0);
            assert!(cut < previous - 25.0, "斜率 {slope} 档只比上一档多衰减 {:.1} dB", previous - cut);
            previous = cut;
        }
        let first = response(1, 1000.0, 0.707, 0.0, 0, 100.0);
        assert!((first + 40.0).abs() < 1.5, "12 dB 档在 100 Hz 应该约 -40 dB，量到 {first:+.2} dB");
    }

    /// 带通在中心频率上不衰减，两边都掉；陷波正好相反。
    #[test]
    fn band_pass_and_notch_split_the_spectrum() {
        let centre = response(2, 1000.0, 1.0, 0.0, 0, 1000.0);
        assert!(centre.abs() < 0.1, "带通在中心应该 0 dB，量到 {centre:+.2} dB");
        for hz in [100.0, 10_000.0] {
            let edge = response(2, 1000.0, 1.0, 0.0, 0, hz);
            assert!(edge < -15.0, "带通在 {hz} Hz 还留着 {edge:+.2} dB");
        }

        let killed = response(3, 1000.0, 1.0, 0.0, 0, 1000.0);
        assert!(killed < -60.0, "陷波在中心频率应该挖到底，只量到 {killed:+.2} dB");
        for hz in [200.0, 5000.0] {
            let edge = response(3, 1000.0, 1.0, 0.0, 0, hz);
            assert!(edge.abs() < 0.5, "陷波在 {hz} Hz 应该几乎不动，量到 {edge:+.2} dB");
        }
    }

    /// Peak 只在中心频率提升 Gain；两个 shelf 各管一头，中间不动。
    #[test]
    fn peak_and_shelves_follow_their_gain() {
        let best = response(4, 3000.0, 0.707, 6.0, 0, 3000.0);
        assert!((best - 6.0).abs() < 0.1, "Peak 在中心应该 +6 dB，量到 {best:+.2} dB");
        for hz in [100.0, 15_000.0] {
            let far = response(4, 3000.0, 0.707, 6.0, 0, hz);
            assert!(far.abs() < 0.5, "Peak 在 {hz} Hz 应该回到 0 dB，量到 {far:+.2} dB");
        }

        // 低架：50 Hz 处就是整个 -12 dB，5 kHz 处回到 0 dB。
        let low = response(5, 500.0, 0.707, -12.0, 0, 50.0);
        assert!((low + 12.0).abs() < 0.3, "低架在 50 Hz 应该 -12 dB，量到 {low:+.2} dB");
        let flat = response(5, 500.0, 0.707, -12.0, 0, 5000.0);
        assert!(flat.abs() < 0.3, "低架在 5 kHz 应该 0 dB，量到 {flat:+.2} dB");

        // 高架：15 kHz 处 +12 dB，100 Hz 处 0 dB。
        let high = response(6, 5000.0, 0.707, 12.0, 0, 15_000.0);
        assert!((high - 12.0).abs() < 0.5, "高架在 15 kHz 应该 +12 dB，量到 {high:+.2} dB");
        let flat = response(6, 5000.0, 0.707, 12.0, 0, 100.0);
        assert!(flat.abs() < 0.3, "高架在 100 Hz 应该 0 dB，量到 {flat:+.2} dB");
    }

    /// 档位下标越界时夹回范围；Peak 与 shelf 不吃斜率，永远只有一级。
    #[test]
    fn indices_are_clamped_and_shelves_ignore_the_slope() {
        let mut sieve = Sieve::new(RATE);
        sieve.set(99, 1000.0, 0.707, 0.0, 0);
        assert_eq!(sieve.kind(), Kind::HighShelf, "Type 越界应该落到最后一档");
        sieve.set(-7, 1000.0, 0.707, 0.0, 0);
        assert_eq!(sieve.kind(), Kind::LowPass, "Type 越界应该落到第一档");

        sieve.set(0, 12_000.0, 0.707, 0.0, 0);
        assert_eq!(sieve.cutoff(), 12_000.0, "Cutoff 应该原样交给二阶节");

        sieve.set(0, 1000.0, 0.707, 0.0, 99);
        assert_eq!(sieve.stages(), 4, "Slope 越界应该落到最陡的 48 dB");
        sieve.set(0, 1000.0, 0.707, 0.0, -3);
        assert_eq!(sieve.stages(), 1, "Slope 越界应该落到最缓的 12 dB");

        for kind in 4..=6 {
            sieve.set(kind, 1000.0, 0.707, 0.0, 3);
            assert_eq!(sieve.stages(), 1, "Peak / shelf 不应该串联多级");
        }
    }

    /// reset 之后滤波器里没有残留。
    #[test]
    fn reset_clears_the_filters() {
        let mut sieve = Sieve::new(RATE);
        sieve.set(0, 1000.0, 5.0, 0.0, 1);
        let mut left = sine(500.0, 4096);
        let mut right = left.clone();
        sieve.process(&mut left, &mut right);

        sieve.reset();
        let mut tail_left = vec![0.0f32; 512];
        let mut tail_right = vec![0.0f32; 512];
        sieve.process(&mut tail_left, &mut tail_right);
        assert!(rms(&tail_left) == 0.0 && rms(&tail_right) == 0.0, "reset 后还有残留");
    }

    /// 参数的上下限、以及所有模式所有斜率下输出都有限、不发散。
    #[test]
    fn stays_finite_at_the_extremes() {
        for kind in 0..=6 {
            for slope in 0..=3 {
                for &(cutoff, q, gain) in &[(20.0, 0.1, -24.0), (20.0, 18.0, 24.0), (20_000.0, 18.0, 24.0), (20_000.0, 0.1, -24.0)] {
                    let level = response(kind, cutoff, q, gain, slope, 1000.0);
                    assert!(level.is_finite(), "模式 {kind} 斜率 {slope} 截止 {cutoff} 时输出不是有限值");
                    assert!(level < 60.0, "模式 {kind} 斜率 {slope} 截止 {cutoff} 时放大到 {level:+.1} dB");
                }
            }
        }
    }

    /// 换采样率：状态清空、系数按新采样率重算，1 kHz 上的 -3 dB 点不会跑。
    #[test]
    fn changing_the_sample_rate_retunes_and_clears() {
        const NEW_RATE: f64 = 96_000.0;
        let mut sieve = Sieve::new(RATE);
        sieve.set(0, 1000.0, 0.707, 0.0, 0);
        let mut left = sine(500.0, 4096);
        let mut right = left.clone();
        sieve.process(&mut left, &mut right);

        sieve.set_sample_rate(NEW_RATE);
        // 状态是干净的：喂静音就出静音。
        let mut silent = vec![0.0f32; 512];
        let mut silent_right = silent.clone();
        sieve.process(&mut silent, &mut silent_right);
        assert!(rms(&silent) == 0.0, "换采样率后应该清空滤波器状态");

        // 新采样率下还是同一个滤波器：96 kHz、1 kHz 处应该约 -3 dB。
        let frames = 24_000;
        let input: Vec<f32> = (0..frames).map(|i| (TAU * 1000.0 * i as f64 / NEW_RATE).sin() as f32).collect();
        let mut left = input.clone();
        let mut right = input.clone();
        sieve.process(&mut left, &mut right);
        // 9 600..21 600 是 125 个整周期。
        let level = db(rms(&left[9_600..21_600])) - db(rms(&input[9_600..21_600]));
        assert!((level + 3.0).abs() < 0.5, "96 kHz 下 1 kHz 处应该约 -3 dB，量到 {level:+.2} dB");
    }
}
