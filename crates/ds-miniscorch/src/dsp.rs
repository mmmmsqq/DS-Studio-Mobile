//! DS Mini Scorch 的 DSP：Gridline 0.7.9 `src/packs/mini/mini_tone_dsp.cpp` 里 `class Scorch`
//! 的逐行移植。基础件 `Smooth` 来自 `src/packs/mini/mini_rt.h`，`DcBlock` / `flushd` / `kPi`
//! 来自 `src/engine/Dsp.h` 与 `mini_rt.h`。
//!
//! 信号链（每个声道独立跑一遍）：
//!
//! ```text
//! v0 = flavour(x * dg)              // 输入先被 drive 推大，再过 Flavour 的饱和曲线
//! v3 = v0 - ic2
//! v1 = a1*ic1 + a2*v3               // 状态变量滤波器（TPT/ZDF SVF），k = 1/Q
//! v2 = ic2 + a2*ic1 + a3*v3
//! ic1 = 2*v1 - ic1                  // 状态更新（梯形积分）
//! ic1 /= 1 + tame*|ic1|             // 带内状态随 drive 饱和：这是 Scorch 的"辣味"
//! ic2 = 2*v2 - ic2
//! hp = v0 - k*v1 - v2
//! y  = { v2 | v1 | hp | v2+hp }     // Low pass / Band pass / High pass / Notch
//! if Flavour == Hot { y = DcBlock(y) }   // 非对称曲线带直流，只有 Hot 补一只 5 Hz 高通
//! out = x*(1-wet) + y*comp*wet      // comp = 1/(1+3*drive)，drive 越大补得越多
//! ```
//!
//! 几个容易抄丢的细节：
//!
//! - `dg = 1 + 15*drive`、`comp = 1/(1+3*drive)`、`tame = 0.08*drive`，三个系数都只在块首算一次；
//! - `ic1` 除以 `1 + tame*|ic1|` 时用的是**刚更新过**的 `ic1`（C++ 先 `flushd(2*v1 - ic1)` 再除），
//!   `ic2` 不参与这条饱和；
//! - 截止频率用 20 ms 的单极平滑器（`Smooth::setRate(sr, 20)`），Mix 用默认 10 ms；
//! - 截止频率夹在 `20 .. sr*0.45`，Q 下限夹到 0.5（`k = 1/max(0.5, Q)`）；
//! - Flavour 四条曲线照 C++ 原样：Soft `tanh(x)`、Hot `tanh(x+0.3)-0.29131261`、Fold `sin(x)`、
//!   Lean `x/(1+|x|)`；
//! - 全程 f64，只在写回时 `as f32`；没有 `unsafe`，`process` 里不分配内存、不加锁。

use std::f64::consts::PI;

/// 宿主没给采样率时的兜底（C++ `MiniFx` 的 `c.sampleRate > 0 ? : 48000`）。
const FALLBACK_RATE: f64 = 48_000.0;

/// `Smooth::setRate(sr_)` 的默认时间常数（毫秒）。
const SMOOTH_MS: f64 = 10.0;

/// 截止频率平滑器的时间常数：C++ 的 `fc_.setRate(sr_, 20)`。
const CUTOFF_SMOOTH_MS: f64 = 20.0;

/// Hot 曲线后面那只直流阻断的低频拐点：C++ `DcBlock::setFreq(sr_)` 的默认 `hz = 5.0`。
const DC_BLOCK_HZ: f64 = 5.0;

/// `mini_rt.h` 的 `flushd`：小于 1e-20 的数值直接按 0 处理，防 denormal。
fn flushd(x: f64) -> f64 {
    if x.abs() < 1e-20 { 0.0 } else { x }
}

/// `mini_rt.h` 的 `coefFor(sr, ms)`：一阶平滑器的系数。
///
/// 时间常数短于一个采样时按一个采样算，免得系数变成 0 或负数。
fn coef_for(rate: f64, ms: f64) -> f64 {
    (-1.0 / (ms * 0.001 * rate).max(1.0)).exp()
}

/// `mini_rt.h` 的 `Smooth`：逐样本一阶参数平滑器，第一次取目标值时直接落位。
#[derive(Clone, Copy, Debug)]
struct Smooth {
    v: f64,
    a: f64,
    init: bool,
}

