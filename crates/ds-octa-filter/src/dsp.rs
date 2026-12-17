//! DS Octa Filter 的 DSP：8 极点 = 4 级 RBJ 二阶节串联，左右声道各一套状态。
//!
//! 每一级都是 RBJ Audio EQ Cookbook 的二阶节（DF-II 转置，`z1` / `z2` 两个状态），三档模式共用同一份
//! 公式，只是分子不同：LP / BP / HP 的顺序就是界面 Mode 档位（0 / 1 / 2）。每级的基准 Q 依次是
//! 0.54 / 1.31 / 1.31 / 0.54（0.54 × 1.31 ≈ 0.707，两段一对是 4 阶 Butterworth，两对串起来是 8 阶）。
//!
//! Resonance（0..100 %）在基准 Q 上乘 1..1.8：最多把 1.31 抬到 2.36，Q 有上限、每级的极点都留在单位圆里，
//! 所以不会自激。Drive（0..100 %）是 tanh 前级：先乘 `1 + 9 × drive` 再过 tanh，输出永远在 ±1 里；滤波
//! 之后再和干声按 Mix 线性混合（Mix 0 时逐样点直通）。
//!
//! 系数每块开头按参数重算一次，块内不变。内部全 f64、进出都是 f32；实时路径不分配内存，没有 `unsafe`，
//! 也没有 `unwrap` / `panic`。夹取：模式 0..2、频率 20 Hz..min(20 kHz, 0.45 × 采样率)、共振 / 驱动 0..100 %、
//! Mix 0..1；采样率是 0 / 负数 / NaN 时退回 48 kHz。极端参数把状态推成 inf / NaN 时就地清掉，坏值不会一直
//! 传染下去。

use std::f64::consts::TAU;

/// 三种模式的下标，顺序同界面上的 Mode 档位。
const LP: i32 = 0;
const BP: i32 = 1;
const HP: i32 = 2;

/// 级数：8 极点 = 4 个二阶节。
const STAGES: usize = 4;

/// 每级的基准 Q（0.54 / 1.31 / 1.31 / 0.54）：0.54 × 1.31 ≈ 0.707，两段一对是 4 阶 Butterworth。
const BASE_Q: [f64; STAGES] = [0.54, 1.31, 1.31, 0.54];

/// Resonance 对每级 Q 的最大放大倍数（100 % 时 ×1.8）。
const MAX_Q_BOOST: f64 = 1.8;

/// 采样率兜底：宿主给了 0、负数或者 NaN 时按它算。
const FALLBACK_RATE: f64 = 48_000.0;

/// 频率的硬上下限（Hz）：面板上画的是 20 Hz..20 kHz，DSP 也夹在这里。
const MIN_HZ: f64 = 20.0;
const MAX_HZ: f64 = 20_000.0;

/// 频率上限占采样率的比例：留出 10 % 给奈奎斯特，免得双线性变换在高端翘起来。
const MAX_HZ_RATIO: f64 = 0.45;

/// 频率上的兜底（参数不是有限数时用它）。
const DEFAULT_HZ: f64 = 800.0;

/// Drive 的增益上限：0 % 时 1 倍，100 % 时 10 倍（`1 + 9 × drive`）。
const MAX_DRIVE_GAIN: f64 = 9.0;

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

/// 百分比参数夹到 0..100（不是有限数时当 0）。
fn clamp_pct(v: f64) -> f64 {
    if v.is_finite() { v.clamp(0.0, 100.0) } else { 0.0 }
}

/// Resonance（0..100 %）对每级 Q 的放大：1..1.8。
fn q_boost(res: f64) -> f64 {
    1.0 + (MAX_Q_BOOST - 1.0) * clamp_pct(res) / 100.0
}

/// 共振最强的那一级（1.31 那两级）在给定 Resonance 下的 Q：界面的井右上角写它。
pub fn resonant_q(res: f64) -> f64 {
    BASE_Q[1] * q_boost(res)
}

