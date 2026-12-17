//! DS Quick Lowpass 的 DSP：两级 RBJ 低通串联（12 dB/oct × 2 = 24 dB/oct），前面挂一级 tanh 过载。
//!
//! 信号链：输入 →（Drive > 0 时）`tanh(增益 × x)` 前级 → 第一级 RBJ 低通 → 第二级 RBJ 低通 → 输出。
//! 两级共用一组系数、一个 Q：`Q = 0.707 + res/100 × 1.2`。res = 0 时 Q 就是 Butterworth 的 1/√2，
//! 每级在截止频率处 -3 dB，两级合起来约 -6 dB；res 越大截止点越被顶起来，形成共振峰。
//! Drive 的前级增益是 `1 + 9 × drive/100`，drive = 0 时增益正好是 1，前级不做 tanh，信号干净地
//! 进滤波器（免得平白多一层着色）。
//!
//! 每声道各一套 DF-II 转置状态（两级四个状态），左右声道互不影响；系数每块开头按参数重算一次，
//! 块内不变。内部全 f64，进出都是 f32；实时路径不分配内存，没有 `unsafe`，也没有 `unwrap` / `panic`。
//!
//! 夹取：采样率是 0 / 负数 / 非有限值时退回 48 kHz；cutoff 夹到 20 Hz..min(20 kHz, 0.45 × 采样率)；
//! `res` 与 `drive` 都是 0..100 的百分数（和参数里存的一致，不是 0..1），夹回这个范围。极端参数把
//! 状态推成 inf / NaN 时就地清掉，坏值不会一直传染下去。

use std::f64::consts::TAU;

/// 采样率兜底：宿主给了 0、负数或者 NaN 时按它算。
const FALLBACK_RATE: f64 = 48_000.0;

/// 截止频率的硬上下限（Hz）：面板上画的是 20 Hz..20 kHz，DSP 也夹在这里。
const MIN_HZ: f64 = 20.0;
const MAX_HZ: f64 = 20_000.0;

/// 截止频率的默认值（参数不是有限数时用它）。
const DEFAULT_HZ: f64 = 2_000.0;

/// 截止频率上限占采样率的比例：留出 10 % 给奈奎斯特，免得双线性变换在高端翘起来。
const MAX_HZ_RATIO: f64 = 0.45;

/// Butterworth 的 Q（1/√2）：res = 0 时两级各 -3 dB，合起来 cutoff 处约 -6 dB。
const BUTTERWORTH_Q: f64 = 0.707_106_78;

/// Resonance 100 % 时 Q 比 Butterworth 多出来的那一段。
const MAX_RES_Q: f64 = 1.2;

/// Q 的上下限，以及参数不是有限数时的兜底（1/√2，Butterworth）。
const MIN_Q: f64 = 0.1;
const MAX_Q: f64 = 10.0;

/// Drive 100 % 时前级增益比 1 多出来的那一段（增益 = 1 + 9 × drive/100）。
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
    /// 直通：b0 = 1，其余全 0。系数算不出来时用它兜底。
    const DRY: Coefs = Coefs { b0: 1.0, b1: 0.0, b2: 0.0, a1: 0.0, a2: 0.0 };
}

/// 采样率兜底。
fn sanitize_rate(rate: f64) -> f64 {
    if rate.is_finite() && rate > 0.0 { rate } else { FALLBACK_RATE }
}

/// 截止频率夹到 20 Hz..min(20 kHz, 0.45 × 采样率)。
///
/// `clamp` 在 lo > hi 时会 panic，所以上限自己也抬到 20 Hz —— 只有采样率低到 45 Hz 以下时两者才不一样。
fn clamp_cutoff(hz: f64, rate: f64) -> f64 {
    let hi = (MAX_HZ_RATIO * rate).min(MAX_HZ).max(MIN_HZ);
    if hz.is_finite() { hz.clamp(MIN_HZ, hi) } else { DEFAULT_HZ.clamp(MIN_HZ, hi) }
}

/// Q 夹到 0.1..10。
fn clamp_q(q: f64) -> f64 {
    if q.is_finite() { q.clamp(MIN_Q, MAX_Q) } else { BUTTERWORTH_Q }
}

/// Resonance（0..100 的百分数）→ 两级共用的 Q。
fn q_from_res(res: f64) -> f64 {
    let res = if res.is_finite() { res.clamp(0.0, 100.0) } else { 0.0 };
    clamp_q(BUTTERWORTH_Q + res / 100.0 * MAX_RES_Q)
}

/// Drive（0..100 的百分数）→ tanh 前级的增益（1..10）。
fn drive_gain(drive: f64) -> f64 {
    let drive = if drive.is_finite() { drive.clamp(0.0, 100.0) } else { 0.0 };
    1.0 + MAX_DRIVE_GAIN * (drive / 100.0)
}

