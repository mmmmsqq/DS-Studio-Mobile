//! Gridline "Mini Breadth"（`gl.minibreadth`）的立体声宽度 DSP：中/侧矩阵 + 侧信号缩放。
//!
//! 逐行对照 `src/packs/mini/mini_util_dsp.cpp` 里的 `class Breadth`：
//!
//! ```text
//! M = 0.5 * (L + R)        // 中：两声道相同的部分
//! S = 0.5 * (L - R)        // 侧：两声道相反的部分
//! S = HP24(S)              // 仅当 Mono Below >= 20 Hz，两只 RBJ 高通串成 24 dB/oct
//! S *= Width               // 0..2：0 把侧信号吃光（塌成单声道），1 原样，2 侧信号翻倍
//! M *= Mid                 // 0..1：抽掉中信号，只留侧面
//! L = (M + S) * GainL      // 声像靠衰减对侧实现，不是等功率
//! R = (M - S) * GainR
//! ```
//!
//! 几个容易抄丢的细节：
//!
//! - `Mono Below` 小于 20 Hz 时低切整个关掉（C++ 里是 `mono >= 20.0` 才 `set` 高通），
//!   所以 0..19 Hz 和 0 一样是"不切"，不是"切在 1 Hz"。
//! - `Width`、`Mid`、左右声像增益四个量各有一只 10 ms 的单极平滑器，第一个样点直接吸附到目标值。
//!   所以 Width 0 从第一个样点起就是严格单声道，不会先漏一小段侧面。
//! - 声像 `Pan > 0` 时 `GainL = 1 - Pan`、`GainR = 1`；`Pan < 0` 时反过来衰减右声道。
//!   打满一侧只是把对侧拉到 0，本侧不动（Gridline 的 Breadth 就是这么写的）。
//! - `S` 先过高通再乘 Width；`M` 不过高通。低切只作用在侧信号上，中信号的低频一点不碰。
//!
//! 内部全程 f64，进出是 f32；没有 unsafe，`process` 里不分配内存、不加锁、不碰全局状态。

use std::f64::consts::TAU;

/// 宿主没给采样率时的兜底。
const FALLBACK_RATE: f64 = 48_000.0;

/// 参数平滑的时间常数（毫秒），和 C++ `Smooth` 的默认 `setRate(sr_)` 一致。
const SMOOTH_MS: f64 = 10.0;

/// `Mono Below` 低于这个值就当没开（照抄 C++ 的 `mono >= 20.0`）。
pub const MONO_ON_HZ: f64 = 20.0;

/// 低切高通的 Q，照抄 C++ 的 0.7071（巴特沃斯）。
const HP_Q: f64 = 0.7071;

/// 高通截止频率的夹取范围，照抄 C++ `Biquad::set` 的 `clamp(hz, 10.0, sr * 0.49)`。
fn clamp_hz(hz: f64, rate: f64) -> f64 {
    hz.clamp(10.0, rate * 0.49)
}

/// RBJ 双二阶（direct form I），只留 Breadth 用得到的高通分支。
///
/// 系数公式和 C++ `dsp::Biquad` 的 `HighPass` 分支逐行对应，状态量 `x1/x2/y1/y2`
/// 也一样；`process` 末尾把小于 1e-20 的输出按 0 处理，防 denormal。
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
    /// C++ 的默认系数（直通）。
    const fn new() -> Self {
        Self {
            b0: 1.0,
            b1: 0.0,
            b2: 0.0,
            a1: 0.0,
            a2: 0.0,
            x1: 0.0,
            x2: 0.0,
            y1: 0.0,
            y2: 0.0,
        }
    }

    /// 2 阶高通（RBJ cookbook），Q = 0.7071 时是巴特沃斯响应。
    fn set_high_pass(&mut self, rate: f64, hz: f64, q: f64) {
        let hz = clamp_hz(hz, rate);
        let w = TAU * hz / rate;
        let (cw, sw) = (w.cos(), w.sin());
        // C++: alpha = sw / (2.0 * std::max(q, 0.05))
        let alpha = sw / (2.0 * q.max(0.05));
        // HighPass 分支的 nb0..na2
        let nb0 = (1.0 + cw) / 2.0;
        let nb1 = -(1.0 + cw);
        let nb2 = (1.0 + cw) / 2.0;
        let na0 = 1.0 + alpha;
        let na1 = -2.0 * cw;
        let na2 = 1.0 - alpha;
        self.b0 = nb0 / na0;
        self.b1 = nb1 / na0;
        self.b2 = nb2 / na0;
        self.a1 = na1 / na0;
        self.a2 = na2 / na0;
    }

    /// 清历史，不动系数。
    fn clear(&mut self) {
        self.x1 = 0.0;
        self.x2 = 0.0;
        self.y1 = 0.0;
        self.y2 = 0.0;
    }

    /// 直接 I 型，一个样点。
    fn process(&mut self, x: f64) -> f64 {
        let y = self.b0 * x + self.b1 * self.x1 + self.b2 * self.x2
            - self.a1 * self.y1
            - self.a2 * self.y2;
        self.x2 = self.x1;
        self.x1 = x;
        self.y2 = self.y1;
        self.y1 = y;
        if self.y1.abs() < 1e-20 {
            self.y1 = 0.0; // flush denormals
        }
        y
    }
}

