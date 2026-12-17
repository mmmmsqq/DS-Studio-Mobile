//! DS Rungs 的 DSP：经典 Moog 梯形（ladder）低通的 z 域简化实现，左右声道各一套状态。
//!
//! 结构就是 Moog 那台机器的主干：4 级一阶低通串联，末级输出乘上反馈量、取负送回第一级输入端（梯形滤波器的
//! 负反馈）。每级一阶低通用 TPT（拓扑保持变换）的写法：`a = g / (1 + g)`，`g = tan(π fc / fs)` 把截止频率
//! 预畸变到模拟域，`y = a(x − z) + z`、`z ← y + (y − z)`。4 级串联在截止以上是 -24 dB/oct。
//!
//! 反馈量是 `res / 100 × 3.9`，**夹在 3.9 以内**：4 级一样的一阶低通在 180° 相位处的环路增益是 `k / 4`，
//! 所以 `k < 4` 时闭环极点留在单位圆里，`res = 100 %` 也只是「贴着自激的边」，不会真叫起来。反馈在这一样点
//! 内解出来（4 级串联的线性输出是 `y4 = g·u + s`，`g = a⁴`，`s` 由各级状态给出，代进去解 `u`），不留一样点的
//! 延迟——老式「拿上一块末级输出当反馈」的写法多一个采样点的相移，会把自激的临界点压到 3.9 以下。每级的
//! 输入再过一道 `tanh`：既是梯形滤波器的非线性，也把每一级的输入压在 ±1 里，极端参数下状态不会冲出去。
//!
//! Drive 是输入前级：`tanh(增益 × x)`，增益 `1 + 7 × drive/100`（0 % 时 1 倍）。Mix 是干湿比（0..1），
//! `mix = 0` 时逐样点直通。系数每块开头按参数重算一次，块内不变；内部全 f64、进出都是 f32，实时路径不分配
//! 内存、没有 `unsafe`、也没有 `unwrap` / `panic`。
//!
//! 夹取：采样率是 0 / 负数 / 非有限值时退回 48 kHz；截止频率夹到 20 Hz..min(20 kHz, 0.45 × 采样率)；Resonance /
//! Drive 是 0..100 的百分数，反馈再夹到 0..3.9；Mix 夹到 0..1。极端参数把状态推成 inf / NaN 时就地清掉，
//! 输出再兜一道底，坏值不会一直传染下去。

use std::f64::consts::PI;

/// 梯子的级数：4 级一阶低通。
const STAGES: usize = 4;

/// 采样率兜底：宿主给了 0、负数或者 NaN 时按它算。
const FALLBACK_RATE: f64 = 48_000.0;

/// 截止频率的硬上下限（Hz）：面板上画的是 20 Hz..20 kHz，DSP 也夹在这里。
const MIN_HZ: f64 = 20.0;
const MAX_HZ: f64 = 20_000.0;

/// 截止频率上限占采样率的比例：留出 10 % 给奈奎斯特。
const MAX_HZ_RATIO: f64 = 0.45;

/// 截止频率的兜底（参数不是有限数时用它，也是面板的默认值）。
const DEFAULT_HZ: f64 = 600.0;

/// 反馈量的上限：4 级一阶低通在 180° 处的环路增益是 `k / 4`，所以 `k < 4` 不会自激，3.9 留一点余量。
const MAX_FEEDBACK: f64 = 3.9;

/// Drive 100 % 时前级比 1 倍多出来的增益（增益 = 1 + 7 × drive/100）。
const MAX_DRIVE_GAIN: f64 = 7.0;

/// 输出兜底的上限：每级的输入都在 ±1 里，输出本来就到不了这里，最后再夹一道。
const MAX_OUT: f64 = 4.0;

/// 采样率兜底。
fn sanitize_rate(rate: f64) -> f64 {
    if rate.is_finite() && rate > 0.0 { rate } else { FALLBACK_RATE }
}

/// 截止频率夹到 20 Hz..min(20 kHz, 0.45 × 采样率)。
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

/// 一阶低通的 TPT 系数 `a = g / (1 + g)`（0..1，`g = tan(π fc / fs)`）。
fn one_pole_coef(freq: f64, rate: f64) -> f64 {
    let g = (PI * freq / rate).tan();
    if g.is_finite() && g > 0.0 { (g / (1.0 + g)).clamp(0.0, 1.0) } else { 0.0 }
}