/// RBJ Audio EQ Cookbook 的低通系数（已归一化）。
fn coefs(cutoff: f64, q: f64, rate: f64) -> Coefs {
    let w0 = TAU * cutoff / rate;
    let (sn, cs) = w0.sin_cos();
    let alpha = sn / (2.0 * q.max(MIN_Q));
    let k = 1.0 - cs;
    let (b0, b1, b2) = (0.5 * k, k, 0.5 * k);
    let (a0, a1, a2) = (1.0 + alpha, -2.0 * cs, 1.0 - alpha);
    // a0 理论上永远是正数（1 + alpha），保险起见还是判一下。
    let inv = if a0.abs() > 1e-12 { 1.0 / a0 } else { 1.0 };
    let c = Coefs { b0: b0 * inv, b1: b1 * inv, b2: b2 * inv, a1: a1 * inv, a2: a2 * inv };
    if c.b0.is_finite() && c.b1.is_finite() && c.b2.is_finite() && c.a1.is_finite() && c.a2.is_finite() {
        c
    } else {
        Coefs::DRY
    }
}

/// 两级串联的低通：左右声道各一套 DF-II 转置状态（两级共四个数）。
#[derive(Clone, Copy, Debug)]
pub struct QuickLowpass {
    rate: f64,
    /// `[声道][级]` 各一套状态（z1, z2）。
    z: [[[f64; 2]; 2]; 2],
}

impl QuickLowpass {
    /// 按采样率建一个直通状态的滤波器（状态清零，系数等第一次 `process` 再算）。
    pub fn new(rate: f64) -> Self {
        let mut lp = Self { rate: FALLBACK_RATE, z: [[[0.0; 2]; 2]; 2] };
        lp.set_sample_rate(rate);
        lp
    }

    /// 换采样率：状态清空（下一块按新采样率重算系数）。
    pub fn set_sample_rate(&mut self, rate: f64) {
        self.rate = sanitize_rate(rate);
        self.reset();
    }

    /// 忘掉滤波器里的残留（一首歌从头开始的时候）。
    pub fn reset(&mut self) {
        self.z = [[[0.0; 2]; 2]; 2];
    }

    /// 处理一块立体声：`cutoff_hz` 截止频率（Hz），`res` 共振（0..100），`drive` 过载（0..100）。
    /// 两个声道长度不同时只处理较短的那个长度。
    pub fn process(&mut self, left: &mut [f32], right: &mut [f32], cutoff_hz: f64, res: f64, drive: f64) {
        let n = left.len().min(right.len());
        if n == 0 {
            return;
        }
        // 每块开头重算一次系数：块内不变。
        let cutoff = clamp_cutoff(cutoff_hz, self.rate);
        let q = q_from_res(res);
        let c = coefs(cutoff, q, self.rate);
        let gain = drive_gain(drive);
        for ch in 0..2 {
            let buf = if ch == 0 { &mut left[..n] } else { &mut right[..n] };
            run(&c, &mut self.z[ch], buf, gain);
        }
    }
}

/// 一个声道过一遍：可选的 tanh 前级 + 两级低通。
fn run(c: &Coefs, z: &mut [[f64; 2]; 2], buf: &mut [f32], gain: f64) {
    // Drive = 0（增益 1）时不过 tanh：信号干净地进滤波器。
    let driven = gain > 1.0;
    for s in buf.iter_mut() {
        let x = *s as f64;
        let x = if driven { (x * gain).tanh() } else { x };
        let y = one(c, &mut z[0], x);
        let y = one(c, &mut z[1], y);
        let out = y as f32;
        // 输出超出 f32 或坏掉时退回干声。
        *s = if out.is_finite() { out } else { *s };
    }
}

/// 一个 DF-II 转置二阶节：吃一个样点，推进自己的状态，返回输出。
fn one(c: &Coefs, z: &mut [f64; 2], x: f64) -> f64 {
    let mut y = c.b0 * x + z[0];
    let mut n1 = c.b1 * x - c.a1 * y + z[1];
    let mut n2 = c.b2 * x - c.a2 * y;
    // 极端参数把状态推到 inf / NaN 时：这一个样点退回干声，状态清零，坏值不往下传染。
    if !(y.is_finite() && n1.is_finite() && n2.is_finite()) {
        y = x;
        n1 = 0.0;
        n2 = 0.0;
    }
    z[0] = n1;
    z[1] = n2;
    y
}

