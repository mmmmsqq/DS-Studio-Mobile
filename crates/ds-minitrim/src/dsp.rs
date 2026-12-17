//! Gridline "Mini Trim"（`gl.minitrim`）的增益 / 极性 DSP：直通增益 + 左右独立相位反转。
//!
//! 逐行对照 `src/packs/mini/mini_util_dsp.cpp` 里的 `class Trim`（第 8-24 行）：
//!
//! ```text
//! g  = 10^(Gain / 20)          // dB 先换成线性增益，平滑器平滑的是它，不是 dB
//! tl = FlipL ? -g : g          // 翻转 = 取负，也就是相位反转
//! tr = FlipR ? -g : g          // 两个声道各算各的目标值
//! L[i] = L[i] * smoothL.next(tl)
//! R[i] = R[i] * smoothR.next(tr)
//! ```
//!
//! 几个容易抄丢的细节：
//!
//! - 平滑器只对线性增益做一阶平滑（时间常数 5 ms，系数 `exp(-1 / (0.005 * sr))`），
//!   不是对 dB 平滑：这样增益扫动听起来是均匀的响度变化，而不是 dB 线性、响度非线性的滑音。
//! - 刚 `new` / `set_sample_rate` / `reset` 之后，第一次调用直接吸附到目标值（C++ `Smooth::init = false`
//!   的行为）。所以插件刚加载、或者参数冷不丁跳到 -36 dB 时，第一个样点就是对的增益
//!   那一块增益没有滑音；只有之后参数再变才走 5 ms 的指数过渡。
//! - 翻转是简单的取负，和 -g 一样落在同一个平滑器上：反相和增益变化共用一条平滑轨迹，
//!   不会出现"先变增益、再变相位"的两段式。
//! - 左右两只平滑器完全独立，左右增益 / 极性互不影响（C++ 就是 `g_[0]` / `g_[1]`）。
//!
//! 内部全程 f64，进出是 f32；没有 unsafe，`process` 里不分配内存、不加锁、不碰全局状态，
//! 也不用 `unwrap` / `panic`——采样率为 0 或参数是 NaN 时都只是退化成安全值。

/// 宿主没给采样率（或给了 0 / NaN）时的兜底，和别的 ds-* crate 一致。
const FALLBACK_RATE: f64 = 48_000.0;

/// 一阶平滑的时间常数（毫秒）：系数 `exp(-1 / (0.005 * sr))`。
const SMOOTH_MS: f64 = 5.0;

/// Gain 的下限（dB），照抄 C++ `ParamDesc` 的 `-36..36`。
pub const MIN_DB: f64 = -36.0;

/// Gain 的上限（dB）。
pub const MAX_DB: f64 = 36.0;

/// dB 换成线性增益：`10^(db / 20)`。
///
/// -36 dB → 约 0.0158，0 dB → 1，+36 dB → 约 63.1。
fn db_to_linear(db: f64) -> f64 {
    10f64.powf(db / 20.0)
}

/// 每样点参数平滑（一阶单极，时间常数 [`SMOOTH_MS`]），第一个值直接吸附。
///
/// 和 C++ `Smooth` 的 `next` 一模一样：没初始化时先 `snap(target)` 再走一步，
/// 所以首个样点恰好等于目标值，之后的样点才是指数过渡。
#[derive(Clone, Copy, Debug)]
struct Smooth {
    /// 平滑器当前值（线性增益，可为负——反相时就是负的）。
    v: f64,
    /// 一极系数，`set_rate` 之前保留 C++ 的初值 0.995。
    a: f64,
    /// 是否已经吸附过；`false` 时下一次 `next` 会直接跳到目标值。
    init: bool,
}

impl Smooth {
    /// C++ 的默认状态：`v = 0`、`a = 0.995`、没初始化。
    const fn new() -> Self {
        Self { v: 0.0, a: 0.995, init: false }
    }

    /// 按采样率重算一极系数。
    ///
    /// `rate` 必须是已经校验过的正有限值（[`Trim::set_sample_rate`] 负责）。
    /// `.max(1.0)` 照抄 C++ `coefFor`，避免采样率极低时指数炸成 0。
    fn set_rate(&mut self, rate: f64) {
        let tau = (SMOOTH_MS * 0.001 * rate).max(1.0);
        let a = (-1.0 / tau).exp();
        // 指数只有在 tau 非有限时才可能给出怪值，兜底成"不动"。
        self.a = if a.is_finite() { a.clamp(0.0, 1.0) } else { 0.995 };
    }

