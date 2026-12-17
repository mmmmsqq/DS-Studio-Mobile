//! DS Retro Color 的 DSP：前级饱和 → 位深量化 → tilt 音色 → LCG 底噪 → 干湿混合。
//!
//! 信号链（左右声道各走一遍，两边状态互不影响）：
//!
//! ```text
//! x  = tanh(gain * in)                     gain = 1 + 6 * drive/100
//! x  = round(x / step) * step              step = 2^-bits，bits = 16 - crush/100 * 12（16 → 4 bit）
//! lp += a * (x - lp)                       a = 一阶低通的系数，固定 1.2 kHz 的拐点
//! hp  = x - lp                             和低通互补：lp + hp 恰好是（量化后的）原信号
//! x  = lp * (1 - tilt) + hp * (1 + tilt)   tilt = 0.85 * (tone/100)^1.5
//! x += noise * 1e-4 * LCG(-1..1)           每声道一条 LCG，左右种子不同
//! out = in * (1 - mix) + x * mix
//! ```
//!
//! 几个要点：
//!
//! - 低通只留一个状态量，高通直接拿 `x - lp` 减出来，所以两者严格互补。`tone = 0` 时 `tilt = 0`，
//!   两路都以 1 倍相加，正好还原成原信号——「全 0 + Mix 100 %」因此是直通的，只剩 16 bit 量化
//!   那点误差。tone 越大，低通分量越少、高通分量越多，声音越亮。
//! - 量化步长就是 `2^-bits`：crush = 0 是 16 bit（步长 1/65536），crush = 100 是 4 bit（步长
//!   1/16），中间线性插值，所以台阶随 crush 变粗。
//! - 底噪幅度是 `noise * 1e-4`（noise 是 0..100 的百分数，最大 1e-2）。LCG 取高 24 位当小数，
//!   输出 -1..1；左右用不同种子，两声道不相关。noise = 0 时一个样点都不动。
//! - 内部全程 f64，进出都是 f32；实时路径不分配内存，没有 `unsafe`，也没有 `unwrap` / `panic`。
//!   采样率是 0 / 负数 / 非有限值时退回 48 kHz；五个参数都是 0..100 的百分数，越界 / NaN 一律
//!   夹回范围。
//! - 输进来不是有限数（inf / NaN）的样点一律当 0，干声那一路也一样；低通状态与输出又各过一遍
//!   `is_finite`，所以坏值不会一直传染下去。

use std::f64::consts::TAU;

/// 宿主给了 0 / 负数 / NaN 时的兜底采样率。
const FALLBACK_RATE: f64 = 48_000.0;

/// tilt 的固定拐点：低通在这里 -3 dB，低通与高通在此对半。
const TILT_HZ: f64 = 1_200.0;

/// tone = 100 时高通最多比低通多出来的那一段（增益 0.15 / 1.85）。
const MAX_TILT: f64 = 0.85;

/// tone 的曲线指数：小 tone 变化更细腻，接近 100 时才明显变亮。
const TILT_CURVE: f64 = 1.5;

/// crush = 0 与 crush = 100 的位深。
const MAX_BITS: f64 = 16.0;
const MIN_BITS: f64 = 4.0;

/// 底噪的幅度系数：幅度 = noise * 1e-4。
const NOISE_SCALE: f64 = 1.0e-4;

/// LCG 的两个常数（Numerical Recipes）。
const LCG_MUL: u32 = 1_664_525;
const LCG_ADD: u32 = 1_013_904_223;

/// 左右声道各自的初始种子：不一样，底噪才不相关。
const SEED: [u32; 2] = [0x1234_5678, 0x9E37_79B9];

/// 一块内不变的系数，算好一次，整个块里复用。
#[derive(Clone, Copy, Debug)]
struct Shape {
    /// 前级增益：1 + 6 * drive/100。
    gain: f64,
    /// 量化步长：2^-bits。
    step: f64,
    /// tilt 的两条增益：低通乘 `lo`，高通乘 `hi`。
    lo: f64,
    hi: f64,
    /// 底噪幅度（0 = 不加噪）。
    amp: f64,
    /// 一阶低通的系数。
    coef: f64,
}

/// 一个声道的状态：低通记着上一个输出，LCG 记着种子。
#[derive(Clone, Copy, Debug)]
struct Chan {
    lp: f64,
    rng: u32,
}

impl Chan {
    const fn new(seed: u32) -> Self {
        Self { lp: 0.0, rng: seed }
    }

    /// 一个样点走完整条链。
    fn run(&mut self, x: f64, s: Shape) -> f64 {
        // 前级饱和：drive = 0 时增益正好 1，tanh 在 0 附近就是一条直线。
        let pre = (s.gain * x).tanh();
        let q = quantize(pre, s.step);
        // tilt：一阶低通 + 互补的高通，按 tone 的比例相加。
        let lp = self.lp + s.coef * (q - self.lp);
        self.lp = if lp.is_finite() { lp } else { 0.0 };
        let lp = self.lp;
        let hp = q - lp;
        let mut y = lp * s.lo + hp * s.hi;
        if s.amp > 0.0 {
            y += s.amp * self.noise();
        }
        if y.is_finite() { y } else { 0.0 }
    }

