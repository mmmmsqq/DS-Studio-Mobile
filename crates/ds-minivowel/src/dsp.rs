//! Gridline mini "Vowel" 的三共振峰滤波 DSP。
//!
//! 逐行对照 `gridline/Gridline-0.7.9/src/packs/mini/mini_tone_dsp.cpp` 里的 `class Vowel`
//! （参数下标在 `mini.h` 的 `namespace vowel`，范围与默认值在 `mini_info.cpp`）：
//!
//! - 三个共振峰的中心频率（Hz）由 Open / Front 两个 0..1 的位置插值出来：
//!   `f0 = 280 + 520·open`、`f1 = 850 + 1450·front`、`f2 = 2500 + 600·front`；
//! - Shift 是整体移调（半音）：三个中心同时乘 `2^(shift/12)`；
//! - Sharpness 换算成第一个共振峰的 Q：`q = 2 + 14·sharpness`，第 k 个共振峰再乘
//!   `1 + 0.5k`（1、1.5、2 倍：越高的峰越锐）；
//! - 每个共振峰是一个 RBJ 带通（Direct Form I），左右声道各三个；
//! - 三路按 `1.0 / 0.8 / 0.4` 的幅度相加，乘 1.4 的输出增益，再与干信号按平滑后的 Mix 交叉淡化。
//!
//! C++ 里没有 LFO 扫描，也没有元音之间额外的变形 / 交叉淡化：Open / Front 每块直接读参数，
//! 唯一的平滑是 Mix 的 10 ms 一阶平滑，这里同样逐样本推进。`formants()` 是公开的，单元测试直接
//! 对着 C++ 的公式核对。
//!
//! 全程 f64 运算，没有 `unsafe`，也没有堆分配。

use std::f64::consts::PI;

/// Mix 平滑的时间常数（ms），对应 C++ `Smooth` 的默认参数（`mini_rt.h`）。
const SMOOTH_MS: f64 = 10.0;

/// 采样率兜底值：宿主给了 0、负数或者 NaN 时按它算（C++ 用 48000）。
const FALLBACK_RATE: f64 = 48_000.0;

/// 比这更小的滤波器状态当作 0，避免 denormal（C++ `Biquad::process` 的 1e-20）。
const DENORMAL: f64 = 1e-20;

/// C++ `Biquad::set` 里 Q 的下限（`std::max(q, 0.05)`）。
const MIN_Q: f64 = 0.05;

/// 三个共振峰的幅度（C++ `const double amp[3] = {1.0, 0.8, 0.4}`）。
const AMP: [f64; 3] = [1.0, 0.8, 0.4];

/// 湿信号相加时的输出增益（C++ 的 `1.4 * y`）。
const OUTPUT_GAIN: f64 = 1.4;

/// 采样率兜底：非有限值或非正数一律按 48 kHz。
fn sanitize_rate(rate: f64) -> f64 {
    if rate.is_finite() && rate > 0.0 { rate } else { FALLBACK_RATE }
}

/// 一阶平滑的系数：`SMOOTH_MS` 的时间常数（C++ `coefFor(sr, ms)`）。
fn smoothing(rate: f64) -> f64 {
    (-1.0 / (SMOOTH_MS * 0.001 * rate).max(1.0)).exp()
}

/// 三个共振峰的中心频率（Hz）。
///
/// 对应 C++ `Vowel::formants(open, front, shift, out)`：Open / Front 夹到 0..1，
/// Shift 是半音，`k = 2^(shift/12)` 整体缩放三个峰。
pub fn formants(open: f64, front: f64, shift: f64) -> [f64; 3] {
    let k = 2.0_f64.powf(shift / 12.0);
    let open = open.clamp(0.0, 1.0);
    let front = front.clamp(0.0, 1.0);
    [
        (280.0 + (800.0 - 280.0) * open) * k,
        (850.0 + (2300.0 - 850.0) * front) * k,
        (2500.0 + 600.0 * front) * k,
    ]
}

