//! DS Biquad 的 DSP：一个 RBJ Audio EQ Cookbook 二阶节，左右声道各一套状态。
//!
//! 五种模式都是同一份 RBJ 公式算出来的系数（顺序就是界面 Type 档位 LP / HP / BP / PEAK / NOTCH）：
//!
//! - LP / HP：低通 / 高通，单个 biquad 就是 12 dB/oct，Q = 1/√2 时 1 kHz 处正好 -3 dB；
//! - BP：带通（0 dB 峰值那种，`b = (alpha, 0, -alpha)`）；
//! - PEAK：峰值钟形，中心频率按 Gain 抬 / 压，Q 决定钟的宽窄，其余模式不看 Gain；
//! - NOTCH：在中心频率挖一个坑。
//!
//! 结构是 DF-II 转置（`z1` / `z2` 两个状态），左右声道各一套，处理起来一个乘加链，数值上也最稳。
//! 系数在每块开头按参数重算一次，参数没变（和上一块记下的那组完全相同）就跳过，块内系数不变。
//!
//! 内部全 f64、进出都是 f32；实时路径不分配内存，没有 `unsafe`，也没有 `unwrap` / `panic`。
//! 夹取：频率 20 Hz..min(20 kHz, 0.45 × 采样率)，Q 0.1..10，增益 ±24 dB；采样率是 0 / 负数 / NaN 时
//! 退回 48 kHz。极端参数把状态推成 inf / NaN 时就地清掉，坏值不会一直传染下去。

use std::f64::consts::TAU;

/// 五种模式的下标，顺序同界面上的 Type 档位。
const LP: i32 = 0;
const HP: i32 = 1;
const BP: i32 = 2;
const PEAK: i32 = 3;
const NOTCH: i32 = 4;

/// 采样率兜底：宿主给了 0、负数或者 NaN 时按它算。
const FALLBACK_RATE: f64 = 48_000.0;

/// 频率的硬上下限（Hz）：面板上画的是 20 Hz..20 kHz，DSP 也夹在这里。
const MIN_HZ: f64 = 20.0;
const MAX_HZ: f64 = 20_000.0;

/// 频率上的默认值（参数不是有限数时用它）。
const DEFAULT_HZ: f64 = 1000.0;

/// 频率上限占采样率的比例：留出 10 % 给奈奎斯特，免得双线性变换在高端翘起来。
const MAX_HZ_RATIO: f64 = 0.45;

/// Q 的上下限，以及参数不是有限数时的兜底（1/√2，Butterworth）。
const MIN_Q: f64 = 0.1;
const MAX_Q: f64 = 10.0;
const BUTTERWORTH_Q: f64 = 0.707_106_78;

/// 增益的上下限（dB），同上。
const MAX_GAIN_DB: f64 = 24.0;

/// 已经除过 `a0` 的一组系数（`a1` / `a2` 是分母的 a1 / a2）。
#[derive(Clone, Copy, Debug)]
struct Coefs {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
}

impl Coefs {
    /// 直通：b0 = 1，其余全 0。
    const DRY: Coefs = Coefs { b0: 1.0, b1: 0.0, b2: 0.0, a1: 0.0, a2: 0.0 };
}

/// 采样率兜底。
fn sanitize_rate(rate: f64) -> f64 {
    if rate.is_finite() && rate > 0.0 { rate } else { FALLBACK_RATE }
}

/// 频率夹到 20 Hz..min(20 kHz, 0.45 × 采样率)。
///
/// `clamp` 在 lo > hi 时会 panic，所以上限自己也抬到 20 Hz —— 只有采样率低到 45 Hz 以下时两者才不一样。
fn clamp_freq(hz: f64, rate: f64) -> f64 {
    let hi = (MAX_HZ_RATIO * rate).min(MAX_HZ).max(MIN_HZ);
    if hz.is_finite() { hz.clamp(MIN_HZ, hi) } else { DEFAULT_HZ.clamp(MIN_HZ, hi) }
}