/// 反馈量：`res / 100 × 3.9`，夹回 0..3.9（见 [`MAX_FEEDBACK`]）。
fn feedback(res: f64) -> f64 {
    MAX_FEEDBACK * clamp_pct(res) / 100.0
}

/// 给编辑器画曲线用：4 级一阶低通的模拟原型 `H = 1 / (1 + j f/fc)^4`，再套上反馈 `1 / (1 + k·H)`，
/// `k` 与 [`Rungs::process`] 是同一个。
///
/// `cutoff_hz` 是截止频率，`res` 是面板上的百分比（0..100），`at_hz` 是量哪一点，`rate` 是画图用的采样率
///（编辑器里与宿主实际采样率无关）。
pub fn response_db(cutoff_hz: f64, res: f64, at_hz: f64, rate: f64) -> f64 {
    let rate = sanitize_rate(rate);
    let fc = clamp_freq(cutoff_hz, rate);
    let k = feedback(res);
    let at = if at_hz.is_finite() { at_hz.max(0.0) } else { DEFAULT_HZ };
    let w = at / fc;
    // (1 + jw)^4 = a4 + j·b4：先平方再平方。
    let (a2, b2) = (1.0 - w * w, 2.0 * w);
    let (a4, b4) = (a2 * a2 - b2 * b2, 2.0 * a2 * b2);
    let d = a4 * a4 + b4 * b4;
    if !(d.is_finite() && d > 0.0) {
        return 0.0;
    }
    // |H| = 1/√d，H 的实部 / 虚部是 a4/d、-b4/d。
    let h = 1.0 / d.sqrt();
    let re = 1.0 + k * a4 / d;
    let im = -k * b4 / d;
    let g = (re * re + im * im).sqrt();
    let mag = h / g.max(1e-12);
    if mag.is_finite() && mag > 0.0 { 20.0 * mag.log10() } else { 0.0 }
}

/// 一级一阶低通（TPT）：每声道 4 个，串成梯子。
#[derive(Clone, Copy, Default)]
struct Stage {
    /// 积分器的状态。
    z: f64,
}

impl Stage {
    /// 一步：`y = a(x − z) + z`，状态 `z ← y + (y − z)`。输入已经被 tanh 限在 ±1 里，状态不会跑飞。
    fn tick(&mut self, x: f64, a: f64) -> f64 {
        let v = (x - self.z) * a;
        let y = v + self.z;
        self.z = y + v;
        y
    }
}

/// 4 级梯形低通，左右声道各一套状态。
///
/// `stages` 的下标是 `[声道][级]`，两个声道从头到尾不共享任何状态。
pub struct Rungs {
    rate: f64,
    /// 一块之内不变的系数（每块开头重算）：一级低通的 `a`、前级增益、反馈量、干湿比。
    a: f64,
    gain: f64,
    k: f64,
    mix: f64,
    dry: f64,
    /// 线性解反馈时各级状态的权重（`w[i] = a^(3−i) × (1−a)`）与 4 级的直通增益 `g = a⁴`。
    w: [f64; STAGES],
    g: f64,
    stages: [[Stage; STAGES]; 2],
}

impl Rungs {
    /// 按采样率建一个直通状态的梯子（系数每块开头按参数重算）。
    pub fn new(rate: f64) -> Self {
        let mut f = Self {
            rate: sanitize_rate(rate),
            a: 0.0,
            gain: 1.0,
            k: 0.0,
            mix: 1.0,
            dry: 0.0,
            w: [0.0; STAGES],
            g: 0.0,
            stages: [[Stage::default(); STAGES]; 2],
        };
        f.set_sample_rate(rate);
        f
    }

    /// 换采样率：状态清空，系数作废（下一块按新采样率重算）。
    pub fn set_sample_rate(&mut self, rate: f64) {
        self.rate = sanitize_rate(rate);
        self.a = 0.0;
        self.reset();
    }

    /// 忘掉滤波器里的残留（一首歌从头开始的时候）。系数留着，下一块照用。
    pub fn reset(&mut self) {
        self.stages = [[Stage::default(); STAGES]; 2];
    }