/// RBJ Audio EQ Cookbook 的系数（已归一化）。`mode` 不在 0..2 时按 HP 处理。
fn coefs(mode: i32, freq: f64, q: f64, rate: f64) -> Coefs {
    let w0 = TAU * freq / rate;
    let (sn, cs) = w0.sin_cos();
    let alpha = sn / (2.0 * q.max(1e-6));
    let (b0, b1, b2, a0, a1, a2) = match mode.clamp(LP, HP) {
        LP => {
            let k = 1.0 - cs;
            (0.5 * k, k, 0.5 * k, 1.0 + alpha, -2.0 * cs, 1.0 - alpha)
        }
        BP => (alpha, 0.0, -alpha, 1.0 + alpha, -2.0 * cs, 1.0 - alpha),
        _ => {
            let k = 1.0 + cs;
            (0.5 * k, -k, 0.5 * k, 1.0 + alpha, -2.0 * cs, 1.0 - alpha)
        }
    };
    // a0 = 1 + alpha 在夹取过的 Q（0.54..2.36）下永远 ≥ 1，保险起见还是判一下。
    let inv = if a0.abs() > 1e-12 { 1.0 / a0 } else { 1.0 };
    Coefs { b0: b0 * inv, b1: b1 * inv, b2: b2 * inv, a1: a1 * inv, a2: a2 * inv }
}

/// 一个二阶节在 `z = e^{jw}` 处的模长（`s1` / `c1` 是 w 的 sin / cos，`s2` / `c2` 是 2w 的）。
fn stage_mag(c: &Coefs, s1: f64, c1: f64, s2: f64, c2: f64) -> f64 {
    let nr = c.b0 + c.b1 * c1 + c.b2 * c2;
    let ni = -(c.b1 * s1 + c.b2 * s2);
    let dr = 1.0 + c.a1 * c1 + c.a2 * c2;
    let di = -(c.a1 * s1 + c.a2 * s2);
    ((nr * nr + ni * ni) / (dr * dr + di * di).max(1e-30)).sqrt()
}

/// 某个频率上的幅度（dB）：给编辑器画频响曲线用，四级二阶节的模长相乘，系数与 [`OctaFilter::process`]
/// 是同一个 [`coefs`]。
///
/// `mode` / `cutoff_hz` / `res` 是面板上的参数（共振按 %），`at_hz` 是量哪一点，`rate` 是画图用的采样率
///（编辑器里与宿主实际采样率无关）。
pub fn response_db(mode: i32, cutoff_hz: f64, res: f64, at_hz: f64, rate: f64) -> f64 {
    let rate = sanitize_rate(rate);
    let freq = clamp_freq(cutoff_hz, rate);
    let boost = q_boost(res);
    let at = if at_hz.is_finite() { at_hz.clamp(0.0, MAX_HZ_RATIO * rate) } else { DEFAULT_HZ };
    let w = TAU * at / rate;
    let (s1, c1) = w.sin_cos();
    let (s2, c2) = (2.0 * w).sin_cos();
    let mut mag = 1.0f64;
    for base in BASE_Q {
        mag *= stage_mag(&coefs(mode.clamp(LP, HP), freq, base * boost, rate), s1, c1, s2, c2);
    }
    20.0 * mag.max(1e-12).log10()
}

/// 8 极点（4 级 RBJ 二阶节串联）的滤波器，左右声道各一套状态。
///
/// `z` 的下标是 `[声道][级]`，每格是 (z1, z2)；两个声道从头到尾不共享任何状态。
pub struct OctaFilter {
    rate: f64,
    /// 当前的系数（每块开头重算）。
    cs: [Coefs; STAGES],
    z: [[[f64; 2]; STAGES]; 2],
}

impl OctaFilter {
    /// 按采样率建一个直通状态的滤波器（系数每块开头按参数重算）。
    pub fn new(rate: f64) -> Self {
        let mut f = Self {
            rate: sanitize_rate(rate),
            cs: [Coefs::DRY; STAGES],
            z: [[[0.0; 2]; STAGES]; 2],
        };
        f.set_sample_rate(rate);
        f
    }