/// Q 夹到 0.1..10。
fn clamp_q(q: f64) -> f64 {
    if q.is_finite() { q.clamp(MIN_Q, MAX_Q) } else { BUTTERWORTH_Q }
}

/// 增益夹到 ±24 dB。
fn clamp_gain(db: f64) -> f64 {
    if db.is_finite() { db.clamp(-MAX_GAIN_DB, MAX_GAIN_DB) } else { 0.0 }
}

/// RBJ Audio EQ Cookbook 的系数（已归一化）。`kind` 不在 0..4 时按 NOTCH 处理。
fn coefs(kind: i32, freq: f64, q: f64, gain_db: f64, rate: f64) -> Coefs {
    let w0 = TAU * freq / rate;
    let (sn, cs) = w0.sin_cos();
    let alpha = sn / (2.0 * q.max(MIN_Q));
    // PEAK 的 A：10^(gain/40)，中心频率处的幅度是 A²，也就是 +gain dB。
    let a = 10f64.powf(gain_db / 40.0);
    let (b0, b1, b2, a0, a1, a2) = match kind.clamp(LP, NOTCH) {
        LP => {
            let k = 1.0 - cs;
            (0.5 * k, k, 0.5 * k, 1.0 + alpha, -2.0 * cs, 1.0 - alpha)
        }
        HP => {
            let k = 1.0 + cs;
            (0.5 * k, -k, 0.5 * k, 1.0 + alpha, -2.0 * cs, 1.0 - alpha)
        }
        BP => (alpha, 0.0, -alpha, 1.0 + alpha, -2.0 * cs, 1.0 - alpha),
        PEAK => (
            1.0 + alpha * a,
            -2.0 * cs,
            1.0 - alpha * a,
            1.0 + alpha / a,
            -2.0 * cs,
            1.0 - alpha / a,
        ),
        _ => (1.0, -2.0 * cs, 1.0, 1.0 + alpha, -2.0 * cs, 1.0 - alpha),
    };
    // a0 理论上永远是非零的（1 ± alpha / a 在夹取过的 Q 与增益下 ≥ 0 且不会同时为 0），保险起见还是判一下。
    let inv = if a0.abs() > 1e-12 { 1.0 / a0 } else { 1.0 };
    Coefs { b0: b0 * inv, b1: b1 * inv, b2: b2 * inv, a1: a1 * inv, a2: a2 * inv }
}

/// 一个 RBJ 二阶节，左右声道各一套 DF-II 转置状态。
#[derive(Clone, Copy, Debug)]
pub struct Biquad {
    rate: f64,
    /// 当前的系数。
    c: Coefs,
    /// 左右各一套状态（z1, z2）。
    z: [[f64; 2]; 2],
    /// 上一次算系数用的参数（模式、频率、Q、增益）：一样就跳过重算。
    last: Option<(i32, f64, f64, f64)>,
}

impl Biquad {
    /// 按采样率建一个直通状态的二阶节（系数等第一次 `process` 再算）。
    pub fn new(rate: f64) -> Self {
        let mut bq = Self {
            rate: sanitize_rate(rate),
            c: Coefs::DRY,
            z: [[0.0; 2]; 2],
            last: None,
        };
        bq.set_sample_rate(rate);
        bq
    }

    /// 换采样率：状态清空，系数作废（下一块按新采样率重算）。
    pub fn set_sample_rate(&mut self, rate: f64) {
        self.rate = sanitize_rate(rate);
        self.last = None;
        self.reset();
    }

    /// 忘掉滤波器里的残留（一首歌从头开始的时候）。系数留着，下一块照用。
    pub fn reset(&mut self) {
        self.z = [[0.0; 2]; 2];
    }