    /// 直接落到目标值，并标记已初始化。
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

/// Gridline mini pack 的 Trim：一个立体声增益级，外加左右独立的相位反转。
///
/// 一个实例就是一路立体声效果。状态只有采样率和两只平滑器，`process` 每次按当前参数
/// 现算目标增益，逐样点乘上去。
#[derive(Clone, Debug)]
pub struct Trim {
    /// 当前采样率（已校验，永远是正有限值）。
    rate: f64,
    /// 左右声道各自的平滑器；`g[0]` 是左，`g[1]` 是右（对应 C++ 的 `g_[0]` / `g_[1]`）。
    g: [Smooth; 2],
}

impl Default for Trim {
    fn default() -> Self {
        Self::new()
    }
}

impl Trim {
    /// 建一个 Trim，采样率先按 [`FALLBACK_RATE`] 算；宿主随后会调 [`Trim::set_sample_rate`]。
    pub fn new() -> Self {
        let mut s = Self { rate: FALLBACK_RATE, g: [Smooth::new(); 2] };
        s.set_sample_rate(FALLBACK_RATE);
        s
    }

    /// 换采样率：重算两只平滑器的系数，并让它们下次重新吸附。
    ///
    /// 对应 C++ `Trim::clear()` 里的 `g.setRate(sr_); g.init = false;`。
    /// 0、负数、NaN、无穷都当"没给"，退回 [`FALLBACK_RATE`]，于是除零永远不可能发生。
    pub fn set_sample_rate(&mut self, rate: f64) {
        self.rate = if rate.is_finite() && rate > 0.0 {
            rate
        } else {
            FALLBACK_RATE
        };
        for smooth in &mut self.g {
            smooth.set_rate(self.rate);
            smooth.init = false;
        }
    }

    /// 回到干净状态：两只平滑器下次重新吸附到目标增益。
    ///
    /// 和 C++ 一样不把平滑器的 `v` 归零——下一次 `next` 会直接吸附，用户听不到滑音。
    pub fn reset(&mut self) {
        for smooth in &mut self.g {
            smooth.init = false;
        }
    }