    /// 换采样率：状态清空，系数作废（下一块按新采样率重算）。
    pub fn set_sample_rate(&mut self, rate: f64) {
        self.rate = sanitize_rate(rate);
        self.cs = [Coefs::DRY; STAGES];
        self.reset();
    }

    /// 忘掉滤波器里的残留（一首歌从头开始的时候）。系数留着，下一块照用。
    pub fn reset(&mut self) {
        self.z = [[[0.0; 2]; STAGES]; 2];
    }

    /// 处理一块立体声：`mode` 是模式下标（0 = LP / 1 = BP / 2 = HP），`cutoff_hz` 是截止频率，
    /// `res` / `drive` 是面板上的百分比（0..100），`mix` 是干湿比（0..1，1 = 全湿）。
    ///
    /// 两个声道长度不同时只处理较短的那个长度。
    pub fn process(
        &mut self,
        left: &mut [f32],
        right: &mut [f32],
        mode: i32,
        cutoff_hz: f64,
        res: f64,
        drive: f64,
        mix: f64,
    ) {
        let n = left.len().min(right.len());
        if n == 0 {
            return;
        }
        let mode = mode.clamp(LP, HP);
        let freq = clamp_freq(cutoff_hz, self.rate);
        let boost = q_boost(res);
        // 每块开头重算一次系数（4 级各自的 Q 都是基准 Q × Resonance 的放大）。
        for (c, base) in self.cs.iter_mut().zip(BASE_Q) {
            *c = coefs(mode, freq, base * boost, self.rate);
        }
        // Drive：tanh 前级的增益（0 % 时 1 倍，100 % 时 10 倍）。
        let gain = 1.0 + MAX_DRIVE_GAIN * clamp_pct(drive) / 100.0;
        let mix = if mix.is_finite() { mix.clamp(0.0, 1.0) } else { 1.0 };
        let dry = 1.0 - mix;
        let cs = self.cs;
        for (ch, buf) in [left, right].into_iter().enumerate() {
            // 每块都按声道分开跑：左声道只碰 `z[0]`，右声道只碰 `z[1]`。
            run(&cs, &mut self.z[ch], &mut buf[..n], gain, mix, dry);
        }
    }
}