    /// 处理一块立体声：`kind` 是模式下标（0..4），`freq_hz` / `q` / `gain_db` 是参数，`mix` 是干湿比
    ///（0..1，1 = 全湿）。两个声道长度不同时只处理较短的那个长度。
    pub fn process(
        &mut self,
        left: &mut [f32],
        right: &mut [f32],
        kind: i32,
        freq_hz: f64,
        q: f64,
        gain_db: f64,
        mix: f64,
    ) {
        let n = left.len().min(right.len());
        if n == 0 {
            return;
        }
        let kind = kind.clamp(LP, NOTCH);
        let freq = clamp_freq(freq_hz, self.rate);
        let q = clamp_q(q);
        let gain = clamp_gain(gain_db);
        // 每块开头重算一次系数：参数和上一块一样就跳过。
        let key = (kind, freq, q, gain);
        if self.last != Some(key) {
            self.c = coefs(kind, freq, q, gain, self.rate);
            self.last = Some(key);
        }
        // mix 与干声线性混合：0 = 直通，1 = 全湿。
        let mix = if mix.is_finite() { mix.clamp(0.0, 1.0) } else { 1.0 };
        let dry = 1.0 - mix;
        let c = self.c;
        let z = &mut self.z;
        run(&c, &mut z[0], &mut left[..n], mix, dry);
        run(&c, &mut z[1], &mut right[..n], mix, dry);
    }
}

/// 一个声道过一遍二阶节（DF-II 转置），再和干声混合。
fn run(c: &Coefs, z: &mut [f64; 2], buf: &mut [f32], mix: f64, dry: f64) {
    let (b0, b1, b2, a1, a2) = (c.b0, c.b1, c.b2, c.a1, c.a2);
    let (mut z1, mut z2) = (z[0], z[1]);
    for s in buf.iter_mut() {
        let x = *s as f64;
        let mut y = b0 * x + z1;
        let mut n1 = b1 * x - a1 * y + z2;
        let mut n2 = b2 * x - a2 * y;
        // 极端参数把状态推到 inf / NaN 时：这一样点退回干声，状态清零，坏值不往下传染。
        if !(y.is_finite() && n1.is_finite() && n2.is_finite()) {
            y = x;
            n1 = 0.0;
            n2 = 0.0;
        }
        z1 = n1;
        z2 = n2;
        // 混合后再检查一次：输出超出 f32 时也退回干声（`as f32` 溢出会变成 inf）。
        let out = (y * mix + x * dry) as f32;
        *s = if out.is_finite() { out } else { *s };
    }
    *z = [z1, z2];
}

