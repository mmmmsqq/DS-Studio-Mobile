//! DS Shaper 的 DSP：四种波形整形曲线（TANH / FOLD / SINE / BIT）+ 输入偏置 + 清直流 + 输出低通。
//!
//! 信号流：输入 → 前级增益（Drive 0..100 % 换成 1..20 倍）→ 加 Bias（±1 的输入偏置，做非对称失真）→
//! 选中曲线 → 减掉一阶高通估出来的直流（Bias 会带来直流，高通把它清掉）→ 一阶低通（截止 0.45 × 采样率）→
//! 和干声按 Mix 混合。
//!
//! 四种曲线（顺序就是界面 Type 档位 0..3）：
//!
//! - TANH：`tanh(x·g)`，最普通的软削，增益越大越贴 ±1；
//! - FOLD：波形折叠，把超出 ±1 的部分按周期反折回来（每 4 一段，正好是 sin 的一个周期，折出来是多段
//!   的三角形状）；
//! - SINE：`sin(x·g)`，sin 的峰值本来就归一化在 ±1，所以只折不再额外乘增益；
//! - BIT：量化到 `2^(16 - drive/100·12)` 级（16 位到 4 位），输入先夹进 ±1，免得量化后越界。
//!
//! 内部全 f64、进出都是 f32；实时路径不分配内存，没有 `unsafe`，也没有 `unwrap` / `panic`。采样率是
//! 0 / 负数 / NaN 时退回 48 kHz；参数不是有限数时用默认值，再夹进范围。极端输入把状态推成 inf / NaN 时
//! 就地清掉，坏值不会一直传染下去。

use std::f64::consts::TAU;

/// 四种曲线的下标，顺序同界面上的 Type 档位。
pub const TANH: i32 = 0;
pub const FOLD: i32 = 1;
pub const SINE: i32 = 2;
pub const BIT: i32 = 3;

/// 采样率兜底：宿主给了 0、负数或者 NaN 时按它算。
const FALLBACK_RATE: f64 = 48_000.0;

/// 前级增益的最小 / 最大值（Drive 0..100 % 映到 1..20 倍）。
const MIN_GAIN: f64 = 1.0;
const MAX_GAIN: f64 = 20.0;

/// 清直流用的一阶高通截止（Hz）。
const DC_HZ: f64 = 10.0;

/// 输出一阶低通的截止，占采样率的比例。
const LP_RATIO: f64 = 0.45;

/// 参数兜底：不是有限数就用 `fallback`，再夹进 `lo..hi`（`lo > hi` 不可能发生，这里都是常量）。
fn param(v: f64, lo: f64, hi: f64, fallback: f64) -> f64 {
    if v.is_finite() { v.clamp(lo, hi) } else { fallback.clamp(lo, hi) }
}

/// Drive（0..100）换成前级增益（1..20）。
fn gain(drive: f64) -> f64 {
    MIN_GAIN + drive * 0.01 * (MAX_GAIN - MIN_GAIN)
}

/// 波形折叠：把 `x` 按周期折进 ±1。每 4 一段，0 → 0、1 → 1、2 → 0、3 → -1、4 → 0，越界就反折。
fn fold(x: f64) -> f64 {
    let t = (x + 1.0) * 0.25;
    let f = t - t.floor();
    1.0 - 4.0 * (f - 0.5).abs()
}

/// BIT 的量化级数：Drive 0 % 是 16 位（65536 级），100 % 是 4 位（16 级）。
fn bit_levels(drive: f64) -> f64 {
    2f64.powf(16.0 - drive * 0.01 * 12.0)
}

/// 量化到 `levels` 级（输入已经夹在 ±1 内）。
fn quantize(x: f64, levels: f64) -> f64 {
    (x * levels * 0.5).round() * 2.0 / levels
}

/// 一条曲线本身：`x` 已经乘过前级增益、加过偏置，`drive` 只给 BIT 定量化级数用。
fn curve(kind: i32, x: f64, drive: f64) -> f64 {
    match kind {
        FOLD => fold(x),
        SINE => x.sin(),
        BIT => quantize(x.clamp(-1.0, 1.0), bit_levels(drive)),
        _ => x.tanh(),
    }
}