    /// 处理一块立体声：`cutoff_hz` 是截止频率，`res` / `drive` 是面板上的百分比（0..100），`mix` 是干湿比
    /// （0..1，1 = 全湿，0 = 逐样点直通）。
    ///
    /// 两个声道长度不同时只处理较短的那个长度。
    pub fn process(
        &mut self,
        left: &mut [f32],
        right: &mut [f32],
        cutoff_hz: f64,
        res: f64,
        drive: f64,
        mix: f64,
    ) {
        let n = left.len().min(right.len());
        if n == 0 {
            return;
        }
        // 每块开头按参数重算一次系数，块内不变。
        let freq = clamp_freq(cutoff_hz, self.rate);
        self.a = one_pole_coef(freq, self.rate);
        self.gain = 1.0 + MAX_DRIVE_GAIN * clamp_pct(drive) / 100.0;
        self.k = feedback(res);
        self.mix = if mix.is_finite() { mix.clamp(0.0, 1.0) } else { 1.0 };
        self.dry = 1.0 - self.mix;
        // 4 级串联的线性输出 y4 = g·u + Σ w[i]·z[i]（解反馈要用）。
        let a = self.a;
        let a2 = a * a;
        let a3 = a2 * a;
        self.w = [a3 * (1.0 - a), a2 * (1.0 - a), a * (1.0 - a), 1.0 - a];
        self.g = a3 * a;
        let (a, gain, k, mix, dry) = (self.a, self.gain, self.k, self.mix, self.dry);
        let (w, g) = (self.w, self.g);
        for (ch, buf) in [left, right].into_iter().enumerate() {
            // 每块都按声道分开跑：左声道只碰 `stages[0]`，右声道只碰另一套。
            run(&mut self.stages[ch], &mut buf[..n], a, gain, k, mix, dry, w, g);
        }
    }
}