/// 某个频率上的幅度（dB）：给界面画频响井用，和 [`QuickLowpass::process`] 是同一份系数。
///
/// 两级串联，所以是单个二阶节的幅度平方（dB 翻倍）。`at_hz` 是量哪一点，`rate` 是画图用的采样率
///（编辑器里与宿主实际采样率无关）。
pub fn response_db(cutoff_hz: f64, res: f64, at_hz: f64, rate: f64) -> f64 {
    let rate = sanitize_rate(rate);
    let c = coefs(clamp_cutoff(cutoff_hz, rate), q_from_res(res), rate);
    // H(z) 在 z = e^{jw} 处的模长（分子 / 分母各算一个复数的模）。
    let w = TAU * at_hz.clamp(0.0, 0.49 * rate) / rate;
    let (s1, c1) = w.sin_cos();
    let (s2, c2) = (2.0 * w).sin_cos();
    let nr = c.b0 + c.b1 * c1 + c.b2 * c2;
    let ni = -(c.b1 * s1 + c.b2 * s2);
    let dr = 1.0 + c.a1 * c1 + c.a2 * c2;
    let di = -(c.a1 * s1 + c.a2 * s2);
    let mag = ((nr * nr + ni * ni) / (dr * dr + di * di).max(1e-30)).sqrt();
    40.0 * mag.max(1e-9).log10()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 测试用的采样率与长度：1 s，前 0.25 s 当作滤波器的过渡不算。
    const RATE: f64 = 48_000.0;
    const FRAMES: usize = 48_000;
    const SKIP: usize = 12_000;

    /// 单频正弦。
    fn sine(hz: f64) -> Vec<f32> {
        (0..FRAMES).map(|i| (TAU * hz * i as f64 / RATE).sin() as f32).collect()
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
    fn response(cutoff: f64, res: f64, hz: f64) -> f64 {
        let input = sine(hz);
        let mut left = input.clone();
        let mut right = input.clone();
        let mut lp = QuickLowpass::new(RATE);
        lp.process(&mut left, &mut right, cutoff, res, 0.0);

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

    /// 默认截止频率、没有共振（res = 0，Q = 1/√2）时，两级各 -3 dB，cutoff 处合起来约 -6 dB；
    /// 通带几乎平直，往上一个倍频程掉 24 dB 左右。默认 res = 30 会把截止点顶起来一点。
    #[test]
    fn default_cutoff_is_about_minus_six_db_without_resonance() {
        let corner = response(2_000.0, 0.0, 2_000.0);
        assert!((corner + 6.0).abs() < 0.5, "2 kHz 处应该约 -6 dB，量到 {corner:+.2} dB");
        let pass = response(2_000.0, 0.0, 200.0);
        assert!(pass.abs() < 0.1, "200 Hz 应该平直，量到 {pass:+.2} dB");
        let octave = response(2_000.0, 0.0, 4_000.0);
        assert!((octave + 24.5).abs() < 1.0, "4 kHz 应该约 -24 dB，量到 {octave:+.2} dB");
        // 默认的 res = 30 把截止点抬起来：同一处比 Butterworth 高 3 dB 以上。
        let res30 = response(2_000.0, 30.0, 2_000.0);
        assert!(res30 > corner + 3.0, "共振应该把 cutoff 处顶起来，量到 {res30:+.2} dB（res = 0 时 {corner:+.2} dB）");
    }

    /// 截止频率越低，同一个高频正弦被削得越多（每一档都更低）。
    #[test]
    fn a_lower_cutoff_leaves_less_high_end() {
        let open = response(8_000.0, 0.0, 8_000.0);
        let mid = response(2_000.0, 0.0, 8_000.0);
        let low = response(400.0, 0.0, 8_000.0);
        assert!(mid < open - 20.0, "2 kHz 截止时 8 kHz 应该比 8 kHz 截止时低 20 dB 以上：{mid:+.2} / {open:+.2}");
        assert!(low < mid - 20.0, "400 Hz 截止时 8 kHz 应该比 2 kHz 截止时再低 20 dB 以上：{low:+.2} / {mid:+.2}");
    }

    /// 满过载、极端参数、非法采样率都不会产生 NaN / inf，而且还有声音出来。
    #[test]
    fn drive_never_makes_a_nan() {
        let mut left: Vec<f32> = (0..4_096).map(|i| ((i as f32) * 0.01).sin() * 8.0).collect();
        let mut right: Vec<f32> = left.iter().map(|x| -*x).collect();
        // 采样率 0 退回 48 kHz；cutoff / res 顶到两端，drive 100 %（增益 10）。
        let mut lp = QuickLowpass::new(0.0);
        lp.process(&mut left, &mut right, 20.0, 100.0, 100.0);
        for x in left.iter().chain(right.iter()) {
            assert!(x.is_finite(), "过载后出现了非有限值：{x}");
        }
        assert!(left.iter().any(|x| x.abs() > 0.1), "过载之后应该还有声音");
        // 参数本身是 NaN / inf 时也不该炸：全部夹回兜底值。
        let mut l = vec![1.0f32; 512];
        let mut r = vec![-1.0f32; 512];
        let mut lp = QuickLowpass::new(f64::NAN);
        lp.process(&mut l, &mut r, f64::NAN, f64::INFINITY, f64::NAN);
        for x in l.iter().chain(r.iter()) {
            assert!(x.is_finite(), "非法参数下出现了非有限值：{x}");
        }
    }
}