/// 每样点参数平滑（约 10 ms），第一个值直接吸附。
///
/// 和 C++ `Smooth` 的 `next` 一模一样：没初始化时先 `snap(target)`，再走一步单极。
/// 吸附那一步保证 `Width = 0` 从第一个样点就是 0，不会漏侧面。
#[derive(Clone, Copy, Debug)]
struct Smooth {
    v: f64,
    a: f64,
    init: bool,
}

impl Smooth {
    /// C++ 的初值：`a = 0.995`（还没 `setRate` 时）。
    const fn new() -> Self {
        Self { v: 0.0, a: 0.995, init: false }
    }

    /// 按采样率算一极系数，时间常数取 [`SMOOTH_MS`]。
    fn set_rate(&mut self, rate: f64) {
        // C++ coefFor: exp(-1 / max(1, ms * 0.001 * sr))
        self.a = (-1.0 / (SMOOTH_MS * 0.001 * rate).max(1.0)).exp();
    }

    /// 直接落到目标值（第一次调用时用）。
    fn snap(&mut self, x: f64) {
        self.v = x;
        self.init = true;
    }

    /// 朝目标走一步，返回这一步的实际值。
    fn next(&mut self, target: f64) -> f64 {
        if !self.init {
            self.snap(target);
        }
        self.v = target + (self.v - target) * self.a;
        self.v
    }
}

/// Gridline mini pack 的 Breadth：中/侧宽度、中信号缩放、声像、侧信号低切。
///
/// 一个实例就是一路立体声效果；`process` 每次调用先按当前 `Mono Below` 更新高通系数
/// （和 C++ 一样每块都 `set`），再逐样点跑矩阵。
#[derive(Clone, Debug)]
pub struct Breadth {
    rate: f64,
    /// 侧信号的两只串联高通：`hp[0]` 先、`hp[1]` 后，合起来 24 dB/oct。
    hp: [Biquad; 2],
    /// Width 的平滑。
    width: Smooth,
    /// Mid 的平滑。
    mid: Smooth,
    /// 左声道声像增益的平滑。
    pan_l: Smooth,
    /// 右声道声像增益的平滑。
    pan_r: Smooth,
}

impl Default for Breadth {
    fn default() -> Self {
        Self::new(FALLBACK_RATE)
    }
}

impl Breadth {
    /// 按采样率建一个 Breadth。
    pub fn new(rate: f64) -> Self {
        let mut s = Self {
            rate: FALLBACK_RATE,
            hp: [Biquad::new(); 2],
            width: Smooth::new(),
            mid: Smooth::new(),
            pan_l: Smooth::new(),
            pan_r: Smooth::new(),
        };
        s.set_sample_rate(rate);
        s
    }

    /// 换采样率：清高通历史、重算四只平滑器的系数，并让它们下次重新吸附。
    ///
    /// 对应 C++ `Breadth::clear()`（其中 `s->setRate(sr_); s->init = false;`）。
    pub fn set_sample_rate(&mut self, rate: f64) {
        self.rate = if rate.is_finite() && rate > 0.0 {
            rate
        } else {
            FALLBACK_RATE
        };
        for b in &mut self.hp {
            b.clear();
        }
        for smooth in [&mut self.width, &mut self.mid, &mut self.pan_l, &mut self.pan_r] {
            smooth.set_rate(self.rate);
            smooth.init = false;
        }
    }