/// 当前参数下输入 `x` 经过曲线之后的输出；只给界面画传输曲线用（不含清直流与低通）。
///
/// `drive` 是 0..100 的整数参数，`bias` 是 -100..100 的整数参数，`x` 是 -1..1 的输入。
pub fn shaped(kind: i32, drive: f64, bias: f64, x: f64) -> f64 {
    let kind = kind.clamp(TANH, BIT);
    let d = param(drive, 0.0, 100.0, 0.0);
    let b = param(bias, -100.0, 100.0, 0.0) * 0.01;
    curve(kind, x * gain(d) + b, d)
}

/// 一阶高通（减掉低频跟踪出来的直流）与一阶低通各一份状态，外加采样率。
#[derive(Clone, Debug)]
pub struct Shaper {
    rate: f64,
    /// 每个声道的直流估计（一阶低通的输出）：输出 = 曲线输出 - 它。
    dc: [f64; 2],
    /// 每个声道的输出低通状态。
    lp: [f64; 2],
}

impl Default for Shaper {
    fn default() -> Self {
        Self::new(FALLBACK_RATE)
    }
}

impl Shaper {
    pub fn new(rate: f64) -> Self {
        let mut s = Self { rate: FALLBACK_RATE, dc: [0.0; 2], lp: [0.0; 2] };
        s.set_sample_rate(rate);
        s
    }

    /// 采样率是 0 / 负数 / NaN 时退回 48 kHz；换采样率会顺手清空滤波状态。
    pub fn set_sample_rate(&mut self, rate: f64) {
        self.rate = if rate.is_finite() && rate > 0.0 { rate } else { FALLBACK_RATE };
        self.reset();
    }

    /// 清空直流估计与低通状态（一首歌的开头不该带着上一首的尾巴）。
    pub fn reset(&mut self) {
        self.dc = [0.0; 2];
        self.lp = [0.0; 2];
    }

    /// 左右两个声道一起过一遍。
    ///
    /// `kind` 0..3（TANH / FOLD / SINE / BIT），`drive` 0..100，`bias` -100..100，`mix` 0..1。
    /// `mix <= 0` 时逐样点直通，连滤波状态都不碰。
    pub fn process(&mut self, left: &mut [f32], right: &mut [f32], kind: i32, drive: f64, bias: f64, mix: f64) {
        let n = left.len().min(right.len());
        if n == 0 {
            return;
        }
        let mix = param(mix, 0.0, 1.0, 0.0);
        if mix <= 0.0 {
            return;
        }
        let kind = kind.clamp(TANH, BIT);
        let d = param(drive, 0.0, 100.0, 0.0);
        let g = gain(d);
        let b = param(bias, -100.0, 100.0, 0.0) * 0.01;
        // 一阶滤波的系数：高通吃 10 Hz，低通吃 0.45 × 采样率。
        let dc_a = 1.0 - (-TAU * DC_HZ / self.rate).exp();
        let lp_a = 1.0 - (-TAU * LP_RATIO).exp();
        let dry = 1.0 - mix;

        for i in 0..n {
            let dl = if left[i].is_finite() { left[i] as f64 } else { 0.0 };
            let dr = if right[i].is_finite() { right[i] as f64 } else { 0.0 };
            let wl = self.wet(0, dl, kind, g, b, d, dc_a, lp_a);
            let wr = self.wet(1, dr, kind, g, b, d, dc_a, lp_a);
            left[i] = (dl * dry + wl * mix) as f32;
            right[i] = (dr * dry + wr * mix) as f32;
        }
    }

