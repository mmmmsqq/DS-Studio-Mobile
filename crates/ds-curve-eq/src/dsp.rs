//! DS Curve EQ 的 DSP：五段串联的 peaking biquad（RBJ cookbook 的公式，Q = 0.9）加一个末端输出增益。
//!
//! 信号流：左 / 右各自依次过 low（80 Hz）→ lowmid（300 Hz）→ mid（1 kHz）→ highmid（3.5 kHz）→
//! high（10 kHz）五个 peaking 段，最后乘上 output 的线性增益。每段每个声道各有一套状态（转置直接 II 型的
//! z1 / z2），所以左右完全独立，声像不会被拧动。
//!
//! 系数就是 RBJ 的 peaking EQ：`A = 10^(dB/40)`、`w0 = 2π·f0/fs`、`alpha = sin(w0) / (2Q)`，
//! `b = [1 + alpha·A, -2cos(w0), 1 - alpha·A]`、`a = [1 + alpha/A, -2cos(w0), 1 - alpha/A]`，两端都除以 `a0`。
//! 界面上的频响曲线用的也是这一份系数（[`response_db`]），画出来的和听到的是同一条。
//!
//! 内部一律 f64，进出是 f32；实时线程里不分配、不 unwrap、不 panic。增益（五段和输出）都夹在 ±18 dB 里，
//! 采样率拿不到（0 或非有限值）时退回 48 kHz。

/// 五段的中心频率（Hz），顺序同参数：low / lowmid / mid / highmid / high。
pub const CENTERS: [f64; 5] = [80.0, 300.0, 1_000.0, 3_500.0, 10_000.0];

/// 五段共用的 Q：够宽的钟形，叠起来是一条顺滑的曲线。
pub const Q: f64 = 0.9;

/// 增益的上下限（dB）：参数存成 0.1 dB 整数（±180 = ±18 dB），DSP 里再夹一次。
pub const MAX_DB: f64 = 18.0;

/// 采样率缺失时用的值。
const FALLBACK_RATE: f64 = 48_000.0;

/// peaking biquad 的系数，已经按 `a0` 归一化。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Coeffs {
    pub b0: f64,
    pub b1: f64,
    pub b2: f64,
    pub a1: f64,
    pub a2: f64,
}

impl Default for Coeffs {
    /// 直通：`b0 = 1`，其余全是 0。
    fn default() -> Self {
        Coeffs { b0: 1.0, b1: 0.0, b2: 0.0, a1: 0.0, a2: 0.0 }
    }
}

impl Coeffs {
    /// RBJ peaking EQ：在 `hz` 处提升 / 衰减 `db` dB，钟形的宽窄由 `q` 定。
    ///
    /// `rate` 不是正数时按 48 kHz 算；中心频率夹在 1 Hz 与 0.9 倍奈奎斯特频率之间，免得 `w0` 越过 π 之后
    /// `sin` 变负、系数翻号。
    pub fn peaking(rate: f64, hz: f64, q: f64, db: f64) -> Self {
        let rate = if rate.is_finite() && rate > 0.0 { rate } else { FALLBACK_RATE };
        let f0 = hz.clamp(1.0, rate * 0.45);
        let w0 = std::f64::consts::TAU * f0 / rate;
        let (sin, cos) = w0.sin_cos();
        let q = if q > 0.0 { q } else { 0.1 };
        let alpha = sin / (2.0 * q);
        let a = 10f64.powf(db.clamp(-MAX_DB, MAX_DB) / 40.0);
        let a0 = 1.0 + alpha / a;
        // `a0` 正常总在 1 附近；真出了怪值就退回直通，不写 NaN 进状态。
        if !a0.is_finite() || a0.abs() < f64::MIN_POSITIVE {
            return Coeffs::default();
        }
        Coeffs {
            b0: (1.0 + alpha * a) / a0,
            b1: (-2.0 * cos) / a0,
            b2: (1.0 - alpha * a) / a0,
            a1: (-2.0 * cos) / a0,
            a2: (1.0 - alpha / a) / a0,
        }
    }

    /// 在 `hz` 处的幅度（线性，1 = 不动）：界面的频响曲线用它。
    pub fn magnitude(&self, rate: f64, hz: f64) -> f64 {
        let rate = if rate.is_finite() && rate > 0.0 { rate } else { FALLBACK_RATE };
        let w = std::f64::consts::TAU * hz.clamp(0.0, rate * 0.5) / rate;
        let (s1, c1) = w.sin_cos();
        let (s2, c2) = (2.0 * w).sin_cos();
        // 分子 b0 + b1·z⁻¹ + b2·z⁻²、分母 1 + a1·z⁻¹ + a2·z⁻²，其中 z⁻¹ = cos w − i·sin w。
        let (nr, ni) = (self.b0 + self.b1 * c1 + self.b2 * c2, -(self.b1 * s1 + self.b2 * s2));
        let (dr, di) = (1.0 + self.a1 * c1 + self.a2 * c2, -(self.a1 * s1 + self.a2 * s2));
        let num = nr * nr + ni * ni;
        let den = dr * dr + di * di;
        if !den.is_finite() || den < 1e-30 {
            return 1.0;
        }
        (num / den).max(0.0).sqrt()
    }
}