impl Smooth {
    /// C++ 的默认状态：`v = 0`、`a = 0.995`、`init = false`。
    const fn new() -> Self {
        Self { v: 0.0, a: 0.995, init: false }
    }

    /// 按采样率算一极系数。
    fn set_rate(&mut self, rate: f64, ms: f64) {
        self.a = coef_for(rate, ms);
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

/// `Dsp.h` 的 `DcBlock`：一阶直流阻断，只给 Hot 曲线用。
#[derive(Clone, Copy, Debug)]
struct DcBlock {
    x1: f64,
    y1: f64,
    r: f64,
}

impl DcBlock {
    /// C++ 的默认 `r = 0.9993`（还没 `setFreq` 时）。
    const fn new() -> Self {
        Self { x1: 0.0, y1: 0.0, r: 0.9993 }
    }

    /// `r = exp(-2*pi*hz/sr)`。
    fn set_freq(&mut self, rate: f64, hz: f64) {
        self.r = (-2.0 * PI * hz / rate).exp();
    }

    /// 一个样点：`y = x - x1 + r*y1`，`y1` 小于 1e-20 时归零。
    fn process(&mut self, x: f64) -> f64 {
        let y = x - self.x1 + self.r * self.y1;
        self.x1 = x;
        self.y1 = if y.abs() < 1e-20 { 0.0 } else { y };
        y
    }

    /// 清历史，不动系数。
    fn reset(&mut self) {
        self.x1 = 0.0;
        self.y1 = 0.0;
    }
}

/// C++ `mini_tone_dsp.cpp` 文件内的 `flavour(int f, double x)`，四条曲线逐行照抄。
fn flavour_curve(f: i32, x: f64) -> f64 {
    match f {
        1 => (x + 0.3).tanh() - 0.291_312_61, // Hot：非对称（减掉 tanh(0.3) 的直流）
        2 => x.sin(),                         // Fold
        3 => x / (1.0 + x.abs()),             // Lean
        _ => x.tanh(),                        // Soft
    }
}

/// Gridline mini pack 的 Scorch：带驱动和饱和的 SVF 多模滤波器。
///
/// 一个实例就是一路立体声效果。参数在 `process` 开头读一次（对应 C++ `run()` 开头），
/// 滤波器系数每块算一次，截止频率和 Mix 逐样本平滑。
#[derive(Clone, Debug)]
pub struct Scorch {
    rate: f64,
    /// 两个梯形积分状态，左右声道各一份。
    ic1: [f64; 2],
    ic2: [f64; 2],
    /// Hot 曲线的直流阻断，左右声道各一份。
    dc: [DcBlock; 2],
    /// 截止频率平滑（20 ms）。
    fc: Smooth,
    /// 干湿比平滑（10 ms）。
    mix: Smooth,
}

impl Default for Scorch {
    fn default() -> Self {
        Self::new(FALLBACK_RATE)
    }
}

impl Scorch {
    /// 按采样率建一个 Scorch，状态全清、平滑器下次重新吸附。
    pub fn new(rate: f64) -> Self {
        let mut s = Self {
            rate: FALLBACK_RATE,
            ic1: [0.0; 2],
            ic2: [0.0; 2],
            dc: [DcBlock::new(); 2],
            fc: Smooth::new(),
            mix: Smooth::new(),
        };
        s.set_sample_rate(rate);
        s
    }

    /// 换采样率：清积分状态和直流阻断，重算平滑器系数，让它们下次重新吸附。
    ///
    /// 对应 C++ `Scorch::clear()`（`ic1_[0] = ... = 0`、`d.reset(); d.setFreq(sr_);`、
    /// `fc_.setRate(sr_, 20); mix_.setRate(sr_); fc_.init = mix_.init = false;`）。
    pub fn set_sample_rate(&mut self, rate: f64) {
        self.rate = if rate.is_finite() && rate > 0.0 {
            rate
        } else {
            FALLBACK_RATE
        };
        self.ic1 = [0.0; 2];
        self.ic2 = [0.0; 2];
        for d in &mut self.dc {
            d.reset();
            d.set_freq(self.rate, DC_BLOCK_HZ);
        }
        self.fc.set_rate(self.rate, CUTOFF_SMOOTH_MS);
        self.mix.set_rate(self.rate, SMOOTH_MS);
        self.fc.init = false;
        self.mix.init = false;
    }

    /// 回到干净状态：积分器、直流阻断清零，平滑器下次重新吸附。
    ///
    /// 和 C++ `clear()` 一样不把平滑器的 `v` 归零——下一次 `next` 会直接吸附到目标，
    /// 不会重新滑一遍。
    pub fn reset(&mut self) {
        self.ic1 = [0.0; 2];
        self.ic2 = [0.0; 2];
        for d in &mut self.dc {
            d.reset();
        }
        self.fc.init = false;
        self.mix.init = false;
    }

    /// 处理一块立体声。
    ///
    /// 参数的顺序就是 C++ `namespace scorch { enum { Type, Cutoff, Q, Drive, Flavour, Mix } }`：
    /// `filter_type` 0..3（Low pass / Band pass / High pass / Notch）、`cutoff` Hz、`q`、
    /// `drive` 0..1、`flavour` 0..3（Soft / Hot / Fold / Lean）、`mix` 0..1。
    #[allow(clippy::too_many_arguments)]
    pub fn process(
        &mut self,
        left: &mut [f32],
        right: &mut [f32],
        filter_type: i32,
        cutoff: f64,
        q: f64,
        drive: f64,
        flavour: i32,
        mix: f64,
    ) {
        // C++ 在 run() 开头一次性取参数并夹好。
        let ty = filter_type.clamp(0, 3);
        let fl = flavour.clamp(0, 3);
        let target = cutoff.clamp(20.0, self.rate * 0.45);
        let k = 1.0 / q.max(0.5);
        let drive = drive.clamp(0.0, 1.0);
        let dg = 1.0 + drive * 15.0;
        let comp = 1.0 / (1.0 + drive * 3.0);
        let tame = 0.08 * drive;

        let frames = left.len().min(right.len());
        for i in 0..frames {
            // C++：g = tan(kPi * fc_.next(target) / sr_)，wet = mix_.next(mixT)
            let g = (PI * self.fc.next(target) / self.rate).tan();
            let wet = self.mix.next(mix);
            let a1 = 1.0 / (1.0 + g * (g + k));
            let a2 = g * a1;
            let a3 = g * a2;

            for (c, buf) in [&mut left[i], &mut right[i]].into_iter().enumerate() {
                let x = f64::from(*buf);
                // v0 = flavour(fl, x * dg)
                let v0 = flavour_curve(fl, x * dg);
                // TPT SVF 的三个中间量
                let v3 = v0 - self.ic2[c];
                let v1 = a1 * self.ic1[c] + a2 * v3;
                let v2 = self.ic2[c] + a2 * self.ic1[c] + a3 * v3;
                // 状态更新；带内状态随 drive 饱和（C++ 只压 ic1，不压 ic2）
                let mut n1 = flushd(2.0 * v1 - self.ic1[c]);
                n1 /= 1.0 + tame * n1.abs();
                self.ic1[c] = n1;
                self.ic2[c] = flushd(2.0 * v2 - self.ic2[c]);
                // 四种取法：Low pass / Band pass / High pass / Notch
                let hp = v0 - k * v1 - v2;
                let mut y = match ty {
                    0 => v2,
                    1 => v1,
                    2 => hp,
                    _ => v2 + hp,
                };
                // 只有 Hot 曲线带直流，需要补一只 5 Hz 高通
                if fl == 1 {
                    y = self.dc[c].process(y);
                }
                // 干湿混合，wet 由 10 ms 平滑器给出
                *buf = (x * (1.0 - wet) + y * comp * wet) as f32;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f64 = 48_000.0;

    /// 一段从 0 相位开始、峰值 `amp` 的正弦。
    fn sine(hz: f64, amp: f64, n: usize) -> Vec<f32> {
        let step = 2.0 * PI * hz / RATE;
        (0..n).map(|i| (amp * (step * i as f64).sin()) as f32).collect()
    }

    /// 从第 `from` 个样点起的峰值。
    fn peak(x: &[f32], from: usize) -> f32 {
        x[from..].iter().fold(0.0f32, |m, &v| m.max(v.abs()))
    }

    /// 四条饱和曲线逐点对照 C++ 的 `flavour`。
    #[test]
    fn flavour_curves_match_the_cpp() {
        assert!((flavour_curve(0, 0.5) - 0.5f64.tanh()).abs() < 1e-15);
        assert!((flavour_curve(1, 0.5) - ((0.8f64).tanh() - 0.291_312_61)).abs() < 1e-15);
        assert!((flavour_curve(2, 1.2) - 1.2f64.sin()).abs() < 1e-15);
        assert!((flavour_curve(3, -2.0) - (-2.0 / 3.0)).abs() < 1e-15);
        // Hot 在 0 处必须是 0：减掉的 0.29131261 就是 tanh(0.3) 的直流（C++ 只写到 8 位小数，
        // 残差 ~2.5e-9）。
        assert!(flavour_curve(1, 0.0).abs() < 1e-8);
        // 未知档位退回 Soft，和 C++ 的 default 分支一样。
        assert!((flavour_curve(9, 0.5) - 0.5f64.tanh()).abs() < 1e-15);
    }

    /// Mix = 0 是逐样本原样直通（C++ `x*(1-wet) + y*comp*wet`）。
    #[test]
    fn mix_zero_is_a_bit_exact_passthrough() {
        let n = 1_024;
        let src: Vec<f32> = (0..n)
            .map(|i| ((i as f64 * 0.037).sin() * 0.9) as f32)
            .collect();
        let (mut l, mut r) = (src.clone(), src.clone());
        let mut s = Scorch::new(RATE);
        // 故意用最凶的参数：任意档位、任意 drive 都不能漏一点湿声
        s.process(&mut l, &mut r, 2, 300.0, 12.0, 1.0, 2, 0.0);
        for i in 0..n {
            assert_eq!(l[i], src[i], "第 {i} 个样点左声道被 Mix 0 改动了");
            assert_eq!(r[i], src[i], "第 {i} 个样点右声道被 Mix 0 改动了");
        }
    }

    /// Low pass 过直流：稳态增益 1，输出就是 tanh(输入)。
    #[test]
    fn low_pass_passes_dc_at_unity() {
        let n = 48_000;
        let dc = 0.1f32;
        let (mut l, mut r) = (vec![dc; n], vec![dc; n]);
        let mut s = Scorch::new(RATE);
        s.process(&mut l, &mut r, 0, 200.0, 0.9, 0.0, 0, 1.0);
        let want = 0.1f64.tanh() as f32;
        assert!(
            (l[n - 1] - want).abs() < 1e-6,
            "Low pass 直流应到 tanh(0.1) = {want}，实际 {}",
            l[n - 1]
        );
        assert_eq!(l[n - 1], r[n - 1], "左右声道应各自算、结果一致");
    }

    /// High pass 挡直流：一秒钟后只剩 0。
    #[test]
    fn high_pass_blocks_dc() {
        let n = 48_000;
        let (mut l, mut r) = (vec![0.1f32; n], vec![0.1f32; n]);
        let mut s = Scorch::new(RATE);
        s.process(&mut l, &mut r, 2, 200.0, 0.9, 0.0, 0, 1.0);
        assert!(peak(&l, n - 128) < 1e-6, "High pass 直流残留 {}", peak(&l, n - 128));
    }

    /// 四种类型各走各的输出：Low pass 留低频、High pass 留高频、Notch 挖掉中心、Band pass 只留中段。
    #[test]
    fn the_four_types_shape_the_tone_as_expected() {
        let n = 48_000;
        let run = |ty: i32, hz: f64| {
            let (mut l, mut r) = (sine(hz, 0.2, n), sine(hz, 0.2, n));
            let mut s = Scorch::new(RATE);
            s.process(&mut l, &mut r, ty, 1_000.0, 0.9, 0.0, 0, 1.0);
            peak(&l, n - 4_800)
        };
        // 截止/中心都在 1 kHz：100 Hz 与 10 kHz 是两侧的对照点
        let (lp_low, hp_low) = (run(0, 100.0), run(2, 100.0));
        let (lp_high, hp_high) = (run(0, 10_000.0), run(2, 10_000.0));
        assert!(lp_low > 0.15, "Low pass 该放过 100 Hz，实际 {lp_low}");
        assert!(hp_low < 0.02, "High pass 该挡住 100 Hz，实际 {hp_low}");
        assert!(lp_high < 0.02, "Low pass 该挡住 10 kHz，实际 {lp_high}");
        assert!(hp_high > 0.15, "High pass 该放过 10 kHz，实际 {hp_high}");

        // 中心频率上：Band pass 有 Q 倍的峰（Q=0.9），Notch 挖掉基波
        let (bp_mid, notch_mid) = (run(1, 1_000.0), run(3, 1_000.0));
        assert!(bp_mid > 0.1, "Band pass 该放过中心频率，实际 {bp_mid}");
        assert!(notch_mid < 0.02, "Notch 应挖掉 1 kHz 基波，残留 {notch_mid}");
    }

    /// 只有 Hot 曲线挂直流阻断：同样直流输入，Soft 留住 tanh(0.1)，Hot 被拉到 0。
    #[test]
    fn only_hot_flavour_is_dc_blocked() {
        let n = 48_000;
        let run = |fl: i32| {
            let (mut l, mut r) = (vec![0.1f32; n], vec![0.1f32; n]);
            let mut s = Scorch::new(RATE);
            s.process(&mut l, &mut r, 0, 200.0, 0.9, 0.0, fl, 1.0);
            l[n - 1]
        };
        let soft = run(0);
        let hot = run(1);
        assert!((soft - 0.1f64.tanh() as f32).abs() < 1e-6, "Soft 该留住直流，实际 {soft}");
        assert!(hot.abs() < 1e-3, "Hot 的直流该被 5 Hz 高通吃掉，实际 {hot}");
    }

    /// Drive 夹在 0..1：超出上下限的输出与端点是逐位相同的。
    #[test]
    fn drive_is_clamped_to_zero_and_one() {
        let n = 2_048;
        let run = |drive: f64| {
            let (mut l, mut r) = (sine(440.0, 0.5, n), sine(440.0, 0.5, n));
            let mut s = Scorch::new(RATE);
            s.process(&mut l, &mut r, 3, 900.0, 3.0, drive, 2, 1.0);
            l
        };
        assert_eq!(run(2.0), run(1.0), "Drive > 1 应与 1 完全一样");
        assert_eq!(run(-1.0), run(0.0), "Drive < 0 应与 0 完全一样");
    }

    /// 截止频率夹在 sr*0.45：给个荒唐的值也不能炸（NaN / inf / 无界）。
    #[test]
    fn cutoff_above_nyquist_is_clamped() {
        let n = 4_800;
        let (mut l, mut r) = (sine(440.0, 0.5, n), sine(440.0, 0.5, n));
        let mut s = Scorch::new(RATE);
        s.process(&mut l, &mut r, 0, 1.0e9, 0.9, 0.0, 0, 1.0);
        assert!(l.iter().all(|v| v.is_finite()), "输出里有 NaN / inf");
        assert!(peak(&l, 0) <= 1.0, "夹到 Nyquist 以下后不该无界：{}", peak(&l, 0));
    }

    /// reset 之后状态清零：再接静音，输出必须正好是 0。
    #[test]
    fn reset_clears_the_filter_state() {
        let n = 2_400;
        let mut s = Scorch::new(RATE);
        let (mut l, mut r) = (vec![0.7f32; n], vec![0.7f32; n]);
        s.process(&mut l, &mut r, 3, 800.0, 4.0, 0.5, 0, 1.0);
        s.reset();
        let (mut l, mut r) = (vec![0.0f32; 64], vec![0.0f32; 64]);
        s.process(&mut l, &mut r, 3, 800.0, 4.0, 0.5, 0, 1.0);
        assert!(l.iter().all(|v| *v == 0.0), "reset 后静音输入应输出 0：{l:?}");
        assert!(r.iter().all(|v| *v == 0.0), "reset 后静音输入应输出 0：{r:?}");
    }
}