    /// 一个样点走完曲线、清直流、低通。`ch` 是声道号（0 左 / 1 右）。
    #[allow(clippy::too_many_arguments)]
    fn wet(&mut self, ch: usize, x: f64, kind: i32, g: f64, b: f64, drive: f64, dc_a: f64, lp_a: f64) -> f64 {
        let y = curve(kind, x * g + b, drive);
        // 减掉慢速跟出来的直流：一阶高通，Bias 造成的偏置到这里被清掉。
        self.dc[ch] += (y - self.dc[ch]) * dc_a;
        let ac = y - self.dc[ch];
        // 输出再走一阶低通，挡掉波形折叠 / 量化带出来的高频。
        self.lp[ch] += (ac - self.lp[ch]) * lp_a;
        if self.lp[ch].is_finite() {
            self.lp[ch]
        } else {
            self.dc[ch] = 0.0;
            self.lp[ch] = 0.0;
            0.0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f64 = 48_000.0;

    /// 一段正弦，左右相同。
    fn sine(hz: f64, amp: f64, n: usize) -> (Vec<f32>, Vec<f32>) {
        let step = TAU * hz / RATE;
        let x: Vec<f32> = (0..n).map(|i| (amp * (step * i as f64).sin()) as f32).collect();
        (x.clone(), x)
    }

    /// Mix = 0 是逐样点直通：输出和输入一模一样，float 也不差一位。
    #[test]
    fn mix_at_zero_is_a_bypass() {
        let n = 4_800;
        let (mut l, mut r) = sine(1_000.0, 0.5, n);
        let (dry_l, dry_r) = (l.clone(), r.clone());
        let mut s = Shaper::new(RATE);
        s.process(&mut l, &mut r, FOLD, 100.0, 50.0, 0.0);
        assert_eq!(l, dry_l);
        assert_eq!(r, dry_r);
    }

    /// TANH 在 Drive 拉满时把 ±1 的输入压进 ±1。
    ///
    /// 先逐点检查曲线本身（`tanh` 的输出严格在 ±1 内）；再过一遍 DSP，峰值贴着 1（清直流的一阶高通
    /// 在接近方波的波形上会带几个百分点的过冲，所以这里留一点余量）。
    #[test]
    fn tanh_keeps_a_hot_signal_inside_plus_minus_one() {
        for i in -200..=200 {
            let x = i as f64 / 200.0;
            let y = shaped(TANH, 100.0, 0.0, x);
            assert!(y.abs() <= 1.0, "tanh 在 {x} 处输出了 {y}");
        }
        let n = 48_000;
        let (mut l, mut r) = sine(440.0, 1.0, n);
        let mut s = Shaper::new(RATE);
        s.process(&mut l, &mut r, TANH, 100.0, 0.0, 1.0);
        let peak = l.iter().chain(r.iter()).fold(0.0f32, |m, &x| m.max(x.abs()));
        assert!(peak <= 1.1, "峰值 {peak} 应被 TANH 压在 ±1 附近");
        assert!(peak > 0.9, "峰值 {peak} 太低了，曲线没在干活");
    }

    /// Bias 把波形推成不对称的形状，但输出的一阶高通把直流清掉：输出均值接近 0。
    #[test]
    fn bias_does_not_leave_dc_on_the_output() {
        let n = 48_000;
        let (mut l, mut r) = sine(440.0, 1.0, n);

        // 先确认 Bias 确实带来了直流（Drive 0 时曲线还没饱和，偏移一眼可见）。
        let raw_mean: f64 = (0..n)
            .map(|i| {
                let t = i as f64 / RATE;
                shaped(TANH, 0.0, 80.0, (TAU * 440.0 * t).sin())
            })
            .sum::<f64>()
            / n as f64;
        assert!(raw_mean > 0.2, "Bias = +80 应该让曲线整体偏正，实测均值 {raw_mean}");

        let mut s = Shaper::new(RATE);
        s.process(&mut l, &mut r, TANH, 0.0, 80.0, 1.0);
        // 后一半正好是 220 个整周期：谐波的平均值是 0，剩下的只有直流。
        let tail = &l[n / 2..];
        let mean = tail.iter().map(|&x| x as f64).sum::<f64>() / tail.len() as f64;
        assert!(mean.abs() < 1e-3, "输出均值 {mean} 应接近 0");
    }
}