/// Sharpness（0..1）换算成第一个共振峰的 Q（C++ `q = 2.0 + 14.0 * clamp(sharpness, 0, 1)`）。
///
/// 第 k 个共振峰实际用 `q * (1 + 0.5k)`，见 [`Vowel::set`]。
fn q_of(sharpness: f64) -> f64 {
    2.0 + 14.0 * sharpness.clamp(0.0, 1.0)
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

/// RBJ 二阶节，Direct Form I，与 C++ `dsp::Biquad` 的系数和状态一一对应。
///
/// Vowel 只用带通（`Biquad::BandPass`、增益恒为 0 dB），所以这里只留带通一种设计。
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
    /// 直通（系数还没算出来之前的占位）。
    const fn pass() -> Self {
        Self { b0: 1.0, b1: 0.0, b2: 0.0, a1: 0.0, a2: 0.0, x1: 0.0, x2: 0.0, y1: 0.0, y2: 0.0 }
    }

    /// C++ `Biquad::set(BandPass, sr, hz, q, 0)`：先把 hz 夹到 [10, sr*0.49]，再走 RBJ cookbook。
    fn design(rate: f64, hz: f64, q: f64) -> Self {
        let max_hz = (rate * 0.49).max(10.0);
        let hz = if hz.is_finite() { hz.clamp(10.0, max_hz) } else { 10.0 };
        let q = if q.is_finite() { q.max(MIN_Q) } else { MIN_Q };
        let w = 2.0 * PI * hz / rate;
        let (sin_w, cos_w) = w.sin_cos();
        let alpha = sin_w / (2.0 * q);
        let a0 = 1.0 + alpha;
        Self {
            b0: alpha / a0,
            b1: 0.0,
            b2: -alpha / a0,
            a1: -2.0 * cos_w / a0,
            a2: (1.0 - alpha) / a0,
            x1: 0.0,
            x2: 0.0,
            y1: 0.0,
            y2: 0.0,
        }
    }

    /// 只换系数、留着状态（C++ 每块重新 `set`，滤波器里的声音不清）。
    fn retune(&mut self, rate: f64, hz: f64, q: f64) {
        let fresh = Self::design(rate, hz, q);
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

    /// C++ `Biquad::process`：Direct Form I，输出后把接近 0 的 `y1` 压成 0。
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

/// 三共振峰滤波器（C++ `class Vowel`）：左右声道各三个带通，Mix 逐样本平滑。
#[derive(Clone, Debug)]
pub struct Vowel {
    rate: f64,
    /// `[声道][共振峰]`：左、右各三个 RBJ 带通。
    bands: [[Biquad; 3]; 2],
    /// 当前系数对应的（中心频率, Q）。参数没变就不重算三角函数；C++ 每块无条件重算，
    /// 结果完全一样（同一组输入算出来的系数逐位相同）。
    designed: Option<([f64; 3], [f64; 3])>,
    /// Mix 的 10 ms 一阶平滑。
    mix: Smooth,
    /// Mix 的目标值（0..1），每块由 [`Vowel::set`] 更新。
    mix_target: f64,
}

impl Vowel {
    /// 新实例：滤波器还没设计（第一次 `set` 时按参数算）。
    pub fn new(rate: f64) -> Self {
        let rate = sanitize_rate(rate);
        Self {
            rate,
            bands: [[Biquad::pass(); 3]; 2],
            designed: None,
            mix: Smooth::new(rate),
            mix_target: 0.0,
        }
    }

    /// 换采样率：系数作废，滤波器状态与 Mix 平滑都清空（C++ `clear()`）。
    pub fn set_sample_rate(&mut self, rate: f64) {
        let rate = sanitize_rate(rate);
        if (rate - self.rate).abs() < 0.5 {
            return;
        }
        self.rate = rate;
        for ch in &mut self.bands {
            for b in ch {
                b.reset();
            }
        }
        self.designed = None;
        self.mix.set_rate(rate);
        self.mix.reset();
    }

    /// 忘掉滤波器里的残留与平滑器的进度（一首歌从头开始的时候）。
    pub fn reset(&mut self) {
        for ch in &mut self.bands {
            for b in ch {
                b.reset();
            }
        }
        self.mix.reset();
    }

    /// 新参数：Open / Front / Sharpness 是 0..1，Shift 是半音，Mix 是 0..1。
    ///
    /// C++ 在 `run()` 开头调用 `formants()` 和三次 `Biquad::set`，这里同序：先算三个中心频率和
    /// 三个 Q，再给左右两套滤波器换系数（保留状态）。
    pub fn set(&mut self, open: f64, front: f64, sharpness: f64, shift: f64, mix: f64) {
        let fz = formants(open, front, shift);
        let q = q_of(sharpness);
        // C++: `q * (1.0 + 0.5 * k)` → 第 0/1/2 个峰分别是 q、1.5q、2q。
        let qs = [q, q * 1.5, q * 2.0];
        if self.designed != Some((fz, qs)) {
            let rate = self.rate;
            for ch in 0..2 {
                for k in 0..3 {
                    self.bands[ch][k].retune(rate, fz[k], qs[k]);
                }
            }
            self.designed = Some((fz, qs));
        }
        // 参数范围保证 0..1；夹一下只是别让 NaN / 越界把平滑器永久污染。
        self.mix_target = if mix.is_finite() { mix.clamp(0.0, 1.0) } else { 0.0 };
    }

    /// 处理一块立体声；两个声道长度不同时只处理较短的那个长度。
    pub fn process(&mut self, left: &mut [f32], right: &mut [f32]) {
        let n = left.len().min(right.len());
        for i in 0..n {
            // C++ 每帧先推进一次 Mix，左右声道共用同一个 wet。
            let target = self.mix_target;
            let wet = self.mix.next(target);
            for (c, buf) in [&mut *left, &mut *right].into_iter().enumerate() {
                let x = buf[i] as f64;
                let mut y = 0.0;
                for k in 0..3 {
                    y += AMP[k] * self.bands[c][k].process(x);
                }
                // C++: `x * (1 - wet) + 1.4 * y * wet`
                buf[i] = (x * (1.0 - wet) + OUTPUT_GAIN * y * wet) as f32;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::TAU;

    /// 测试采样率，0.25 s；前面 0.0625 s 的滤波器过渡与 Mix 平滑不算。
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

    /// 用一组参数跑一段单频正弦，返回输出相对输入的 dB。
    ///
    /// 测量窗口取整数个周期：正弦的 RMS 只在这时与相位无关，不会把滤波器的相移误算成幅度变化。
    fn measure(hz: f64, open: f64, front: f64, sharpness: f64, shift: f64, mix: f64) -> f64 {
        let input = sine(hz, RATE, FRAMES);
        let mut left = input.clone();
        let mut right = input.clone();
        let mut v = Vowel::new(RATE);
        v.set(open, front, sharpness, shift, mix);
        v.process(&mut left, &mut right);

        let available = FRAMES - SKIP;
        let period = RATE / hz;
        let cycles = (available as f64 / period).floor().max(1.0);
        let len = ((cycles * period).round() as usize).min(available);
        let window = SKIP..(SKIP + len);
        db(rms(&left[window.clone()])) - db(rms(&input[window]))
    }

    /// 三个中心频率与 Q 的换算式和 C++ `Vowel::formants` / `run()` 逐项一致。
    #[test]
    fn formants_and_q_follow_the_original_formulas() {
        let f = formants(0.0, 0.0, 0.0);
        assert!((f[0] - 280.0).abs() < 1e-9, "f0 = {}", f[0]);
        assert!((f[1] - 850.0).abs() < 1e-9, "f1 = {}", f[1]);
        assert!((f[2] - 2500.0).abs() < 1e-9, "f2 = {}", f[2]);

        let f = formants(1.0, 1.0, 0.0);
        assert!((f[0] - 800.0).abs() < 1e-9, "f0 = {}", f[0]);
        assert!((f[1] - 2300.0).abs() < 1e-9, "f1 = {}", f[1]);
        assert!((f[2] - 3100.0).abs() < 1e-9, "f2 = {}", f[2]);

        // 中点：280+260、850+725、2500+300。
        let f = formants(0.5, 0.5, 0.0);
        assert!((f[0] - 540.0).abs() < 1e-9, "f0 = {}", f[0]);
        assert!((f[1] - 1575.0).abs() < 1e-9, "f1 = {}", f[1]);
        assert!((f[2] - 2800.0).abs() < 1e-9, "f2 = {}", f[2]);

        // Shift 是整体移调：+12 升八度、-12 降八度。
        let base = formants(0.25, 0.75, 0.0);
        let up = formants(0.25, 0.75, 12.0);
        let down = formants(0.25, 0.75, -12.0);
        for k in 0..3 {
            assert!((up[k] - 2.0 * base[k]).abs() < 1e-9, "第 {k} 峰 +12 半音没升八度");
            assert!((down[k] - 0.5 * base[k]).abs() < 1e-9, "第 {k} 峰 -12 半音没降八度");
        }

        // Open / Front 越界会被夹回 0..1（C++ 的 std::clamp）。
        let clamped = formants(2.0, -1.0, 0.0);
        let edge = formants(1.0, 0.0, 0.0);
        for k in 0..3 {
            assert!((clamped[k] - edge[k]).abs() < 1e-9, "第 {k} 峰没有夹回 0..1");
        }

        // q = 2 + 14 * sharpness。
        assert!((q_of(0.0) - 2.0).abs() < 1e-9);
        assert!((q_of(0.5) - 9.0).abs() < 1e-9);
        assert!((q_of(1.0) - 16.0).abs() < 1e-9);
        assert!((q_of(-1.0) - 2.0).abs() < 1e-9, "Sharpness 越界也要夹回 0..1");
        assert!((q_of(2.0) - 16.0).abs() < 1e-9);
    }

    /// 带通组会在各自的共振峰上抬起能量：0 号峰（280 Hz）明显高于峰与峰之间的 2 kHz。
    #[test]
    fn the_bank_boosts_its_formants() {
        // Open = Front = 0 → 三个峰在 280 / 850 / 2500 Hz。
        let at_f0 = measure(280.0, 0.0, 0.0, 0.5, 0.0, 1.0);
        let between = measure(2000.0, 0.0, 0.0, 0.5, 0.0, 1.0);
        assert!(
            at_f0 - between > 12.0,
            "280 Hz 只比 2 kHz 高 {:.2} dB",
            at_f0 - between
        );

        // Front = 0.5 → 第二个峰挪到 1575 Hz，那里同样被抬起。
        let at_f1 = measure(1575.0, 0.0, 0.5, 0.5, 0.0, 1.0);
        assert!(
            at_f1 - between > 8.0,
            "1575 Hz 只比 2 kHz 高 {:.2} dB",
            at_f1 - between
        );
    }

    /// Mix = 0 是逐样本的纯干信号（C++ 的 `x * (1 - wet)`）。
    #[test]
    fn mix_zero_is_a_clean_bypass() {
        let input = sine(700.0, RATE, 512);
        let mut left = input.clone();
        let mut right = input.clone();
        let mut v = Vowel::new(RATE);
        v.set(0.3, 0.7, 0.8, 5.0, 0.0);
        v.process(&mut left, &mut right);
        for i in 0..input.len() {
            assert_eq!(left[i], input[i], "第 {i} 帧左声道不是纯干信号");
            assert_eq!(right[i], input[i], "第 {i} 帧右声道不是纯干信号");
        }
    }

    /// Sharpness 越大，共振峰越窄：偏离中心同样的距离，衰减更多。
    #[test]
    fn sharpness_tightens_the_bell() {
        let soft_peak = measure(280.0, 0.0, 0.0, 0.0, 0.0, 1.0);
        let soft_off = measure(400.0, 0.0, 0.0, 0.0, 0.0, 1.0);
        let sharp_peak = measure(280.0, 0.0, 0.0, 1.0, 0.0, 1.0);
        let sharp_off = measure(400.0, 0.0, 0.0, 1.0, 0.0, 1.0);
        let soft = soft_peak - soft_off;
        let sharp = sharp_peak - sharp_off;
        assert!(
            sharp > soft * 3.0,
            "Sharpness 1 的对比只有 {sharp:.1} dB，Sharpness 0 是 {soft:.1} dB"
        );
    }

    /// reset 之后滤波器里没有残留。
    #[test]
    fn reset_clears_the_filters() {
        let mut v = Vowel::new(RATE);
        v.set(0.9, 0.4, 0.85, 0.0, 1.0);
        let mut left = sine(280.0, RATE, 2048);
        let mut right = left.clone();
        v.process(&mut left, &mut right);

        v.reset();
        let mut tail_left = vec![0.0f32; 512];
        let mut tail_right = vec![0.0f32; 512];
        v.process(&mut tail_left, &mut tail_right);
        assert!(rms(&tail_left) < 1e-9 && rms(&tail_right) < 1e-9, "reset 后还有残留");
    }

    /// 参数取上下限（Shift ±12、Sharpness 0/1、Open/Front 0/1）时输出有限、不发散。
    #[test]
    fn stays_finite_at_the_extremes() {
        for &(open, front, sharpness, shift) in
            &[(0.0, 0.0, 0.0, -12.0), (1.0, 1.0, 1.0, 12.0), (0.0, 1.0, 1.0, 0.0), (1.0, 0.0, 0.0, 12.0)]
        {
            for &hz in &[80.0, 280.0, 2000.0, 8000.0] {
                let d = measure(hz, open, front, sharpness, shift, 1.0);
                assert!(
                    d.is_finite() && (-80.0..12.0).contains(&d),
                    "open {open} front {front} sharpness {sharpness} shift {shift}、{hz} Hz：{d:+.2} dB"
                );
            }
        }
    }
}
