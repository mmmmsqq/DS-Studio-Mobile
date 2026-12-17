//! DS Parametric EQ 的 DSP：八个固定中心频率的 peaking biquad 串起来，再加输出增益、干湿与 Dyn。
//!
//! 八个频段的中心频率在 [`CENTERS`] 里定死（63 Hz 到 8 kHz，一个倍频程一格），界面上画节点也用这一张表；
//! 每段的增益是独立参数（0.1 dB 一格，±18 dB），Q 由 `q` 参数统一给八段（0.30..8.00）。信号流：左右
//! 声道各自依次过 band1 → band8 八个 peaking，再和干声按 mix 混合（mix = 0 时原样放行），最后乘输出增益。
//! 每个声道各有一套状态（转置直接 II 型的 z1 / z2），左右完全独立，声像不会被拧动。
//!
//! 动态（Dyn > 0）：输入包络（左右取大，起音 5 ms、释放 80 ms）归一化到 0..1 之后，把八段的增益一起乘上
//! `1 + dyn/100 × 包络`——输入越响、增益越大（提升更突出、衰减也更深），最多到原增益的两倍。系数只在增益
//! 变化超过 0.1 dB（或 Q 换了）时才重算：包络平稳时不会每个样点都跑一遍三角函数，也不会因系数逐样点
//! 跳变而咝咝响。
//!
//! 系数就是 RBJ 的 peaking EQ：`A = 10^(dB/40)`、`w0 = 2π·f0/fs`、`alpha = sin(w0) / (2Q)`，
//! `b = [1 + alpha·A, -2cos(w0), 1 - alpha·A]`、`a = [1 + alpha/A, -2cos(w0), 1 - alpha/A]`，两端都除以 `a0`。
//! 界面上的频响曲线用的也是这一份系数（[`response_db`] / [`band_db`]），画出来的和听到的是同一条。
//!
//! 内部一律 f64，进出是 f32；实时线程里不分配、不 unwrap、不 panic。增益夹在 ±18 dB、Q 夹在 0.30..8.00，
//! 采样率拿不到（0 或非有限值）时退回 48 kHz。

/// 频段数：界面上一共画八个节点。
pub const BANDS: usize = 8;

/// 八个频段的中心频率（Hz）：一个倍频程一格。参数里没有每段的频率，节点和滤波器都按这张表。
pub const CENTERS: [f64; BANDS] = [63.0, 125.0, 250.0, 500.0, 1_000.0, 2_000.0, 4_000.0, 8_000.0];

/// 参数下标，顺序同 `SETTINGS`：八个频段的增益占 0..8，后面是选中段、Q、Dyn、输出与干湿。
pub const GAIN_0: usize = 0;
pub const BAND_PARAM: usize = 8;
pub const Q_PARAM: usize = 9;
pub const DYN_PARAM: usize = 10;
pub const OUTPUT_PARAM: usize = 11;
pub const MIX_PARAM: usize = 12;

/// 参数总数。
pub const PARAMS: usize = 13;

/// 增益的上下限（dB）：参数存成 0.1 dB 整数（±180 = ±18 dB），DSP 里再夹一次。
pub const MAX_DB: f64 = 18.0;

/// Q 的上下限。
pub const MIN_Q: f64 = 0.30;
pub const MAX_Q: f64 = 8.00;

/// 采样率缺失时用的值。
const FALLBACK_RATE: f64 = 48_000.0;

/// 界面画曲线时按这个采样率算（拿不到实时采样率，20 Hz..20 kHz 里差别远小于一个像素）。
const UI_RATE: f64 = FALLBACK_RATE;

/// Dyn 的包络：起音 / 释放（毫秒）。
pub const ATTACK_MS: f64 = 5.0;
pub const RELEASE_MS: f64 = 80.0;

/// 包络吃满（归一化到 1）对应的线性幅度：输入峰值到 1.0（0 dBFS）时 Dyn 用足。
const ENV_FULL: f64 = 1.0;