    /// 处理一块立体声。
    ///
    /// 参数就是 C++ `run()` 从 `PluginState` 里读出来的三个值加顺序：
    ///
    /// - `gain_db`：-36..36 dB，超出范围夹回来，NaN / 无穷当 0 dB；
    /// - `flip_left` / `flip_right`：`true` 时该声道取负（相位反转）。
    ///
    /// 两个切片长度不一致时按短的处理（C++ 用同一个 `n`，这里不越界）。
    pub fn process(
        &mut self,
        left: &mut [f32],
        right: &mut [f32],
        gain_db: f64,
        flip_left: bool,
        flip_right: bool,
    ) {
        // C++: const double g = dbg(pv(s, trim::Gain)); —— dB 只在每块开头换一次线性增益
        let db = if gain_db.is_finite() {
            gain_db.clamp(MIN_DB, MAX_DB)
        } else {
            0.0 // 参数坏了就直通，别让整条链变静音或变 NaN
        };
        let g = db_to_linear(db);
        // C++: tl = pb(FlipL) ? -g : g, tr = pb(FlipR) ? -g : g
        let target_l = if flip_left { -g } else { g };
        let target_r = if flip_right { -g } else { g };

        for (l, r) in left.iter_mut().zip(right.iter_mut()) {
            // C++: L[i] = L[i] * g_[0].next(tl); R[i] = R[i] * g_[1].next(tr)
            let gl = self.g[0].next(target_l);
            let gr = self.g[1].next(target_r);
            *l = (f64::from(*l) * gl) as f32;
            *r = (f64::from(*r) * gr) as f32;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f64 = 48_000.0;

    /// 0 dB 就是原样直通，第一个样点也一样（整块不改动）。
    #[test]
    fn unity_gain_is_bit_exact() {
        let mut t = Trim::new();
        t.set_sample_rate(RATE);
        let mut l = vec![0.5f32, -0.25, 1.0];
        let mut r = vec![0.1f32, 0.3, -0.7];
        t.process(&mut l, &mut r, 0.0, false, false);
        assert_eq!(l, vec![0.5, -0.25, 1.0]);
        assert_eq!(r, vec![0.1, 0.3, -0.7]);
    }

    /// 首块直接吸附：+6 dB 的第一个样点就是精确的线性增益，没有滑音。
    #[test]
    fn the_first_block_snaps_to_the_target_gain() {
        let mut t = Trim::new();
        t.set_sample_rate(RATE);
        let mut l = vec![0.5f32];
        let mut r = vec![0.5f32];
        t.process(&mut l, &mut r, 6.0, false, false);
        let g = 10f64.powf(6.0 / 20.0) as f32;
        assert!((l[0] - 0.5 * g).abs() < 1e-6);
        assert!((r[0] - 0.5 * g).abs() < 1e-6);
    }

    /// 翻转 = 取负，且左右独立：只反右声道时左声道一点不动。
    #[test]
    fn flip_negates_only_the_selected_channel() {
        let mut t = Trim::new();
        t.set_sample_rate(RATE);
        let mut l = vec![0.5f32, -0.25];
        let mut r = vec![0.5f32, -0.25];
        t.process(&mut l, &mut r, 0.0, false, true);
        assert_eq!(l, vec![0.5, -0.25]);
        assert_eq!(r, vec![-0.5, 0.25]);

        // 两边都翻：等于整体反相
        let mut t = Trim::new();
        t.set_sample_rate(RATE);
        let mut l = vec![0.5f32];
        let mut r = vec![0.5f32];
        t.process(&mut l, &mut r, 0.0, true, true);
        assert_eq!((l[0], r[0]), (-0.5, -0.5));
    }

    /// 参数在块之间变化时才平滑：第二块的第一个样点落在新旧增益之间，之后收敛到新值。
    #[test]
    fn a_gain_change_glides_instead_of_jumping() {
        let n = 4_800; // 100 ms，5 ms 时间常数的 20 倍
        let mut t = Trim::new();
        t.set_sample_rate(RATE);

        // 第一块 0 dB：吸附到 1.0
        let mut l = vec![1.0f32; 1];
        let mut r = vec![1.0f32; 1];
        t.process(&mut l, &mut r, 0.0, false, false);
        assert_eq!(l[0], 1.0);

        // 第二块 -20 dB：第一个样点还在 1.0 附近，最后一个样点已经到 0.1
        let mut l = vec![1.0f32; n];
        let mut r = vec![1.0f32; n];
        t.process(&mut l, &mut r, -20.0, false, false);

        let target = 0.1f32;
        assert!(l[0] > 0.99, "不应瞬跳，实际 {}", l[0]);
        assert!(l[0] > l[1] && l[1] > l[2], "应单调下滑");
        assert!((l[n - 1] - target).abs() < 1e-6, "应已收敛到 0.1，实际 {}", l[n - 1]);
        // 左右两只平滑器轨迹一致
        for i in 0..n {
            assert!((l[i] - r[i]).abs() < 1e-9);
        }
    }

    /// reset 之后重新吸附：下一块的第一个样点就是新目标值。
    #[test]
    fn reset_snaps_again() {
        let mut t = Trim::new();
        t.set_sample_rate(RATE);
        let mut l = vec![1.0f32; 3];
        let mut r = vec![1.0f32; 3];
        t.process(&mut l, &mut r, 0.0, false, false);

        t.reset();
        let mut l = vec![1.0f32; 3];
        let mut r = vec![1.0f32; 3];
        t.process(&mut l, &mut r, -6.0, false, false);
        let g = 10f64.powf(-6.0 / 20.0) as f32;
        assert!((l[0] - g).abs() < 1e-6, "reset 后应直接到目标，实际 {}", l[0]);
    }

    /// 采样率 0 / NaN 与坏增益都安全：不除零、不产生 NaN，只是退化成直通或 0 dB。
    #[test]
    fn degenerate_rates_and_gains_are_safe() {
        let mut t = Trim::new();
        t.set_sample_rate(0.0);
        t.process(&mut [0.5f32][..], &mut [0.5f32][..], 0.0, false, false);

        let mut t = Trim::new();
        t.set_sample_rate(f64::NAN);
        let mut l = vec![0.25f32; 8];
        let mut r = vec![-0.25f32; 8];
        t.process(&mut l, &mut r, f64::NAN, true, false);
        for v in l.iter().chain(r.iter()) {
            assert!(v.is_finite(), "出现非有限值：{v}");
        }
    }

    /// 超出范围与坏值都夹回来：+100 dB 当成 +36 dB。
    #[test]
    fn out_of_range_gain_is_clamped() {
        let mut t = Trim::new();
        t.set_sample_rate(RATE);
        let mut l = vec![1.0f32];
        let mut r = vec![1.0f32];
        t.process(&mut l, &mut r, 100.0, false, false);
        let g = 10f64.powf(MAX_DB / 20.0) as f32;
        assert!((l[0] - g).abs() < 1e-3, "+100 dB 应夹到 +36 dB，实际 {}", l[0]);
    }
}
