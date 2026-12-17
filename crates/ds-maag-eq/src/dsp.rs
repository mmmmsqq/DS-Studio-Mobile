//! DS Maag EQ 的 DSP：四段搁架 / 峰值滤波器串联，末端一个输出增益。
//!
//! 信号链（左右各一套状态，参数每块重算）：`10 Hz 低搁架（Q 0.7，0..+10 dB）
//! → 160 Hz 低搁架（Q 0.7，0..+8 dB）→ 1 kHz 峰值（Q 0.8，0..+6 dB）
//! → 10 kHz 高搁架（Q 0.7，0..+12 dB）→ 输出增益`。
//!
//! 系数是 RBJ Audio EQ Cookbook 的公式；界面上的频响曲线用的也是同一份系数（[`response_db`]），画出来的
//! 和听到的是同一条。四段的参数都是 0..100 的「提升比例」——0 是直通、100 是表里写的最大提升；输出增益
//! 以 dB 计，夹在 ±12 dB（参数按 0.1 dB 存，±120 = ±12 dB）。
//!
//! 每段每个声道各有一套状态（转置直接 II 型的 z1 / z2），左右完全独立，声像不会被拧动。内部一律 f64，
//! 进出是 f32；实时线程里不分配、不 unwrap、不 panic。采样率拿不到（0、负数或 NaN）时退回 48 kHz，
//! 参数也先夹回范围。

use std::f64::consts::TAU;

/// 采样率兜底值：0、负数或 NaN 都按 48 kHz 算。
const FALLBACK_RATE: f64 = 48_000.0;

/// 界面画频响曲线时用的采样率（曲线只表达形状，和实际采样率无关）。
const DISPLAY_RATE: f64 = 48_000.0;

/// 增益夹取的上下限（dB）：四段最多 +12 dB，这里统一留到 ±24。
const MAX_GAIN_DB: f64 = 24.0;

/// 输出增益的上下限（dB）：参数存 ±120，即 ±12 dB。
pub const MAX_OUT_DB: f64 = 12.0;

/// 一段的形状。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    /// 低搁架：转折频率以下抬起。
    LowShelf,
    /// 峰值：只在中心频率附近抬起。
    Peak,
    /// 高搁架：转折频率以上抬起。
    HighShelf,
}

/// 一段的固定部分：形状、中心 / 转折频率、Q，以及拉满时的提升量（dB）。
#[derive(Clone, Copy, Debug)]
pub struct Band {
    pub shape: Shape,
    pub hz: f64,
    pub q: f64,
    pub max_db: f64,
}

/// 五段，顺序同参数：sub / low / mid / high / air。Air 的 `hz` 是占位，实际由 [`AIR_HZ`] 里的档位决定。
pub const BANDS: [Band; 5] = [
    Band { shape: Shape::LowShelf, hz: 10.0, q: 0.7, max_db: 10.0 },
    Band { shape: Shape::LowShelf, hz: 40.0, q: 0.7, max_db: 8.0 },
    Band { shape: Shape::Peak, hz: 160.0, q: 0.8, max_db: 6.0 },
    Band { shape: Shape::Peak, hz: 650.0, q: 0.8, max_db: 6.0 },
    Band { shape: Shape::HighShelf, hz: 2_500.0, q: 0.7, max_db: 12.0 },
];

/// Air 段可选的频率（Hz）：Mäag EQ4 的可扫 AIR BAND，从 2.5 kHz 到 40 kHz。
pub const AIR_HZ: [f64; 5] = [2_500.0, 5_000.0, 10_000.0, 20_000.0, 40_000.0];

/// 采样率兜底：0、负数、NaN、无穷大都按 48 kHz。
fn sanitize_rate(rate: f64) -> f64 {
    if rate.is_finite() && rate > 0.0 { rate } else { FALLBACK_RATE }
}

/// 0..100 的百分比 → 第 `index` 段的提升量（dB）。越界与非有限值都夹回 0..100。
pub fn band_db(index: usize, v: f64) -> f64 {
    let Some(b) = BANDS.get(index) else { return 0.0 };
    let t = if v.is_finite() { v.clamp(0.0, 100.0) } else { 0.0 };
    t / 100.0 * b.max_db
}

/// 频率夹到 `[1, 0.45·rate]`，免得 w0 越过 π 之后系数翻号。
fn omega(rate: f64, hz: f64) -> f64 {
    let rate = sanitize_rate(rate);
    let f0 = if hz.is_finite() { hz.clamp(1.0, rate * 0.45) } else { 1_000.0 };
    TAU * f0 / rate
}

/// Q 兜底：非正数 / 非有限值按 0.1 算（正常参数永远到不了这里）。
fn safe_q(q: f64) -> f64 {
    if q.is_finite() && q > 0.0 { q } else { 0.1 }
}