/// 系数重算的门槛（dB）：Dyn 让增益慢慢动时，没必要每个样点都跑三角函数。
const RETUNE_DB: f64 = 0.1;

/// dB 转线性增益。
fn db_to_gain(db: f64) -> f64 {
    10f64.powf(db / 20.0)
}

/// 一阶指数平滑的系数：时间常数 `ms` 毫秒、采样率 `rate` 时，每个样点把差值吃掉
/// `1 - exp(-1 / (ms * 0.001 * rate))` 这么多。
fn one_pole(ms: f64, rate: f64) -> f64 {
    let tau = (ms * 0.001 * rate).max(1.0);
    1.0 - (-1.0 / tau).exp()
}

/// 参数里的 Q：存的是百分之一（30 = 0.30、800 = 8.00），夹一下再换成人用的 Q。
fn q_of(v: i32) -> f64 {
    f64::from(v).clamp(MIN_Q * 100.0, MAX_Q * 100.0) / 100.0
}

/// 参数里的增益：存的是 0.1 dB，夹到 ±18 dB。
fn db_of(v: i32) -> f64 {
    f64::from(v.clamp(-180, 180)) / 10.0
}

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
        let q = if q.is_finite() && q > 0.0 { q.clamp(MIN_Q, MAX_Q) } else { 1.0 };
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

/// 单个频段在 `hz` 处的幅度（dB）：界面画每段的淡色钟形用它。
pub fn band_db(index: usize, gain_db: f64, q: f64, hz: f64) -> f64 {
    let Some(&centre) = CENTERS.get(index) else { return 0.0 };
    let c = Coeffs::peaking(UI_RATE, centre, q, gain_db);
    20.0 * c.magnitude(UI_RATE, hz).max(1e-12).log10()
}

/// 八个频段串起来在 `hz` 处的合成幅度（dB）。
///
/// 界面（`Spec::paint`）拿不到实时采样率，这里固定按 48 kHz 算；20 Hz..20 kHz 这一段里两种采样率的差别远
/// 小于一个像素。`gains` 比八个短时缺的按 0 dB 算。
pub fn response_db(gains: &[f64], q: f64, hz: f64) -> f64 {
    let mut mag = 1.0;
    for (i, &centre) in CENTERS.iter().enumerate() {
        let db = gains.get(i).copied().unwrap_or(0.0);
        mag *= Coeffs::peaking(UI_RATE, centre, q, db).magnitude(UI_RATE, hz);
    }
    20.0 * mag.max(1e-12).log10()
}

/// 一段：系数 + 左右两个声道各一对延迟（转置直接 II 型），外加系数对应的频率 / 增益 / Q。
#[derive(Clone, Copy, Debug)]
struct Stage {
    c: Coeffs,
    /// 当前系数对应的中心频率（Hz）、增益（dB）与 Q：变了才重算。
    hz: f64,
    q: f64,
    db: f64,
    z: [[f64; 2]; 2],
}

impl Default for Stage {
    fn default() -> Self {
        Stage { c: Coeffs::default(), hz: 0.0, q: 0.0, db: -999.0, z: [[0.0; 2]; 2] }
    }
}