/// 五段串联在 `hz` 处的合成幅度（dB）。
///
/// 界面（`Spec::paint`）拿不到实时采样率，这里固定按 48 kHz 算；20 Hz..20 kHz 这一段里两种采样率的差别远
/// 小于一个像素。
pub fn response_db(gains: &[f64; 5], hz: f64) -> f64 {
    let mut mag = 1.0;
    for (i, &f0) in CENTERS.iter().enumerate() {
        mag *= Coeffs::peaking(FALLBACK_RATE, f0, Q, gains[i]).magnitude(FALLBACK_RATE, hz);
    }
    20.0 * mag.max(1e-12).log10()
}

/// 一段：系数 + 左右两个声道各一对延迟（转置直接 II 型）。
#[derive(Clone, Copy, Debug)]
struct Stage {
    c: Coeffs,
    z: [[f64; 2]; 2],
}

impl Default for Stage {
    fn default() -> Self {
        Stage { c: Coeffs::default(), z: [[0.0; 2]; 2] }
    }
}

impl Stage {
    /// 换一段的系数（采样率 / 增益变了）。
    fn set(&mut self, rate: f64, f0: f64, db: f64) {
        self.c = Coeffs::peaking(rate, f0, Q, db);
    }

    /// 忘掉延迟：系数照旧。
    fn clear(&mut self) {
        self.z = [[0.0; 2]; 2];
    }

    /// 过一个样点；`ch` 是 0（左）或 1（右）。
    fn step(&mut self, ch: usize, x: f64) -> f64 {
        let Coeffs { b0, b1, b2, a1, a2 } = self.c;
        // `ch & 1` 只会是 0 / 1，索引不可能越界，所以这里不用检查也不会 panic。
        let z = &mut self.z[ch & 1];
        let y = b0.mul_add(x, z[0]);
        z[0] = b1.mul_add(x, a1.mul_add(-y, z[1]));
        z[1] = b2.mul_add(x, -(a2 * y));
        y
    }
}

/// 五段曲线 EQ：左右各五个串联的 peaking biquad，最后是输出增益。
#[derive(Clone, Copy, Debug)]
pub struct CurveEq {
    rate: f64,
    stages: [Stage; 5],
}

impl Default for CurveEq {
    fn default() -> Self {
        CurveEq::new(FALLBACK_RATE)
    }
}

impl CurveEq {
    /// 按 `rate` 建一个全直的实例（五段 0 dB、输出 0 dB）。
    pub fn new(rate: f64) -> Self {
        let mut s = CurveEq { rate: FALLBACK_RATE, stages: [Stage::default(); 5] };
        s.set_sample_rate(rate);
        s
    }

    /// 换采样率：重算系数、清状态。0 或非有限值退回 48 kHz。
    pub fn set_sample_rate(&mut self, rate: f64) {
        self.rate = if rate.is_finite() && rate > 0.0 { rate } else { FALLBACK_RATE };
        let rate = self.rate;
        for (i, st) in self.stages.iter_mut().enumerate() {
            st.set(rate, CENTERS[i], 0.0);
            st.clear();
        }
    }

    /// 忘掉状态（一首歌的开头），系数照旧。
    pub fn reset(&mut self) {
        for st in &mut self.stages {
            st.clear();
        }
    }

