//! DS Morph EQ 的 DSP：低搁架 120 Hz + 峰值 1 kHz + 高搁架 6 kHz 三段串联（RBJ cookbook，Q = 0.9），
//! 三段的中心频率被 Morph 整体推动：0 = 0.5×、50 = 原位置、100 = 2×（`2^((morph − 50) / 50)`）。
//!
//! 信号流：左 / 右各自依次过 low → mid → high 三段，再和干声按 Mix 线性混合。每段每个声道各有一套状态
//! （转置直接 II 型的 z1 / z2），所以左右完全独立，声像不会被拧动。
//!
//! 系数就是 RBJ 的 low shelf / peaking / high shelf：`A = 10^(dB/40)`、`w0 = 2π·f0/fs`、
//! `alpha = sin(w0) / (2Q)`，两个 shelf 再取 `s = 2·√A·alpha`；分子分母都除以 `a0`。系数在每块开头按当前
//! 四个参数重算一次（不缓存、不比较），块内不变，滤波器状态一直保留。界面上的两条频响曲线用的也是这一份
//! 系数（[`response_db`]），画出来的和听到的是同一条。
//!
//! 内部一律 f64，进出是 f32；实时线程里不分配、不 unwrap、不 panic。增益夹在 ±18 dB、频率夹在
//! 20 Hz..0.45×采样率，采样率拿不到（0 / 负数 / 非有限值）时退回 48 kHz。

use std::f64::consts::TAU;

/// 三段的基础中心频率（Hz），顺序同参数：low / mid / high。Morph = 50 时就在这里。
pub const BASE_HZ: [f64; 3] = [120.0, 1_000.0, 6_000.0];

/// 三段共用的 Q：够宽的搁架与钟形，叠起来是一条顺滑的曲线（RBJ 的 shelf 也拿它当斜率参数）。
pub const Q: f64 = 0.9;

/// 增益的上下限（dB）：参数存成 0.1 dB 整数（±180 = ±18 dB），DSP 里再夹一次。
pub const MAX_DB: f64 = 18.0;

/// Morph 的原位置与半程（0..100，50 = 不动）。
pub const MORPH_MID: f64 = 50.0;
const MORPH_SPAN: f64 = 50.0;

/// 采样率缺失时用的值。
const FALLBACK_RATE: f64 = 48_000.0;

/// 频率的硬下限（Hz）与上限占采样率的比例。
const MIN_HZ: f64 = 20.0;
const MAX_HZ_RATIO: f64 = 0.45;

/// 三段的种类，顺序同 [`BASE_HZ`]。
#[derive(Clone, Copy, Debug, PartialEq)]
enum Band {
    LowShelf,
    Peaking,
    HighShelf,
}

impl Band {
    /// 按占位下标取一段（0 = 低架，1 = 峰值，2 = 高架）：越界就夹回两端，不会 panic。
    fn at(index: usize) -> Band {
        match index {
            0 => Band::LowShelf,
            1 => Band::Peaking,
            _ => Band::HighShelf,
        }
    }
}

/// 采样率兜底：0、负数、NaN 一律按 48 kHz 算。
fn sanitize_rate(rate: f64) -> f64 {
    if rate.is_finite() && rate > 0.0 { rate } else { FALLBACK_RATE }
}

/// 频率夹到 20 Hz..0.45×采样率；上限自己也抬到 20 Hz，`clamp` 才不会因为 lo > hi 而 panic。
fn clamp_freq(hz: f64, rate: f64) -> f64 {
    let hi = (MAX_HZ_RATIO * rate).max(MIN_HZ);
    if hz.is_finite() { hz.clamp(MIN_HZ, hi) } else { BASE_HZ[1].clamp(MIN_HZ, hi) }
}

/// 增益夹到 ±18 dB（非有限值当 0 dB）。
fn clamp_gain(db: f64) -> f64 {
    if db.is_finite() { db.clamp(-MAX_DB, MAX_DB) } else { 0.0 }
}

/// Morph 的频率倍数：`2^((morph − 50) / 50)`，即 0 → 0.5×、50 → 1×、100 → 2×。
pub fn morph_scale(morph: f64) -> f64 {
    let m = if morph.is_finite() { morph.clamp(0.0, 100.0) } else { MORPH_MID };
    2f64.powf((m - MORPH_MID) / MORPH_SPAN)
}

/// 当前 Morph 下三段的中心频率（Hz），还没按采样率夹取。
pub fn centers(morph: f64) -> [f64; 3] {
    let k = morph_scale(morph);
    [BASE_HZ[0] * k, BASE_HZ[1] * k, BASE_HZ[2] * k]
}

/// 一个二阶节的系数，已经按 `a0` 归一化。
#[derive(Clone, Copy, Debug, PartialEq)]
struct Coeffs {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
}