impl Stage {
    /// 换一段的系数（Q / 增益变了；中心频率是固定的，也一起传进来）。
    fn tune(&mut self, rate: f64, hz: f64, q: f64, db: f64) {
        self.hz = hz;
        self.q = q;
        self.db = db;
        self.c = Coeffs::peaking(rate, hz, q, db);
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

/// 八段动态参数 EQ：左右各八个串联的 peaking biquad，加上包络驱动的增益放大、输出增益与干湿。
#[derive(Clone, Copy, Debug)]
pub struct ParaEq {
    rate: f64,
    stages: [Stage; BANDS],
    /// 输入包络（线性幅度，左右取大）。
    env: f64,
}

impl Default for ParaEq {
    fn default() -> Self {
        ParaEq::new(FALLBACK_RATE)
    }
}

impl ParaEq {
    /// 按 `rate` 建一个八段全直的实例（增益 0 dB、Q 1.00、Dyn / Output 0、Mix 100 %）。
    pub fn new(rate: f64) -> Self {
        let mut s = ParaEq { rate: FALLBACK_RATE, stages: [Stage::default(); BANDS], env: 0.0 };
        s.set_sample_rate(rate);
        s
    }

    /// 换采样率：重算系数、清状态。0 或非有限值退回 48 kHz。
    pub fn set_sample_rate(&mut self, rate: f64) {
        self.rate = if rate.is_finite() && rate > 0.0 { rate } else { FALLBACK_RATE };
        let rate = self.rate;
        for st in &mut self.stages {
            // 还没调过音（`hz` 为 0）的段留到第一次 `process` 再算。
            if st.hz > 0.0 {
                let (hz, q, db) = (st.hz, st.q, st.db);
                st.tune(rate, hz, q, db);
            }
            st.clear();
        }
        self.env = 0.0;
    }

    /// 忘掉状态（一首歌的开头），系数照旧。
    pub fn reset(&mut self) {
        for st in &mut self.stages {
            st.clear();
        }
        self.env = 0.0;
    }

    /// 处理一整块：`params` 是十三个参数，顺序同 [`GAIN_0`]..[`MIX_PARAM`]。左右等长地处理。
    pub fn process(&mut self, left: &mut [f32], right: &mut [f32], params: &[i32; PARAMS]) {
        let rate = self.rate;
        let n = left.len().min(right.len());
        // 包络的起音 / 释放：响起来跟得快（5 ms），落下去慢（80 ms）。
        let atk = one_pole(ATTACK_MS, rate);
        let rel = one_pole(RELEASE_MS, rate);
        // 动态量：0 时八段的增益就是参数本身，100 时最多放大到两倍。
        let dyn_amt = f64::from(params[DYN_PARAM].clamp(0, 100)) / 100.0;
        // 输出增益按 0.1 dB 存（±120 = ±12 dB），DSP 里夹到 ±18 dB 再换线性。
        let out = db_to_gain((f64::from(params[OUTPUT_PARAM].clamp(-120, 120)) / 10.0).clamp(-MAX_DB, MAX_DB));
        let mix = f64::from(params[MIX_PARAM].clamp(0, 100)) / 100.0;
        let dry = 1.0 - mix;
        let q = q_of(params[Q_PARAM]);
        let base: [f64; BANDS] = std::array::from_fn(|k| db_of(params[GAIN_0 + k]));

        for i in 0..n {
            let xl = f64::from(left[i]);
            let xr = f64::from(right[i]);
            // 包络跟随：新的峰一到就按起音顶上去，没有峰时按释放指数回落。
            let peak = xl.abs().max(xr.abs());
            let coef = if peak > self.env { atk } else { rel };
            self.env += (peak - self.env) * coef;
            // 归一化到 0..1：越响，八段的增益被放大得越多。
            let scale = 1.0 + dyn_amt * (self.env / ENV_FULL).clamp(0.0, 1.0);

            let mut l = xl;
            let mut r = xr;
            for (k, st) in self.stages.iter_mut().enumerate() {
                let db = (base[k] * scale).clamp(-MAX_DB, MAX_DB);
                // Q 换了、或增益动了 0.1 dB 以上才重算系数（中心频率是常量，不用比）。
                if st.q != q || (st.db - db).abs() > RETUNE_DB {
                    st.tune(rate, CENTERS[k], q, db);
                }
                l = st.step(0, l);
                r = st.step(1, r);
            }
            // 干湿 + 输出增益。
            left[i] = ((dry * xl + mix * l) * out) as f32;
            right[i] = ((dry * xr + mix * r) * out) as f32;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f64 = 48_000.0;
    /// 1 秒；前 3/4 秒是滤波器的过渡，量后面 1/4 秒（12000 个样点对 100 Hz / 1 kHz 都是整周期）。
    const N: usize = 48_000;
    const SKIP: usize = 36_000;

    /// 一段正弦，左右相同。
    fn sine(hz: f64, amp: f64) -> (Vec<f32>, Vec<f32>) {
        let x: Vec<f32> = (0..N)
            .map(|i| (amp * (std::f64::consts::TAU * hz * i as f64 / RATE).sin()) as f32)
            .collect();
        (x.clone(), x)
    }

    fn rms(x: &[f32]) -> f64 {
        if x.is_empty() {
            return 0.0;
        }
        (x.iter().map(|&v| f64::from(v) * f64::from(v)).sum::<f64>() / x.len() as f64).sqrt()
    }

    /// 八段全 0 dB、Q 1.00、Dyn / Output 0、Mix 100 %、选中第 1 段。
    fn flat() -> [i32; PARAMS] {
        let mut p = [0; PARAMS];
        p[BAND_PARAM] = 1;
        p[Q_PARAM] = 100;
        p[MIX_PARAM] = 100;
        p
    }

    /// 跑一遍，返回稳态段（后 1/4）的增益（dB）。
    fn gain_db(params: [i32; PARAMS], hz: f64, amp: f64) -> f64 {
        let (mut l, mut r) = sine(hz, amp);
        let dry = rms(&l[SKIP..]);
        let mut eq = ParaEq::new(RATE);
        eq.process(&mut l, &mut r, &params);
        20.0 * (rms(&l[SKIP..]).max(1e-12) / dry.max(1e-12)).log10()
    }

    /// 八段全 0 dB：逐样点直通；采样率给 0 也照样直通（退回 48 kHz）。
    #[test]
    fn all_zero_settings_pass_the_signal_through() {
        let p = flat();
        for hz in [100.0, 1_000.0, 6_000.0] {
            let g = gain_db(p, hz, 0.5);
            assert!(g.abs() < 0.01, "{hz} Hz 应直通，量到 {g:+.4} dB");
        }

        // 采样率 0：退回 48 kHz，还是直通。
        let mut eq = ParaEq::new(0.0);
        assert_eq!(eq.rate, FALLBACK_RATE);
        let mut l = [0.5f32; 16];
        let mut r = [0.5f32; 16];
        eq.process(&mut l, &mut r, &p);
        for i in 0..16 {
            assert!((l[i] - 0.5).abs() < 1e-4, "左声道第 {i} 个样点变了：{}", l[i]);
            assert!((r[i] - 0.5).abs() < 1e-4, "右声道第 {i} 个样点变了：{}", r[i]);
        }
    }

    /// 第 5 段（1 kHz）+6 dB：1 kHz 处约 +6 dB，100 Hz 上几乎不动；变成 −6 dB 反过来。
    #[test]
    fn a_mid_boost_shows_up_at_one_kilohertz() {
        let mut boost = flat();
        boost[4] = 60;
        let g = gain_db(boost, 1_000.0, 0.5);
        assert!((g - 6.0).abs() < 0.2, "1 kHz 应约 +6 dB，量到 {g:+.3}");
        let far = gain_db(boost, 100.0, 0.5);
        assert!(far.abs() < 0.2, "100 Hz 不该被 1 kHz 段抬起，量到 {far:+.3}");

        let mut cut = flat();
        cut[4] = -60;
        let g = gain_db(cut, 1_000.0, 0.5);
        assert!((g + 6.0).abs() < 0.2, "1 kHz 应约 -6 dB，量到 {g:+.3}");
    }

    /// 八个频段各自都能动：把 63 Hz 段抬 +12 dB，63 Hz 会跟着起来，8 kHz 段不受影响。
    #[test]
    fn every_band_has_its_own_gain() {
        let mut p = flat();
        p[0] = 120;
        let low = gain_db(p, 63.0, 0.4);
        assert!(low > 9.0, "63 Hz 段该抬起 63 Hz，量到 {low:+.2}");
        let high = gain_db(p, 8_000.0, 0.4);
        assert!(high.abs() < 0.5, "8 kHz 不该被 63 Hz 段抬起，量到 {high:+.2}");
    }

    /// Q 越窄，钟形越瘦：1 kHz +12 dB，Q = 0.40 时 2 kHz 还有明显提升，Q = 8.00 时几乎没有。
    #[test]
    fn q_controls_the_width_of_the_bell() {
        let mut wide = flat();
        wide[4] = 120;
        wide[Q_PARAM] = 40;
        let mut narrow = flat();
        narrow[4] = 120;
        narrow[Q_PARAM] = 800;
        let (a, b) = (gain_db(wide, 2_000.0, 0.4), gain_db(narrow, 2_000.0, 0.4));
        assert!(b + 2.0 < a, "窄 Q 在 2 kHz 该比宽 Q 少抬 2 dB 以上：Q0.4 {a:+.2} / Q8 {b:+.2}");
    }

    /// Dyn 让响的段增益更大：1 kHz +12 dB、Dyn 100 时，响的段被推到接近 +18 dB，轻的段基本还是 +12 dB；
    /// Dyn = 0 时两段一样。
    #[test]
    fn dyn_makes_a_loud_pass_boost_more() {
        let mut dynamic = flat();
        dynamic[4] = 120;
        dynamic[DYN_PARAM] = 100;
        let loud = gain_db(dynamic, 1_000.0, 0.9);
        let quiet = gain_db(dynamic, 1_000.0, 0.02);
        assert!(loud > quiet + 3.0, "响的段应被 Dyn 推得更高：{loud:+.2} dB vs {quiet:+.2} dB");
        assert!(quiet > 11.0, "轻的段应还是约 +12 dB，量到 {quiet:+.2}");

        // Dyn = 0：增益跟输入电平无关，两段都是 +12 dB。
        dynamic[DYN_PARAM] = 0;
        let (a, b) = (gain_db(dynamic, 1_000.0, 0.9), gain_db(dynamic, 1_000.0, 0.02));
        assert!((a - b).abs() < 0.05, "Dyn = 0 时不该跟输入电平有关：{a:+.2} / {b:+.2}");
        assert!((a - 12.0).abs() < 0.2, "第 5 段 +12 dB 应量到约 +12 dB，量到 {a:+.2}");
    }

    /// 输出增益与干湿：Output +6 dB 整条曲线抬 6 dB；Mix 0 时听到的是原声。
    #[test]
    fn output_and_mix_work_at_the_end() {
        let mut p = flat();
        p[OUTPUT_PARAM] = 60;
        let g = gain_db(p, 1_000.0, 0.5);
        assert!((g - 6.0).abs() < 0.05, "Output +6 dB 应量到 +6 dB，量到 {g:+.3}");

        let mut band = flat();
        band[4] = 120;
        band[MIX_PARAM] = 0;
        let g = gain_db(band, 1_000.0, 0.5);
        assert!(g.abs() < 0.01, "Mix 0 应是原声，量到 {g:+.3}");
    }

    /// 界面的频响函数和真跑出来的增益一致（同一套 RBJ 系数）：第 5 段 +6 dB，1 kHz 的曲线约 +6 dB。
    #[test]
    fn the_drawn_curve_matches_the_sound() {
        let mut gains = [0.0f64; BANDS];
        gains[4] = 6.0;
        let at_1k = response_db(&gains, 1.0, 1_000.0);
        assert!((at_1k - 6.0).abs() < 0.05, "曲线在 1 kHz 应约 +6 dB，量到 {at_1k:+.3}");
        let single = band_db(4, 6.0, 1.0, 1_000.0);
        assert!((single - 6.0).abs() < 0.05, "单段曲线在 1 kHz 应约 +6 dB，量到 {single:+.3}");
        // 别的频段是平的。
        assert!(band_db(0, 0.0, 1.0, 63.0).abs() < 1e-6);
    }
}