    /// 回到干净状态：高通清零，平滑器下次重新吸附到目标。
    ///
    /// 和 C++ 一样不把平滑器的 `v` 归零——下一次 `next` 会直接吸附，用户听不到滑音。
    pub fn reset(&mut self) {
        for b in &mut self.hp {
            b.clear();
        }
        for smooth in [&mut self.width, &mut self.mid, &mut self.pan_l, &mut self.pan_r] {
            smooth.init = false;
        }
    }

    /// 处理一块立体声。
    ///
    /// 参数就是 C++ `run()` 从 `PluginState` 里读出来的四个值加顺序：
    /// `width` 0..2、`mid` 0..1、`pan` -1..1、`mono_below` 0..400 Hz。
    pub fn process(
        &mut self,
        left: &mut [f32],
        right: &mut [f32],
        width: f64,
        mid: f64,
        pan: f64,
        mono_below: f64,
    ) {
        // C++: const bool lowMono = mono >= 20.0; if (lowMono) 每块都 set 两只高通
        let low_mono = mono_below >= MONO_ON_HZ;
        if low_mono {
            for b in &mut self.hp {
                b.set_high_pass(self.rate, mono_below, HP_Q);
            }
        }

        // C++: gl = pan > 0 ? 1.0 - pan : 1.0; gr = pan < 0 ? 1.0 + pan : 1.0
        let gain_l = if pan > 0.0 { 1.0 - pan } else { 1.0 };
        let gain_r = if pan < 0.0 { 1.0 + pan } else { 1.0 };

        for (l, r) in left.iter_mut().zip(right.iter_mut()) {
            // 先按输入算中/侧，再覆盖左右；C++ 也是先读 L[i] / R[i] 再写回
            let mut m = 0.5 * (f64::from(*l) + f64::from(*r));
            let mut s = 0.5 * (f64::from(*l) - f64::from(*r));
            if low_mono {
                // 两只串联：24 dB/oct。低切只作用在侧信号上
                // （C++ 是 hp_[1].process(hp_[0].process(S))，先从 hp_[0] 过）
                s = self.hp[0].process(s);
                s = self.hp[1].process(s);
            }
            s *= self.width.next(width);
            m *= self.mid.next(mid);
            *l = ((m + s) * self.pan_l.next(gain_l)) as f32;
            *r = ((m - s) * self.pan_r.next(gain_r)) as f32;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f64 = 48_000.0;

    /// 一段从 0 相位开始的正弦（峰值 `amp`）。
    fn sine(hz: f64, amp: f64, n: usize) -> Vec<f32> {
        let step = TAU * hz / RATE;
        (0..n).map(|i| (amp * (step * i as f64).sin()) as f32).collect()
    }

    /// 反向的一份，用来造纯侧信号。
    fn negated(x: &[f32]) -> Vec<f32> {
        x.iter().map(|v| -v).collect()
    }

    /// 从第 `from` 个样点起的峰值。
    fn peak(x: &[f32], from: usize) -> f32 {
        x[from..].iter().fold(0.0f32, |m, &v| m.max(v.abs()))
    }

    /// 从第 `from` 个样点起的侧信号峰值：0.5 * (L - R)。
    fn side_peak(l: &[f32], r: &[f32], from: usize) -> f32 {
        (from..l.len()).fold(0.0f32, |m, i| m.max((0.5 * (l[i] - r[i])).abs()))
    }

    /// 要求：Width 0 时左右完全一样（中/侧矩阵里 S 被乘成 0）。
    #[test]
    fn width_zero_collapses_to_mono() {
        let n = 4_800; // 100 ms
        let (mut l, mut r) = (sine(220.0, 0.4, n), sine(660.0, 0.3, n));
        let mut b = Breadth::new(RATE);
        b.process(&mut l, &mut r, 0.0, 1.0, 0.0, 0.0);

        for i in 0..n {
            assert_eq!(l[i], r[i], "第 {i} 个样点左右应完全一样（Width 0 = 单声道）");
        }
    }

    /// Gridline 官方测试的同款用例：反相输入（纯侧）在 Width 0 时被吃干净。
    #[test]
    fn width_zero_removes_a_pure_side_signal() {
        let n = 4_800;
        let l0 = sine(300.0, 0.3, n);
        let r0 = negated(&l0);
        let (mut l, mut r) = (l0, r0);
        let mut b = Breadth::new(RATE);
        b.process(&mut l, &mut r, 0.0, 1.0, 0.0, 0.0);

        assert!(peak(&l, 0) < 1e-7, "纯侧信号该被 Width 0 吃干净，残留 {}", peak(&l, 0));
        assert!(peak(&r, 0) < 1e-7, "纯侧信号该被 Width 0 吃干净，残留 {}", peak(&r, 0));
    }

    /// 要求：宽度最大（2.0）时侧信号增强——纯侧输入下侧信号正好翻倍。
    #[test]
    fn max_width_doubles_the_side_signal() {
        let n = 4_800;
        let l0 = sine(1_000.0, 0.2, n);
        let r0 = negated(&l0);
        let (mut l, mut r) = (l0, r0);
        let mut b = Breadth::new(RATE);
        b.process(&mut l, &mut r, 2.0, 1.0, 0.0, 0.0);

        let out = side_peak(&l, &r, 0);
        assert!((out - 0.4).abs() < 1e-5, "侧信号应从 0.2 翻倍到 0.4，实际 {out}");
    }

    /// Mono Below：低切只砍侧信号的低频，2 kHz 的侧面基本原样。
    #[test]
    fn mono_below_high_passes_only_the_side_signal() {
        let n = 9_600; // 200 ms，给高通充分稳定

        // 60 Hz 纯侧：200 Hz 的 24 dB/oct 低切下该压掉 40 dB 以上
        let l0 = sine(60.0, 0.3, n);
        let r0 = negated(&l0);
        let (mut l, mut r) = (l0, r0);
        let mut b = Breadth::new(RATE);
        b.process(&mut l, &mut r, 1.0, 1.0, 0.0, 200.0);
        let low = side_peak(&l, &r, 4_800);
        assert!(low < 0.3 * 0.02, "60 Hz 侧信号没被压掉，残留 {low}");

        // 2 kHz 纯侧：在 200 Hz 低切之上，几乎不动
        let l0 = sine(2_000.0, 0.3, n);
        let r0 = negated(&l0);
        let (mut l, mut r) = (l0, r0);
        let mut b = Breadth::new(RATE);
        b.process(&mut l, &mut r, 1.0, 1.0, 0.0, 200.0);
        let high = side_peak(&l, &r, 4_800);
        assert!((high - 0.3).abs() < 0.03, "2 kHz 侧信号被误伤，残留 {high}");
    }

    /// Mono Below < 20 Hz 就是关着：C++ 的开关阈值要抄对。
    #[test]
    fn mono_below_below_twenty_hz_is_off() {
        let n = 9_600;
        let l0 = sine(60.0, 0.3, n);
        let r0 = negated(&l0);
        let (mut l, mut r) = (l0, r0);
        let mut b = Breadth::new(RATE);
        b.process(&mut l, &mut r, 1.0, 1.0, 0.0, 19.0);

        let out = side_peak(&l, &r, 4_800);
        assert!((out - 0.3).abs() < 1e-3, "19 Hz 应等于不低切，侧信号 {out}");
    }

    /// 声像：往左打 50% 只衰减右声道，左声道不动（不是等功率）。
    #[test]
    fn pan_attenuates_the_opposite_channel_only() {
        let n = 2_400;
        let (mut l, mut r) = (vec![0.2f32; n], vec![0.2f32; n]);
        let mut b = Breadth::new(RATE);
        b.process(&mut l, &mut r, 1.0, 1.0, -0.5, 0.0);

        assert!((l[n - 1] - 0.2).abs() < 1e-6, "左声道该保持 0.2，实际 {}", l[n - 1]);
        assert!((r[n - 1] - 0.1).abs() < 1e-6, "右声道该衰减到 0.1，实际 {}", r[n - 1]);
    }
}