impl Default for Coeffs {
    /// 直通：`b0 = 1`，其余全是 0。
    fn default() -> Self {
        Coeffs { b0: 1.0, b1: 0.0, b2: 0.0, a1: 0.0, a2: 0.0 }
    }
}

impl Coeffs {
    /// RBJ cookbook 的三段系数：低架 / 峰值 / 高架。增益 0 dB 时三种都退化成直通。
    fn design(band: Band, rate: f64, hz: f64, db: f64) -> Self {
        let rate = sanitize_rate(rate);
        let f0 = clamp_freq(hz, rate);
        let w0 = TAU * f0 / rate;
        let (sw, cw) = w0.sin_cos();
        let alpha = sw / (2.0 * Q);
        // A：10^(dB/40)，中心频率 / 架顶处正好是 A²，也就是 ±gain dB。
        let a = 10f64.powf(clamp_gain(db) / 40.0);
        let (b0, b1, b2, a0, a1, a2) = match band {
            Band::Peaking => (
                1.0 + alpha * a,
                -2.0 * cw,
                1.0 - alpha * a,
                1.0 + alpha / a,
                -2.0 * cw,
                1.0 - alpha / a,
            ),
            Band::LowShelf => {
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
            Band::HighShelf => {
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
        };
        // `a0` 正常总在 1 附近；真出了怪值就退回直通，不写 NaN 进状态。
        if !a0.is_finite() || a0.abs() < f64::MIN_POSITIVE {
            return Coeffs::default();
        }
        Coeffs { b0: b0 / a0, b1: b1 / a0, b2: b2 / a0, a1: a1 / a0, a2: a2 / a0 }
    }

    /// 在 `hz` 处的幅度（线性，1 = 不动）：界面的两条频响曲线用它。
    fn magnitude(&self, rate: f64, hz: f64) -> f64 {
        let rate = sanitize_rate(rate);
        let w = TAU * hz.clamp(0.0, 0.5 * rate) / rate;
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

/// 三段串联在 `hz` 处的合成幅度（dB）。
///
/// 界面（`Spec::paint`）拿不到实时采样率，这里传 48 kHz：20 Hz..20 kHz 这一段里两种采样率的差别远小于
/// 一个像素。
pub fn response_db(low: f64, mid: f64, high: f64, morph: f64, hz: f64, rate: f64) -> f64 {
    let rate = sanitize_rate(rate);
    let f = centers(morph);
    let gains = [low, mid, high];
    let mut mag = 1.0;
    for i in 0..3 {
        mag *= Coeffs::design(Band::at(i), rate, f[i], gains[i]).magnitude(rate, hz);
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
    /// 换一段的系数。
    fn set(&mut self, band: Band, rate: f64, hz: f64, db: f64) {
        self.c = Coeffs::design(band, rate, hz, db);
    }

    /// 忘掉延迟：系数照旧。
    fn clear(&mut self) {
        self.z = [[0.0; 2]; 2];
    }

    /// 过一个样点；`ch` 是 0（左）或 1（右）。
    ///
    /// 状态更新写成先乘后减（不用 `mul_add`）：0 dB 的那一段系数正好是 `b1 == a1`、`b2 == a2`，两个乘积
    /// 逐位相同，相减正好是 0，于是「三段全 0 dB」时整条链是逐样点直通、一个 ulp 都不差。
    fn step(&mut self, ch: usize, x: f64) -> f64 {
        let Coeffs { b0, b1, b2, a1, a2 } = self.c;
        // `ch & 1` 只会是 0 / 1，索引不可能越界，所以这里不用检查也不会 panic。
        let z = &mut self.z[ch & 1];
        let y = b0 * x + z[0];
        // 极端参数把状态推到 inf / NaN 时：这一样点退回干声、状态清零，坏值不往下传染。
        if !y.is_finite() {
            *z = [0.0; 2];
            return x;
        }
        z[0] = b1 * x - a1 * y + z[1];
        z[1] = b2 * x - a2 * y;
        if !(z[0].is_finite() && z[1].is_finite()) {
            *z = [0.0; 2];
        }
        y
    }
}

/// 三段可变形 EQ：左右各三个串联的二阶节，最后和干声按 Mix 混合。
#[derive(Clone, Copy, Debug)]
pub struct MorphEq {
    rate: f64,
    stages: [Stage; 3],
}

impl Default for MorphEq {
    fn default() -> Self {
        MorphEq::new(FALLBACK_RATE)
    }
}

impl MorphEq {
    /// 按 `rate` 建一个三段全直的实例（0 dB、Morph = 50）。
    pub fn new(rate: f64) -> Self {
        let mut eq = MorphEq { rate: FALLBACK_RATE, stages: [Stage::default(); 3] };
        eq.set_sample_rate(rate);
        eq
    }

    /// 当前用的采样率（兜底之后的）。
    pub fn rate(&self) -> f64 {
        self.rate
    }

    /// 换采样率：系数按新采样率重算、状态清空。0 或非有限值退回 48 kHz。
    pub fn set_sample_rate(&mut self, rate: f64) {
        self.rate = sanitize_rate(rate);
        let rate = self.rate;
        for (i, st) in self.stages.iter_mut().enumerate() {
            st.set(Band::at(i), rate, BASE_HZ[i], 0.0);
            st.clear();
        }
    }

    /// 忘掉滤波器里的残留（一首歌从头开始的时候），系数照旧。
    pub fn reset(&mut self) {
        for st in &mut self.stages {
            st.clear();
        }
    }

    /// 处理一整块立体声：`low` / `mid` / `high` 是三段的增益（dB，夹 ±18），`morph` 是 0..100 的推移量，
    /// `mix` 是 0..1 的干湿比（1 = 全湿）。左右长度不同时只处理较短的那个长度。
    pub fn process(
        &mut self,
        left: &mut [f32],
        right: &mut [f32],
        low: f64,
        mid: f64,
        high: f64,
        morph: f64,
        mix: f64,
    ) {
        let n = left.len().min(right.len());
        if n == 0 {
            return;
        }
        let rate = self.rate;
        let f = centers(morph);
        let gains = [low, mid, high];
        // 每块开头重算一次系数（Morph 挪了频率，参数没变也照算，块内不动）。
        for (i, st) in self.stages.iter_mut().enumerate() {
            st.set(Band::at(i), rate, f[i], gains[i]);
        }
        let mix = if mix.is_finite() { mix.clamp(0.0, 1.0) } else { 1.0 };
        let dry = 1.0 - mix;
        for i in 0..n {
            let (xl, xr) = (f64::from(left[i]), f64::from(right[i]));
            let (mut l, mut r) = (xl, xr);
            for st in &mut self.stages {
                l = st.step(0, l);
                r = st.step(1, r);
            }
            let out_l = (l * mix + xl * dry) as f32;
            let out_r = (r * mix + xr * dry) as f32;
            // 混合后超出 f32 时也退回干声（`as f32` 溢出会变成 inf）。
            if out_l.is_finite() {
                left[i] = out_l;
            }
            if out_r.is_finite() {
                right[i] = out_r;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 测试用的采样率与整块长度（0.5 s）；前 0.1 s 当作滤波器的过渡不算。
    const RATE: f64 = 48_000.0;
    const FRAMES: usize = 24_000;
    const SKIP: usize = 4_800;

    /// 单频正弦（幅度 0.5）。
    fn sine(hz: f64, frames: usize) -> Vec<f32> {
        (0..frames).map(|i| (TAU * hz * i as f64 / RATE).sin() as f32).collect()
    }

    fn rms(x: &[f32]) -> f64 {
        if x.is_empty() {
            return 0.0;
        }
        (x.iter().map(|v| f64::from(*v) * f64::from(*v)).sum::<f64>() / x.len() as f64).sqrt()
    }

    fn db(x: f64) -> f64 {
        20.0 * x.max(1e-30).log10()
    }

    /// 用给定参数跑一段单频正弦，返回输出相对输入的 dB。
    ///
    /// 测量窗口从第 4800 个样点起：4800 与剩下的 19200 个样点对测试用到的每个频率（40 Hz..20 kHz）都是整
    /// 周期，RMS 只在这时与相位无关，不会把相移误算成幅度变化。顺带确认左右声道走的是同一套系数。
    fn gain_db(low: f64, mid: f64, high: f64, morph: f64, hz: f64) -> f64 {
        let input = sine(hz, FRAMES);
        let mut left = input.clone();
        let mut right = input.clone();
        let mut eq = MorphEq::new(RATE);
        eq.process(&mut left, &mut right, low, mid, high, morph, 1.0);
        assert_eq!(left, right, "左右声道应该得到同样的结果");
        db(rms(&left[SKIP..])) - db(rms(&input[SKIP..]))
    }

    /// 三段全 0、Morph = 50（原位置）时整条链就是直通：逐样点相同，几个频率上的增益也是 0 dB。
    ///
    /// 0 dB 的 RBJ 三段系数本身就化简成 `b0 = 1`、`b1 = a1`、`b2 = a2`，所以这里能断言逐位相等；采样率给 0
    /// 也照样直通（退回 48 kHz）。
    #[test]
    fn all_zero_at_the_middle_passes_the_signal_through() {
        let mut left: Vec<f32> = (0..1_024).map(|i| i as f32 * 0.001 - 0.5).collect();
        let mut right: Vec<f32> = (0..1_024).map(|i| 0.5 - i as f32 * 0.000_7).collect();
        let (dry_left, dry_right) = (left.clone(), right.clone());
        let mut eq = MorphEq::new(RATE);
        eq.process(&mut left, &mut right, 0.0, 0.0, 0.0, 50.0, 1.0);
        assert_eq!(left, dry_left, "Morph = 50、三段 0 dB 时左声道应该完全直通");
        assert_eq!(right, dry_right, "Morph = 50、三段 0 dB 时右声道应该完全直通");

        for hz in [40.0, 120.0, 1_000.0, 6_000.0, 16_000.0] {
            let g = gain_db(0.0, 0.0, 0.0, 50.0, hz);
            assert!(g.abs() < 1e-6, "{hz} Hz 应直通，量到 {g:+.6} dB");
        }

        // 采样率 0：退回 48 kHz，还是直通。
        let mut eq = MorphEq::new(0.0);
        assert_eq!(eq.rate(), FALLBACK_RATE);
        let mut l = [0.25f32; 64];
        let mut r = [-0.25f32; 64];
        eq.process(&mut l, &mut r, 0.0, 0.0, 0.0, 50.0, 1.0);
        assert!(l.iter().all(|v| (*v - 0.25).abs() < 1e-9), "采样率 0 时也该直通");
        assert!(r.iter().all(|v| (*v + 0.25).abs() < 1e-9), "采样率 0 时也该直通");
    }

    /// low 提升 +12 dB（Morph = 50）：120 Hz 是低搁架的中点，拿到一半约 +6 dB；更低的频率拿到几乎全部，
    /// 高处的频段不受影响。反方向 -12 dB 在 120 Hz 上压掉一半。
    #[test]
    fn the_low_shelf_lifts_around_120_hz() {
        let corner = gain_db(12.0, 0.0, 0.0, 50.0, 120.0);
        assert!((corner - 6.0).abs() < 0.6, "120 Hz 是低架中点，应约 +6 dB，量到 {corner:+.2} dB");

        let deep = gain_db(12.0, 0.0, 0.0, 50.0, 40.0);
        assert!(deep > 11.5, "40 Hz 应拿到几乎全部 +12 dB，量到 {deep:+.2} dB");

        let far = gain_db(12.0, 0.0, 0.0, 50.0, 10_000.0);
        assert!(far.abs() < 0.1, "10 kHz 不该被 low 抬起，量到 {far:+.2} dB");

        let cut = gain_db(-12.0, 0.0, 0.0, 50.0, 120.0);
        assert!((cut + 6.0).abs() < 0.6, "120 Hz 上应约 -6 dB，量到 {cut:+.2} dB");
    }

    /// Morph 把三段的中心频率整体推走：Morph = 100 时低频作用点从 120 Hz 上移到 240 Hz（240 Hz 上从几乎
    /// 不动变成 +6 dB），而架顶那一段（40 Hz）基本不变；Morph = 0 反过来把作用点压到 60 Hz。
    #[test]
    fn morph_moves_the_low_band_up_and_down() {
        // Morph = 50：240 Hz 已经在低架上面，几乎不动。
        let base = gain_db(12.0, 0.0, 0.0, 50.0, 240.0);
        assert!(base.abs() < 0.5, "240 Hz 在 120 Hz 的低架上面，应约 0 dB，量到 {base:+.2} dB");

        // Morph = 100：整段推到 2×，240 Hz 成了新的转折点，拿到一半 +6 dB。
        let up = gain_db(12.0, 0.0, 0.0, 100.0, 240.0);
        assert!((up - 6.0).abs() < 0.6, "Morph = 100 时 240 Hz 是新转折点，应约 +6 dB，量到 {up:+.2} dB");
        assert!(up - base > 5.0, "低频作用点应该上移：240 Hz 上 {base:+.2} → {up:+.2} dB");

        // 架顶没变：40 Hz 上两种 Morph 拿到的提升几乎一样（挪的只是转折点）。
        let deep_base = gain_db(12.0, 0.0, 0.0, 50.0, 40.0);
        let deep_up = gain_db(12.0, 0.0, 0.0, 100.0, 40.0);
        assert!(
            (deep_base - deep_up).abs() < 0.5,
            "40 Hz 的架顶不该被移动，量到 {deep_base:+.2} / {deep_up:+.2} dB"
        );

        // 反方向：Morph = 0 把 120 Hz 的转折点压到 60 Hz，于是 60 Hz 上是 +6 dB、120 Hz 上几乎不动。
        let down = gain_db(12.0, 0.0, 0.0, 0.0, 60.0);
        assert!((down - 6.0).abs() < 0.6, "Morph = 0 时 60 Hz 是新转折点，应约 +6 dB，量到 {down:+.2} dB");
        let above = gain_db(12.0, 0.0, 0.0, 0.0, 120.0);
        assert!(above.abs() < 0.5, "Morph = 0 时 120 Hz 已在低架上面，应约 0 dB，量到 {above:+.2} dB");
    }
}