/// 某个频率上的幅度（dB）：给编辑器画频响曲线用，系数和 [`Biquad::process`] 是同一个 [`coefs`]。
///
/// `at_hz` 是量哪一点，`rate` 是画图用的采样率（编辑器里与宿主实际采样率无关）。
pub fn response_db(kind: i32, freq_hz: f64, q: f64, gain_db: f64, at_hz: f64, rate: f64) -> f64 {
    let rate = sanitize_rate(rate);
    let c = coefs(
        kind.clamp(LP, NOTCH),
        clamp_freq(freq_hz, rate),
        clamp_q(q),
        clamp_gain(gain_db),
        rate,
    );
    // H(z) 在 z = e^{jw} 处的模长（分子 / 分母各算一个复数的模）。
    let w = TAU * at_hz.clamp(0.0, MAX_HZ_RATIO * rate) / rate;
    let (s1, c1) = w.sin_cos();
    let (s2, c2) = (2.0 * w).sin_cos();
    let nr = c.b0 + c.b1 * c1 + c.b2 * c2;
    let ni = -(c.b1 * s1 + c.b2 * s2);
    let dr = 1.0 + c.a1 * c1 + c.a2 * c2;
    let di = -(c.a1 * s1 + c.a2 * s2);
    let mag = ((nr * nr + ni * ni) / (dr * dr + di * di).max(1e-30)).sqrt();
    20.0 * mag.max(1e-9).log10()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 测试用的采样率与长度：0.5 s，前 0.2 s 当作滤波器的过渡不算。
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
    fn response(kind: i32, freq: f64, q: f64, gain_db: f64, hz: f64) -> f64 {
        let input = sine(hz, FRAMES);
        let mut left = input.clone();
        let mut right = input.clone();
        let mut bq = Biquad::new(RATE);
        bq.process(&mut left, &mut right, kind, freq, q, gain_db, 1.0);

        let available = FRAMES - SKIP;
        let period = RATE / hz;
        let cycles = (available as f64 / period).floor().max(1.0);
        let len = ((cycles * period).round() as usize).min(available);
        let window = SKIP..(SKIP + len);
        let measured = db(rms(&left[window.clone()]));
        let reference = db(rms(&input[window]));
        // 顺带确认左右声道走的是同一套系数（同一串样本，结果应该完全一样）。
        assert_eq!(left, right, "左右声道应该得到同样的结果");
        measured - reference
    }

    /// mix = 0 时是直通：不管滤波器参数多极端，输出和输入逐样点相同。
    #[test]
    fn mix_zero_passes_the_dry_signal_untouched() {
        let mut left = sine(440.0, 4_800);
        let mut right: Vec<f32> = (0..4_800).map(|i| (i as f32) * 0.000_2 - 0.5).collect();
        let (dry_left, dry_right) = (left.clone(), right.clone());
        let mut bq = Biquad::new(RATE);
        bq.process(&mut left, &mut right, PEAK, 1000.0, 1.41, 12.0, 0.0);
        assert_eq!(left, dry_left, "mix = 0 时左声道应该完全直通");
        assert_eq!(right, dry_right, "mix = 0 时右声道应该完全直通");
    }

    /// 低通（单个 biquad，12 dB/oct）在截止频率处约 -3 dB：Q = 1/√2 时 |H(f0)| = Q。
    #[test]
    fn low_pass_is_about_minus_three_db_at_the_corner() {
        let corner = response(LP, 1000.0, BUTTERWORTH_Q, 0.0, 1000.0);
        assert!((corner + 3.0).abs() < 0.5, "1 kHz 处应该约 -3 dB，量到 {corner:+.2} dB");
        // 通带几乎不衰减；再往上一个倍频程掉 12 dB 左右（单个二阶节）。
        let pass = response(LP, 1000.0, BUTTERWORTH_Q, 0.0, 100.0);
        assert!(pass.abs() < 0.1, "100 Hz 应该平直，量到 {pass:+.2} dB");
        let octave = response(LP, 1000.0, BUTTERWORTH_Q, 0.0, 2000.0);
        assert!((octave + 12.3).abs() < 1.0, "2 kHz 应该约 -12 dB，量到 {octave:+.2} dB");
    }

    /// PEAK 在中心频率提升 Gain（Q 越大钟越窄），离开中心频率就回到 0 dB。
    #[test]
    fn peak_lifts_the_centre_by_its_gain() {
        for gain_db in [-12.0f64, -6.0, 6.0, 12.0] {
            let centre = response(PEAK, 1000.0, 1.41, gain_db, 1000.0);
            assert!(
                (centre - gain_db).abs() < 0.3,
                "中心频率应该抬高 {gain_db:+.1} dB，量到 {centre:+.2} dB"
            );
        }
        // 钟只作用在中心附近：两个倍频程之外几乎没变化。
        let far = response(PEAK, 1000.0, 1.41, 12.0, 8000.0);
        assert!(far.abs() < 0.5, "8 kHz 不该被 1 kHz 的钟影响，量到 {far:+.2} dB");
        let low = response(PEAK, 1000.0, 1.41, 12.0, 125.0);
        assert!(low.abs() < 0.5, "125 Hz 不该被 1 kHz 的钟影响，量到 {low:+.2} dB");
    }
}