    /// 一个 -1..1 的伪随机数：取 LCG 的高 24 位当小数。
    fn noise(&mut self) -> f64 {
        self.rng = self.rng.wrapping_mul(LCG_MUL).wrapping_add(LCG_ADD);
        (self.rng >> 8) as f64 * (2.0 / 16_777_216.0) - 1.0
    }
}

/// 按步长量化：落在 `step` 的整数格上。step 永远是 2 的负整数次幂，乘回去是精确的。
fn quantize(x: f64, step: f64) -> f64 {
    if !x.is_finite() || !(step > 0.0) {
        return 0.0;
    }
    let q = (x / step).round() * step;
    if q.is_finite() { q } else { 0.0 }
}

/// 采样率兜底：0 / 负数 / NaN / inf 一律按 48 kHz。
fn sanitize_rate(rate: f64) -> f64 {
    if rate.is_finite() && rate > 0.0 { rate } else { FALLBACK_RATE }
}

/// 输入样点：不是有限数就当 0（后面整条链都干净）。
fn sane(x: f32) -> f64 {
    let v = x as f64;
    if v.is_finite() { v } else { 0.0 }
}

/// 一个 0..100 的百分数：非有限值当 0，越界夹回。
fn pct(v: f64) -> f64 {
    if v.is_finite() { v.clamp(0.0, 100.0) } else { 0.0 }
}

/// 位深：16 → 4，随 crush 线性往下掉。
fn bits_of(crush: f64) -> f64 {
    MAX_BITS - pct(crush) / 100.0 * (MAX_BITS - MIN_BITS)
}

/// tone → tilt 的深度（0 平直，越大越亮）。
fn tilt_of(tone: f64) -> f64 {
    MAX_TILT * (pct(tone) / 100.0).powf(TILT_CURVE)
}

/// 一阶低通的系数：`1 - exp(-TAU * fc / rate)`，夹在 0..1，任何采样率下都稳定。
fn one_pole(rate: f64) -> f64 {
    let a = 1.0 - (-TAU * TILT_HZ / rate).exp();
    if a.is_finite() { a.clamp(0.0, 1.0) } else { 0.0 }
}

/// 复古着色的三个旋钮加两个量：饱和、位深、音色、底噪、干湿。
#[derive(Clone, Copy, Debug)]
pub struct RetroColor {
    /// 低通系数，跟着采样率走。
    coef: f64,
    /// 左右各一套状态。
    ch: [Chan; 2],
}

impl Default for RetroColor {
    fn default() -> Self {
        Self::new(FALLBACK_RATE)
    }
}

impl RetroColor {
    /// 按采样率造一个；采样率不可用时按 48 kHz。
    pub fn new(rate: f64) -> Self {
        Self { coef: one_pole(sanitize_rate(rate)), ch: [Chan::new(SEED[0]), Chan::new(SEED[1])] }
    }

    /// 换采样率：重算低通系数并清状态。
    pub fn set_sample_rate(&mut self, rate: f64) {
        self.coef = one_pole(sanitize_rate(rate));
        self.reset();
    }

    /// 清掉滤波状态与底噪种子，像一首歌的开头。
    pub fn reset(&mut self) {
        self.ch = [Chan::new(SEED[0]), Chan::new(SEED[1])];
    }