/// 一个声道过一遍 4 级二阶节（每级 DF-II 转置），再和干声混合。
fn run(cs: &[Coefs; STAGES], z: &mut [[f64; 2]; STAGES], buf: &mut [f32], gain: f64, mix: f64, dry: f64) {
    for s in buf.iter_mut() {
        let x = *s as f64;
        // 前级：乘上驱动增益再过 tanh（输出永远在 ±1 里）。
        let mut y = (x * gain).tanh();
        for (c, st) in cs.iter().zip(z.iter_mut()) {
            let (b0, b1, b2, a1, a2) = (c.b0, c.b1, c.b2, c.a1, c.a2);
            let (z1, z2) = (st[0], st[1]);
            let mut out = b0 * y + z1;
            let mut n1 = b1 * y - a1 * out + z2;
            let mut n2 = b2 * y - a2 * out;
            // 极端参数把状态推到 inf / NaN 时：这一样点退回本级的输入，状态清零，坏值不往下传染。
            if !(out.is_finite() && n1.is_finite() && n2.is_finite()) {
                out = y;
                n1 = 0.0;
                n2 = 0.0;
            }
            st[0] = n1;
            st[1] = n2;
            y = out;
        }
        // mix 与干声线性混合：0 = 直通，1 = 全湿。
        let out = (y * mix + x * dry) as f32;
        *s = if out.is_finite() { out } else { *s };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 测试用的采样率与长度：0.5 s，前 0.2 s 当作滤波器的过渡不算。
    const RATE: f64 = 48_000.0;
    const FRAMES: usize = 24_000;
    const SKIP: usize = 9_600;

    /// 单频正弦（`amp` 是峰值）。
    fn sine(hz: f64, amp: f32, frames: usize) -> Vec<f32> {
        (0..frames).map(|i| (TAU * hz * i as f64 / RATE).sin() as f32 * amp).collect()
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

    /// 用给定参数（Mix 全湿、Drive 关掉）跑一段单频正弦，返回输出相对输入的 dB。
    ///
    /// 测量窗口取整数个周期：正弦的 RMS 只在这时与相位无关，不会把滤波器的相移误算成幅度变化。输入幅度
    /// 取 0.1，tanh 前级几乎线性，量到的就是滤波器本身的响应。
    fn response(mode: i32, cutoff: f64, res: f64, hz: f64) -> f64 {
        let input = sine(hz, 0.1, FRAMES);
        let mut left = input.clone();
        let mut right = input.clone();
        let mut f = OctaFilter::new(RATE);
        f.process(&mut left, &mut right, mode, cutoff, res, 0.0, 1.0);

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

    /// Mix = 0 时是直通：不管滤波器和驱动多极端，输出和输入逐样点相同。
    #[test]
    fn mix_zero_passes_the_dry_signal_untouched() {
        let mut left = sine(440.0, 0.8, 4_800);
        let mut right: Vec<f32> = (0..4_800).map(|i| (i as f32) * 0.000_2 - 0.5).collect();
        let (dry_left, dry_right) = (left.clone(), right.clone());
        let mut f = OctaFilter::new(RATE);
        f.process(&mut left, &mut right, HP, 1000.0, 100.0, 100.0, 0.0);
        assert_eq!(left, dry_left, "Mix = 0 时左声道应该完全直通");
        assert_eq!(right, dry_right, "Mix = 0 时右声道应该完全直通");
    }

    /// LP 在截止频率附近约 -6 dB：0.54 × 1.31 ≈ 0.707，两段一对是 4 阶 Butterworth（截止处 -3 dB），
    /// 两对串成 8 阶，所以截止处一共 -3 dB × 2 级 ≈ -6 dB；一个倍频程以上按 8 极点（48 dB/oct）掉下去。
    #[test]
    fn low_pass_falls_six_db_at_the_corner_and_forty_eight_per_octave() {
        let corner = response(LP, 800.0, 0.0, 800.0);
        assert!((corner + 6.0).abs() < 0.5, "800 Hz 处应该约 -6 dB，量到 {corner:+.2} dB");
        // 通带平直；再往上一个倍频程掉约 48 dB（8 极点 = 48 dB/oct）。
        let pass = response(LP, 800.0, 0.0, 100.0);
        assert!(pass.abs() < 0.2, "100 Hz 应该平直，量到 {pass:+.2} dB");
        let octave = response(LP, 800.0, 0.0, 1600.0);
        assert!((octave + 48.4).abs() < 1.5, "1.6 kHz 应该约 -48 dB，量到 {octave:+.2} dB");
    }

    /// Drive 全开时也不会出 NaN，输出不超出 ±2：tanh 前级把信号压在 ±1 里，Resonance 的 Q 又有上限。
    #[test]
    fn drive_stays_finite_and_within_two() {
        // (模式, 截止, 共振 %, 输入幅度, 输入频率)
        let cases: [(i32, f64, f64, f32, f64); 4] = [
            (LP, 800.0, 20.0, 0.9, 440.0),
            (LP, 1000.0, 100.0, 0.02, 1000.0),
            (BP, 1000.0, 100.0, 0.02, 1000.0),
            (HP, 1000.0, 100.0, 0.02, 1000.0),
        ];
        for (mode, cutoff, res, amp, hz) in cases {
            let mut left = sine(hz, amp, FRAMES);
            let mut right = left.clone();
            let mut f = OctaFilter::new(RATE);
            f.process(&mut left, &mut right, mode, cutoff, res, 100.0, 1.0);
            for (ch, buf) in [&left, &right].into_iter().enumerate() {
                for &x in buf {
                    assert!(x.is_finite(), "模式 {mode} 第 {ch} 个声道出了 NaN / inf");
                    assert!(x.abs() <= 2.0, "模式 {mode} 第 {ch} 个声道超出 ±2：{x}");
                }
            }
        }
    }
}