    /// 处理一整块：`low`..`high` 是五段的增益（dB），`output_db` 是末端输出增益（dB）。左右等长地处理。
    pub fn process(
        &mut self,
        left: &mut [f32],
        right: &mut [f32],
        low: f64,
        lowmid: f64,
        mid: f64,
        highmid: f64,
        high: f64,
        output_db: f64,
    ) {
        let gains = [low, lowmid, mid, highmid, high];
        let rate = self.rate;
        for (i, st) in self.stages.iter_mut().enumerate() {
            st.set(rate, CENTERS[i], gains[i]);
        }
        // 输出增益也夹在 ±18 dB 里（参数本身只到 ±12 dB）。
        let out = 10f64.powf(output_db.clamp(-MAX_DB, MAX_DB) / 20.0);
        let n = left.len().min(right.len());
        for i in 0..n {
            let mut l = f64::from(left[i]);
            let mut r = f64::from(right[i]);
            for st in &mut self.stages {
                l = st.step(0, l);
                r = st.step(1, r);
            }
            left[i] = (l * out) as f32;
            right[i] = (r * out) as f32;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 一段正弦（幅度 0.5）跑过整个 DSP，返回输出相对输入的增益（dB）。
    ///
    /// 测量窗口从第 4800 个样点开始（滤波器的过渡态到那时早没了，80 Hz 上也等了 100 ms）。4800 与剩下的
    /// 19200 个样点对 50 Hz / 80 Hz / 1 kHz / 10 kHz 都是整周期，RMS 不会被半截周期带偏。
    fn gain_db(gains: [f64; 5], output_db: f64, hz: f64) -> f64 {
        const RATE: f64 = 48_000.0;
        const SKIP: usize = 4800;
        let n = 24_000usize;
        let sine = |i: usize| (std::f64::consts::TAU * hz * i as f64 / RATE).sin() * 0.5;
        let mut left: Vec<f32> = (0..n).map(|i| sine(i) as f32).collect();
        let mut right: Vec<f32> = (0..n).map(|i| sine(i) as f32).collect();
        let mut eq = CurveEq::new(RATE);
        eq.process(&mut left, &mut right, gains[0], gains[1], gains[2], gains[3], gains[4], output_db);
        let rms = |s: &[f32]| {
            (s[SKIP..].iter().map(|&x| f64::from(x) * f64::from(x)).sum::<f64>() / (n - SKIP) as f64).sqrt()
        };
        // 幅度 0.5 的正弦，RMS 是 0.5 / √2。
        20.0 * (rms(&left).max(1e-12) / (0.5 / 2f64.sqrt())).log10()
    }

    /// 五段全 0、输出 0 dB 时就是直通：三个频率上都在 ±0.01 dB 内；采样率给 0 也照样直通（退回 48 kHz）。
    #[test]
    fn all_zero_gains_pass_the_signal_through() {
        for hz in [50.0, 1_000.0, 10_000.0] {
            let g = gain_db([0.0; 5], 0.0, hz);
            assert!(g.abs() < 0.01, "{hz} Hz 应直通，量到 {g:+.4} dB");
        }
        // 采样率 0：退回 48 kHz，还是直通。
        let mut eq = CurveEq::new(0.0);
        assert_eq!(eq.rate, FALLBACK_RATE);
        let mut l = [0.5f32; 16];
        let mut r = [0.5f32; 16];
        eq.process(&mut l, &mut r, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
        for i in 0..16 {
            assert!((l[i] - 0.5).abs() < 1e-4, "左声道第 {i} 个样点变了：{}", l[i]);
            assert!((r[i] - 0.5).abs() < 1e-4, "右声道第 {i} 个样点变了：{}", r[i]);
        }
    }

    /// 单段提升 6 dB：中心频率处接近 +6 dB，别处几乎不动；反过来一段 -6 dB 也一样。
    #[test]
    fn one_band_boost_shows_up_at_its_centre() {
        // 低段 +6 dB：80 Hz 处约 +6 dB，10 kHz 上没感觉。
        let low = gain_db([6.0, 0.0, 0.0, 0.0, 0.0], 0.0, 80.0);
        assert!((low - 6.0).abs() < 0.2, "80 Hz 应约 +6 dB，量到 {low:+.3}");
        let far = gain_db([6.0, 0.0, 0.0, 0.0, 0.0], 0.0, 10_000.0);
        assert!(far.abs() < 0.2, "10 kHz 不该被低段抬起，量到 {far:+.3}");
        // 高段 -6 dB：10 kHz 处约 -6 dB，80 Hz 上没感觉。
        let high = gain_db([0.0, 0.0, 0.0, 0.0, -6.0], 0.0, 10_000.0);
        assert!((high + 6.0).abs() < 0.2, "10 kHz 应约 -6 dB，量到 {high:+.3}");
        let low_side = gain_db([0.0, 0.0, 0.0, 0.0, -6.0], 0.0, 80.0);
        assert!(low_side.abs() < 0.2, "80 Hz 不该被高段压到，量到 {low_side:+.3}");
    }

    /// 输出增益对整个信号生效：-6 / +3 dB 都量得出来，和某一段的提升还能叠加抵消。
    #[test]
    fn the_output_gain_scales_everything() {
        for db in [-6.0, 3.0] {
            let g = gain_db([0.0; 5], db, 1_000.0);
            assert!((g - db).abs() < 0.02, "输出 {db:+.1} dB 量到 {g:+.3}");
        }
        // mid +6 dB 再输出 -6 dB：1 kHz 处回到 0 dB。
        let g = gain_db([0.0, 0.0, 6.0, 0.0, 0.0], -6.0, 1_000.0);
        assert!(g.abs() < 0.25, "mid +6 dB 与输出 -6 dB 应抵消，量到 {g:+.3}");
    }
}