    /// 处理一块：`drive` / `tone` / `crush` / `noise` / `mix` 都是 0..100 的百分数
    /// （和参数里存的整数一致），左右两条各自走一遍。
    pub fn process(
        &mut self,
        left: &mut [f32],
        right: &mut [f32],
        drive: f64,
        tone: f64,
        crush: f64,
        noise: f64,
        mix: f64,
    ) {
        let n = left.len().min(right.len());
        if n == 0 {
            return;
        }
        let tilt = tilt_of(tone);
        let shape = Shape {
            gain: 1.0 + 6.0 * pct(drive) / 100.0,
            step: (-bits_of(crush)).exp2(),
            lo: 1.0 - tilt,
            hi: 1.0 + tilt,
            amp: pct(noise) * NOISE_SCALE,
            coef: self.coef,
        };
        let wet = pct(mix) / 100.0;
        let dry = 1.0 - wet;
        // 左右两条各自一份状态，整块处理完再写回去（索引一次都不用）。
        let [mut lch, mut rch] = self.ch;
        for i in 0..n {
            // 干声也走这一份夹过的输入：inf / NaN 进来一律当 0，免得 `inf * 0` 变成 NaN。
            let (l, r) = (sane(left[i]), sane(right[i]));
            let wl = lch.run(l, shape);
            let wr = rch.run(r, shape);
            left[i] = (l * dry + wl * wet) as f32;
            right[i] = (r * dry + wr * wet) as f32;
        }
        self.ch = [lch, rch];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f64 = 48_000.0;

    /// 一段正弦，长度 `n` 个样点。
    fn sine(hz: f64, amp: f64, n: usize) -> Vec<f32> {
        let w = TAU * hz / RATE;
        (0..n).map(|i| (amp * (w * i as f64).sin()) as f32).collect()
    }

    /// 一段信号里有几个不同的样点值（量化后台阶越粗，这个数越小）。
    fn levels(x: &[f32]) -> usize {
        let mut seen: Vec<f32> = Vec::new();
        for &s in x {
            if !seen.contains(&s) {
                seen.push(s);
            }
        }
        seen.len()
    }

    /// 参数全 0、Mix 100 %：直通，只剩 16 bit 量化的误差（±1/131072）。
    #[test]
    fn all_zero_parameters_are_almost_a_bypass() {
        let n = 4_800;
        let (mut l, mut r) = (sine(1_000.0, 0.05, n), sine(330.0, 0.05, n));
        let (dry_l, dry_r) = (l.clone(), r.clone());
        let mut rc = RetroColor::new(RATE);
        rc.process(&mut l, &mut r, 0.0, 0.0, 0.0, 0.0, 100.0);
        for i in 0..n {
            let dl = l[i] as f64 - dry_l[i] as f64;
            let dr = r[i] as f64 - dry_r[i] as f64;
            assert!(dl.abs() < 1e-3, "左 {i}：{} 对不上 {}", l[i], dry_l[i]);
            assert!(dr.abs() < 1e-3, "右 {i}：{} 对不上 {}", r[i], dry_r[i]);
        }
    }

    /// crush 越大台阶越粗：4 bit 时输出正好落在 1/16 的格子上，级数远少于 16 bit。
    #[test]
    fn more_crush_makes_bigger_steps() {
        let n = 4_800;
        let step = (-bits_of(100.0)).exp2();
        assert!((step - 0.0625).abs() < 1e-12, "crush 100 应当是 4 bit，步长 {step}");

        // 频率故意取 997 Hz：48 kHz 下每周期不是整数个样点，台阶才会踩满整个格子
        // （1 kHz 正好 48 个样点一个周期，一段正弦只有 25 个不同的值）。
        let mut coarse = sine(997.0, 0.8, n);
        let mut coarse_r = sine(443.0, 0.8, n);
        let mut fine = coarse.clone();
        let mut fine_r = coarse_r.clone();
        let mut a = RetroColor::new(RATE);
        a.process(&mut coarse, &mut coarse_r, 0.0, 0.0, 100.0, 0.0, 100.0);
        let mut b = RetroColor::new(RATE);
        b.process(&mut fine, &mut fine_r, 0.0, 0.0, 0.0, 0.0, 100.0);

        let (co, fi) = (levels(&coarse), levels(&fine));
        assert!(co <= 33, "4 bit 最多 33 级，实际 {co} 级");
        assert!(fi > 200, "16 bit 的级数应当多得多，实际 {fi} 级");
        assert!(co * 4 < fi, "crush 100 的 {co} 级应当远少于 crush 0 的 {fi} 级");
        // 台阶都在 1/16 的格子上，说明量化真的按 2^-bits 在走。
        for &s in &coarse {
            let k = (s as f64 / step).round();
            assert!((s as f64 - k * step).abs() < 1e-7, "样点 {s} 不在 4 bit 的格子上");
        }
        // 16 bit 那一路就不该落在 1/16 的格子上（偶有一两个碰上很正常，不能全碰上）。
        let off = fine.iter().filter(|s| ((**s as f64 / step).round() * step - **s as f64).abs() > 1e-7).count();
        assert!(off > n / 2, "16 bit 的输出不应该落在 4 bit 的格子上");
    }

    /// Noise 打满也只有有限值：LCG 底噪不会给出 NaN / inf。
    #[test]
    fn noise_never_produces_nan() {
        let n = 4_800;
        let (mut l, mut r) = (sine(1_000.0, 0.5, n), sine(330.0, 0.5, n));
        let (mut clean, mut clean_r) = (l.clone(), r.clone());
        let mut rc = RetroColor::new(RATE);
        rc.process(&mut l, &mut r, 50.0, 70.0, 60.0, 100.0, 100.0);
        for i in 0..n {
            assert!(l[i].is_finite() && r[i].is_finite(), "样点 {i} 不是有限数：{} / {}", l[i], r[i]);
        }

        // 同一段、只把 Noise 关掉：差别就是底噪本身，幅度不超过 noise * 1e-4 = 1e-2。
        let mut rc2 = RetroColor::new(RATE);
        rc2.process(&mut clean, &mut clean_r, 50.0, 70.0, 60.0, 0.0, 100.0);
        let mut changed = 0;
        for i in 0..n {
            let d = (l[i] - clean[i]).abs();
            assert!((d as f64) <= 1.01e-2, "样点 {i} 的底噪 {d} 超出了幅度上限");
            if d > 0.0 {
                changed += 1;
            }
        }
        assert!(changed > n / 2, "Noise 100 % 却几乎没加进底噪：只有 {changed} 个样点变了");
    }
}