/// 一个二阶节的系数，已经按 `a0` 归一化。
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
    /// 除以 `a0`；系数不是有限值或 `a0` 退化成 0 时退回直通，绝不把 NaN 写进状态。
    fn normalized(b0: f64, b1: f64, b2: f64, a0: f64, a1: f64, a2: f64) -> Self {
        if !a0.is_finite() || a0.abs() < f64::MIN_POSITIVE {
            return Coeffs::default();
        }
        let inv = 1.0 / a0;
        let c = Coeffs { b0: b0 * inv, b1: b1 * inv, b2: b2 * inv, a1: a1 * inv, a2: a2 * inv };
        if c.b0.is_finite() && c.b1.is_finite() && c.b2.is_finite() && c.a1.is_finite() && c.a2.is_finite() {
            c
        } else {
            Coeffs::default()
        }
    }

    /// RBJ peaking EQ：在 `hz` 处提升 / 衰减 `db` dB，钟形的宽窄由 `q` 定。
    pub fn peaking(rate: f64, hz: f64, q: f64, db: f64) -> Self {
        if !db.is_finite() || db.abs() < 1e-9 {
            return Coeffs::default();
        }
        let a = 10f64.powf(db.clamp(-MAX_GAIN_DB, MAX_GAIN_DB) / 40.0);
        let (sin, cos) = omega(rate, hz).sin_cos();
        let alpha = sin / (2.0 * safe_q(q));
        Coeffs::normalized(
            1.0 + alpha * a,
            -2.0 * cos,
            1.0 - alpha * a,
            1.0 + alpha / a,
            -2.0 * cos,
            1.0 - alpha / a,
        )
    }

    /// RBJ low shelf：`hz` 以下抬起 `db` dB（0 dB 退回直通）。
    pub fn low_shelf(rate: f64, hz: f64, q: f64, db: f64) -> Self {
        if !db.is_finite() || db.abs() < 1e-9 {
            return Coeffs::default();
        }
        let a = 10f64.powf(db.clamp(-MAX_GAIN_DB, MAX_GAIN_DB) / 40.0);
        let (sin, cos) = omega(rate, hz).sin_cos();
        let alpha = sin / (2.0 * safe_q(q));
        let sqrt_a = a.sqrt();
        let tsaa = 2.0 * sqrt_a * alpha;
        Coeffs::normalized(
            a * ((a + 1.0) - (a - 1.0) * cos + tsaa),
            2.0 * a * ((a - 1.0) - (a + 1.0) * cos),
            a * ((a + 1.0) - (a - 1.0) * cos - tsaa),
            (a + 1.0) + (a - 1.0) * cos + tsaa,
            -2.0 * ((a - 1.0) + (a + 1.0) * cos),
            (a + 1.0) + (a - 1.0) * cos - tsaa,
        )
    }

    /// RBJ high shelf：`hz` 以上抬起 `db` dB（0 dB 退回直通）。
    pub fn high_shelf(rate: f64, hz: f64, q: f64, db: f64) -> Self {
        if !db.is_finite() || db.abs() < 1e-9 {
            return Coeffs::default();
        }
        let a = 10f64.powf(db.clamp(-MAX_GAIN_DB, MAX_GAIN_DB) / 40.0);
        let (sin, cos) = omega(rate, hz).sin_cos();
        let alpha = sin / (2.0 * safe_q(q));
        let sqrt_a = a.sqrt();
        let tsaa = 2.0 * sqrt_a * alpha;
        Coeffs::normalized(
            a * ((a + 1.0) + (a - 1.0) * cos + tsaa),
            -2.0 * a * ((a - 1.0) + (a + 1.0) * cos),
            a * ((a + 1.0) + (a - 1.0) * cos - tsaa),
            (a + 1.0) - (a - 1.0) * cos + tsaa,
            2.0 * ((a - 1.0) - (a + 1.0) * cos),
            (a + 1.0) - (a - 1.0) * cos - tsaa,
        )
    }

    /// 一段按它自己的形状算系数。
    pub fn of_band(band: Band, rate: f64, db: f64) -> Self {
        match band.shape {
            Shape::LowShelf => Coeffs::low_shelf(rate, band.hz, band.q, db),
            Shape::Peak => Coeffs::peaking(rate, band.hz, band.q, db),
            Shape::HighShelf => Coeffs::high_shelf(rate, band.hz, band.q, db),
        }
    }

    /// 在 `hz` 处的幅度（线性，1 = 不动）：界面的频响曲线用它。
    pub fn magnitude(&self, rate: f64, hz: f64) -> f64 {
        let rate = sanitize_rate(rate);
        if !hz.is_finite() {
            return 1.0;
        }
        let w = TAU * hz.clamp(0.0, rate * 0.5) / rate;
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

/// 五段串联在 `hz` 处的合成幅度（dB）。`boosts` 是五段各自的提升量（dB），`air_hz` 是 Air 段的频率。
///
/// 界面（`Spec::paint`）拿不到实时采样率，这里固定按 48 kHz 算；20 Hz..20 kHz 这一段里两种采样率的差别远
/// 小于一个像素。
pub fn response_db(boosts: &[f64; 5], air_hz: f64, hz: f64) -> f64 {
    let mut mag = 1.0;
    for (i, band) in BANDS.iter().enumerate() {
        if let Some(&db) = boosts.get(i) {
            let band = if i == 4 { Band { hz: air_hz, ..*band } } else { *band };
            mag *= Coeffs::of_band(band, DISPLAY_RATE, db).magnitude(DISPLAY_RATE, hz);
        }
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
    /// 换一段的系数（采样率 / 提升量变了）。
    fn set(&mut self, rate: f64, band: Band, db: f64) {
        self.c = Coeffs::of_band(band, rate, db);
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

/// 五段 Maag 风格 EQ：左右各五个串联的二阶节，最后是输出增益。
#[derive(Clone, Copy, Debug)]
pub struct MaagEq {
    rate: f64,
    stages: [Stage; 5],
    air_hz: f64,
}

impl Default for MaagEq {
    fn default() -> Self {
        MaagEq::new(FALLBACK_RATE)
    }
}

impl MaagEq {
    /// 按 `rate` 建一个全直的实例（五段 0 dB、输出 0 dB，Air 默认 2.5 kHz）。
    pub fn new(rate: f64) -> Self {
        let mut s = MaagEq { rate: FALLBACK_RATE, stages: [Stage::default(); 5], air_hz: AIR_HZ[0] };
        s.set_sample_rate(rate);
        s
    }

    /// 换采样率：重算系数、清状态。0 或非有限值退回 48 kHz。
    pub fn set_sample_rate(&mut self, rate: f64) {
        self.rate = sanitize_rate(rate);
        let rate = self.rate;
        for (i, st) in self.stages.iter_mut().enumerate() {
            st.set(rate, band_at(i, self.air_hz), 0.0);
            st.clear();
        }
    }

    /// 忘掉状态（一首歌的开头），系数照旧。
    pub fn reset(&mut self) {
        for st in &mut self.stages {
            st.clear();
        }
    }

    /// 处理一整块：`gains` 是五段的提升比例（0..100，顺序 sub/low/mid/high/air），`air_hz` 是 Air 段频率，
    /// `output_db` 是末端输出增益（dB）。
    ///
    /// 左右等长地处理，每块重算一次系数；参数在 [`band_db`] 里夹回 0..100，输出夹在 ±12 dB。
    pub fn process(
        &mut self,
        left: &mut [f32],
        right: &mut [f32],
        gains: [f64; 5],
        air_hz: f64,
        output_db: f64,
    ) {
        let boosts = [
            band_db(0, gains[0]),
            band_db(1, gains[1]),
            band_db(2, gains[2]),
            band_db(3, gains[3]),
            band_db(4, gains[4]),
        ];
        self.air_hz = air_hz;
        let rate = self.rate;
        for (i, st) in self.stages.iter_mut().enumerate() {
            st.set(rate, band_at(i, air_hz), boosts[i]);
        }
        let out_db = if output_db.is_finite() { output_db.clamp(-MAX_OUT_DB, MAX_OUT_DB) } else { 0.0 };
        let out = 10f64.powf(out_db / 20.0);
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

/// 第 `index` 段的形状：Air（第 4 段）用 `air_hz` 覆盖固定频率。
fn band_at(index: usize, air_hz: f64) -> Band {
    if index == 4 {
        Band { hz: air_hz, ..BANDS[4] }
    } else {
        BANDS[index]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 一段正弦（幅度 0.5）跑过整个 DSP，返回输出相对输入的增益（dB）。
    ///
    /// 信号长 2 s，前 0.5 s 留给滤波器过渡，量剩下 1.5 s 的 RMS；1.5 s 对测试用到的每个频率（2 / 30 / 100 Hz、
    /// 1 k / 10 k / 15 kHz）都是整周期，RMS 不会被半截周期带偏。
    fn gain_db(boosts: [f64; 5], output_db: f64, hz: f64) -> f64 {
        const RATE: f64 = 48_000.0;
        const SKIP: usize = 24_000;
        const N: usize = 96_000;
        let sine = |i: usize| (TAU * hz * i as f64 / RATE).sin() * 0.5;
        let mut left: Vec<f32> = (0..N).map(|i| sine(i) as f32).collect();
        let mut right: Vec<f32> = (0..N).map(|i| sine(i) as f32).collect();
        let mut eq = MaagEq::new(RATE);
        eq.process(&mut left, &mut right, boosts, AIR_HZ[2], output_db);
        let rms = |s: &[f32]| {
            (s[SKIP..].iter().map(|&x| f64::from(x) * f64::from(x)).sum::<f64>() / (N - SKIP) as f64).sqrt()
        };
        // 幅度 0.5 的正弦，RMS 是 0.5 / √2。
        20.0 * (rms(&left).max(1e-12) / (0.5 / 2f64.sqrt())).log10()
    }

    /// 五段全 0、输出 0 dB 时就是直通：三个频率上都在 ±0.01 dB 内；采样率给 0 也照样直通（退回 48 kHz）。
    #[test]
    fn all_zero_boosts_pass_the_signal_through() {
        for hz in [30.0, 1_000.0, 10_000.0] {
            let g = gain_db([0.0; 5], 0.0, hz);
            assert!(g.abs() < 0.01, "{hz} Hz 应直通，量到 {g:+.4} dB");
        }
        // 采样率 0：退回 48 kHz，还是直通。
        let mut eq = MaagEq::new(0.0);
        assert_eq!(eq.rate, FALLBACK_RATE);
        let mut l = [0.5f32; 16];
        let mut r = [0.5f32; 16];
        eq.process(&mut l, &mut r, [0.0; 5], AIR_HZ[2], 0.0);
        for i in 0..16 {
            assert!((l[i] - 0.5).abs() < 1e-6, "左声道第 {i} 个样点变了：{}", l[i]);
            assert!((r[i] - 0.5).abs() < 1e-6, "右声道第 {i} 个样点变了：{}", r[i]);
        }
    }

    /// Air 拉满时 10 kHz 处抬起来，越往高频越接近 +12 dB，低频完全不动。
    #[test]
    fn the_air_shelf_lifts_10_khz() {
        let at_10k = gain_db([0.0, 0.0, 0.0, 0.0, 100.0], 0.0, 10_000.0);
        assert!((4.0..=12.0).contains(&at_10k), "10 kHz 应被 Air 抬起，量到 {at_10k:+.3} dB");
        let at_15k = gain_db([0.0, 0.0, 0.0, 0.0, 100.0], 0.0, 15_000.0);
        assert!(at_15k > at_10k, "高搁架应继续往上涨：10 kHz {at_10k:+.3}、15 kHz {at_15k:+.3}");
        let at_100 = gain_db([0.0, 0.0, 0.0, 0.0, 100.0], 0.0, 100.0);
        assert!(at_100.abs() < 0.05, "Air 不该动低端，100 Hz 量到 {at_100:+.3} dB");
    }

    /// Sub 拉满时 30 Hz 已经抬了一点，再往下到 2 Hz 接近 +10 dB；中频完全不动。
    #[test]
    fn the_sub_shelf_lifts_30_hz_and_below() {
        let at_30 = gain_db([100.0, 0.0, 0.0, 0.0, 0.0], 0.0, 30.0);
        assert!(at_30 > 0.1, "30 Hz 应被 10 Hz 搁架抬起，量到 {at_30:+.3} dB");
        let at_2 = gain_db([100.0, 0.0, 0.0, 0.0, 0.0], 0.0, 2.0);
        assert!(at_2 > 9.0 && at_2 <= 10.05, "2 Hz 应接近 +10 dB，量到 {at_2:+.3} dB");
        let at_1k = gain_db([100.0, 0.0, 0.0, 0.0, 0.0], 0.0, 1_000.0);
        assert!(at_1k.abs() < 0.02, "Sub 不该动中频，1 kHz 量到 {at_1k:+.3} dB");
    }

    /// High 段（650 Hz 峰值）拉满时 650 Hz 附近抬起来，低频与 10 kHz 不动。
    #[test]
    fn the_high_peak_lifts_650_hz() {
        let at_650 = gain_db([0.0, 0.0, 0.0, 100.0, 0.0], 0.0, 650.0);
        assert!((3.0..=6.0).contains(&at_650), "650 Hz 应被 High 抬起，量到 {at_650:+.3} dB");
        let at_100 = gain_db([0.0, 0.0, 0.0, 100.0, 0.0], 0.0, 100.0);
        assert!(at_100 < at_650, "High 段不该动低频：100 Hz {at_100:+.3}");
        let at_10k = gain_db([0.0, 0.0, 0.0, 100.0, 0.0], 0.0, 10_000.0);
        assert!(at_10k < at_650, "High 段不该动高频：10 kHz {at_10k:+.3}");
    }
}