/// 一个声道过一遍梯子：tanh 前级 → 解反馈 → 4 级一阶低通（每级前 tanh）→ 与干声混合。
///
/// 参数多，顺序是（一级系数、前级增益、反馈量、干湿比、反馈权重与直通增益）。
#[allow(clippy::too_many_arguments)]
fn run(
    stages: &mut [Stage; STAGES],
    buf: &mut [f32],
    a: f64,
    gain: f64,
    k: f64,
    mix: f64,
    dry: f64,
    w: [f64; STAGES],
    g: f64,
) {
    for s in buf.iter_mut() {
        let x = *s as f64;
        if !x.is_finite() {
            *s = 0.0;
            continue;
        }
        // 前级：drive 的 tanh（增益 1 + 7 × drive，0 % 时 1 倍，只是过一道 tanh）。
        let driven = (x * gain).tanh();
        // 反馈在这一样点内闭合：4 级串联的线性输出是 y4 = g·u + s，要它等于 u（也就是输入被反馈扣掉），
        // 解出 u = (输入 − k·s) / (1 + k·g)。k ≤ 3.9，分母 ≥ 1，不会炸。
        let mut s0 = 0.0;
        for (st, wi) in stages.iter().zip(w) {
            s0 += wi * st.z;
        }
        let u = (driven - k * s0) / (1.0 + k * g);
        // 4 级一阶低通串联，每级的输入先过 tanh（梯形滤波器的非线性就挂在这里）。
        let mut v = u;
        for st in stages.iter_mut() {
            let y = st.tick(v.tanh(), a);
            if y.is_finite() {
                v = y;
            } else {
                // 极端参数把状态推到 inf / NaN 时：这一级清掉，坏值不往下传染。
                st.z = 0.0;
                v = 0.0;
            }
        }
        // 干湿混合：mix = 0 时 `v × 0 + x × 1` 逐样点就是 x，直通。
        let out = (v * mix + x * dry).clamp(-MAX_OUT, MAX_OUT);
        *s = if out.is_finite() { out as f32 } else { x as f32 };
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
        (0..frames).map(|i| (std::f64::consts::TAU * hz * i as f64 / RATE).sin() as f32 * amp).collect()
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
    /// 取 0.1，tanh 前级几乎线性，量到的就是梯子本身的响应。
    fn response(cutoff: f64, res: f64, hz: f64) -> f64 {
        let input = sine(hz, 0.1, FRAMES);
        let mut left = input.clone();
        let mut right = input.clone();
        let mut f = Rungs::new(RATE);
        f.process(&mut left, &mut right, cutoff, res, 0.0, 1.0);

        let available = FRAMES - SKIP;
        let period = RATE / hz;
        let cycles = (available as f64 / period).floor().max(1.0);
        let len = ((cycles * period).round() as usize).min(available);
        let window = SKIP..(SKIP + len);
        let measured = db(rms(&left[window.clone()]));
        let reference = db(rms(&input[window]));
        // 顺带确认左右声道走的是同一串样本、同一套系数（结果应该完全一样）。
        assert_eq!(left, right, "左右声道应该得到同样的结果");
        measured - reference
    }

    /// Mix = 0 时是直通：不管梯子和前级多极端，输出和输入逐样点相同。
    #[test]
    fn mix_zero_passes_the_dry_signal_untouched() {
        let mut left = sine(440.0, 0.8, 4_800);
        let mut right: Vec<f32> = (0..4_800).map(|i| (i as f32) * 0.000_2 - 0.5).collect();
        let (dry_left, dry_right) = (left.clone(), right.clone());
        let mut f = Rungs::new(RATE);
        f.process(&mut left, &mut right, 120.0, 100.0, 100.0, 0.0);
        assert_eq!(left, dry_left, "Mix = 0 时左声道应该完全直通");
        assert_eq!(right, dry_right, "Mix = 0 时右声道应该完全直通");
    }

    /// 截止频率越低，同一段高频剩得越少：4 kHz 的正弦，截止从 8 kHz 一路收到 500 Hz。
    ///
    /// 4 级一阶低通在截止以上是 -24 dB/oct，4 kHz 高出 500 Hz 三个倍频程，应该被压掉六七十 dB。
    #[test]
    fn lower_cutoff_keeps_less_high_end() {
        let wide = response(8_000.0, 20.0, 4_000.0);
        let mid = response(2_000.0, 20.0, 4_000.0);
        let tight = response(500.0, 20.0, 4_000.0);
        assert!(wide > mid, "截止 8 kHz 应该比 2 kHz 留下更多 4 kHz：{wide:+.1} / {mid:+.1} dB");
        assert!(mid > tight, "截止 2 kHz 应该比 500 Hz 留下更多 4 kHz：{mid:+.1} / {tight:+.1} dB");
        assert!(wide - tight > 24.0, "从 8 kHz 收到 500 Hz 至少该少 24 dB，量到 {:.1} dB", wide - tight);
    }

    /// Resonance 拉满（100 %，反馈 3.9）也不自激：输出始终有限、幅度有界；激励停了以后尾巴会衰下去。
    #[test]
    fn full_resonance_stays_finite_and_decays() {
        // (截止, 输入幅度, 输入频率)：包含在最容易叫起来的截止点上打满幅的情况。
        let cases: [(f64, f32, f64); 4] = [
            (600.0, 0.9, 600.0),
            (200.0, 0.9, 200.0),
            (2_000.0, 0.5, 2_000.0),
            (20.0, 0.9, 30.0),
        ];
        for (cutoff, amp, hz) in cases {
            let mut left = sine(hz, amp, FRAMES);
            let mut right = left.clone();
            let mut f = Rungs::new(RATE);
            f.process(&mut left, &mut right, cutoff, 100.0, 100.0, 1.0);
            for (ch, buf) in [&left, &right].into_iter().enumerate() {
                for &x in buf {
                    assert!(x.is_finite(), "截止 {cutoff} Hz 第 {ch} 个声道出了 NaN / inf");
                    assert!(x.abs() <= MAX_OUT as f32, "截止 {cutoff} Hz 第 {ch} 个声道超出 ±{MAX_OUT}：{x}");
                }
            }
        }

        // 激励停了之后不该自己叫起来：0.25 s 正弦 + 1 s 静音，最后 0.1 s 的峰值必须掉下去。
        let mut left = sine(600.0, 0.9, 12_000);
        left.resize(60_000, 0.0);
        let mut right = left.clone();
        let mut f = Rungs::new(RATE);
        f.process(&mut left, &mut right, 600.0, 100.0, 100.0, 1.0);
        let peak = left[55_200..].iter().fold(0.0f32, |m, &x| m.max(x.abs()));
        assert!(peak.is_finite() && peak < 0.01, "res = 100 时尾巴还在自激：峰值 {peak}");
    }
}
