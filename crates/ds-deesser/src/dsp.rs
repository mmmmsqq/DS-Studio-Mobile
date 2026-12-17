//! DS De-esser 的 DSP：只压齿音频段，其余原样留下。
//!
//! 信号流：输入 → 二阶带通（RBJ，Q≈1.5）取出 Frequency 附近的齿音频段 → 左右取较大者
//! 做包络跟随（起音 1 ms、释放 60 ms）→ 换成 dB，超出 Threshold 的部分乘上该频段在总电平
//! 里的占比，就是这一瞬该压的衰减量（上限 18 dB × Amount）→ 用
//! `输入 - 齿音段 + 齿音段 × g` 只把这一段压下去，左右共用同一个 g → 最后与干声按 Mix 混合。
//!
//! 内部状态全是 f64，进出都是 f32；实时路径上不分配、不用 unsafe，也不碰 `ds-dsp`。

use std::f64::consts::TAU;

/// 带通的 Q：1.5 左右正好罩住 4..9 kHz 的齿音，又不会把整个高频都拖进来。
const Q: f64 = 1.5;

/// 起音时间（毫秒）：齿音来得快，包络要几乎立刻跟上。
const ATTACK_MS: f64 = 1.0;

/// 释放时间（毫秒）：放慢一点，免得词与词之间一压一放地抽气。
const RELEASE_MS: f64 = 60.0;

/// 最大衰减量（dB）：Amount = 100 % 时的上限，也是 UI 上 GR 条的满刻度。
const MAX_REDUCTION_DB: f64 = 18.0;

/// 算 dB 时的底，避免 log10(0)。
const FLOOR: f64 = 1e-9;

/// 检测频段的下限（Hz），和 `lib.rs` 里 Frequency 的范围一致。
const MIN_FREQ: f64 = 2_000.0;

/// 检测频段的上限（Hz）。
const MAX_FREQ: f64 = 12_000.0;

/// 频率变化超过这么多 Hz 才重算一次系数：旋钮拖动时不用每个样点都算三角函数。
const RETUNE_EPSILON: f64 = 0.01;

/// 采样率没给对时的兜底值（宿主偶尔会先报 0）。
const DEFAULT_RATE: f64 = 48_000.0;

/// 频率没给对时的兜底值。
const DEFAULT_FREQ: f64 = 6_000.0;

/// 一个立体声联动的齿音消除器：检测在带内，衰减只作用在带内。
#[derive(Clone, Debug)]
pub struct DeEsser {
    /// 采样率（Hz），至少是正数。
    rate: f64,
    /// 起音 / 释放的包络系数（一样点一步）。
    atk: f64,
    rel: f64,
    /// 当前系数对应的中心频率；0 表示还没算过（下一块开头必算）。
    freq: f64,
    /// 归一化后的带通系数（转置直接 II 型）。
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
    /// 左右声道的两个滤波器状态变量。
    zl: [f64; 2],
    zr: [f64; 2],
    /// 齿音段的包络（线性），检测用。
    env: f64,
    /// 输入总电平的包络（线性），只用来算频段占比。
    env_in: f64,
    /// 上一块里出现过的最大衰减（dB，正数）。
    reduction: f64,
}

impl Default for DeEsser {
    fn default() -> Self {
        let mut d = Self {
            rate: DEFAULT_RATE,
            atk: 0.0,
            rel: 0.0,
            freq: 0.0,
            b0: 0.0,
            b1: 0.0,
            b2: 0.0,
            a1: 0.0,
            a2: 0.0,
            zl: [0.0; 2],
            zr: [0.0; 2],
            env: 0.0,
            env_in: 0.0,
            reduction: 0.0,
        };
        d.set_sample_rate(DEFAULT_RATE);
        d
    }
}

impl DeEsser {
    /// 换采样率：重算包络系数，把滤波器系数作废，状态清零。0 / NaN 退回 48 kHz。
    pub fn set_sample_rate(&mut self, rate: f64) {
        self.rate = if rate.is_finite() && rate > 0.0 { rate } else { DEFAULT_RATE };
        self.atk = step(ATTACK_MS, self.rate);
        self.rel = step(RELEASE_MS, self.rate);
        // 采样率一变，旧的 b/a 就不对了：下一块开头按新采样率重算
        self.freq = 0.0;
        self.reset();
    }

    /// 清掉滤波器状态和包络，像一首歌的开头。
    pub fn reset(&mut self) {
        self.zl = [0.0; 2];
        self.zr = [0.0; 2];
        self.env = 0.0;
        self.env_in = 0.0;
        self.reduction = 0.0;
    }

    /// 上一块里出现过的最大衰减（dB，正数，0..18），供 UI 的 GR 条读。
    pub fn reduction_db(&self) -> f64 {
        // 画表用：不管怎样都别把 NaN / 越界值递出去
        if self.reduction.is_finite() { self.reduction.clamp(0.0, MAX_REDUCTION_DB) } else { 0.0 }
    }

    /// 处理一块。`frequency` 2000..12000 Hz，`threshold_db` -60..0，`amount` / `mix` 0..1。
    ///
    /// 左右长度不一致时只处理到短的那条，剩下的样点原样不动。
    pub fn process(
        &mut self,
        left: &mut [f32],
        right: &mut [f32],
        frequency: f64,
        threshold_db: f64,
        amount: f64,
        mix: f64,
    ) {
        // 每块开头按（可能变了的）频率重算系数；频率没变就什么也不做
        self.tune(frequency);
        self.reduction = 0.0;

        let threshold = finite(threshold_db, -30.0).clamp(-60.0, 0.0);
        let amount = finite(amount, 0.5).clamp(0.0, 1.0);
        let mix = finite(mix, 1.0).clamp(0.0, 1.0);
        let dry = 1.0 - mix;

        // 循环里用寄存器里的拷贝，省得一次次读 self
        let (b0, b1, b2, a1, a2) = (self.b0, self.b1, self.b2, self.a1, self.a2);
        let (atk, rel) = (self.atk, self.rel);
        let mut worst = 0.0f64;

        for (l, r) in left.iter_mut().zip(right.iter_mut()) {
            let xl = *l as f64;
            let xr = *r as f64;
            // 从输入里取出齿音频段：这是唯一被压的部分
            let bl = bandpass(xl, &mut self.zl, b0, b1, b2, a1, a2);
            let br = bandpass(xr, &mut self.zr, b0, b1, b2, a1, a2);

            // 检测左右取大：齿音常常只偏一边，另一边不该漏过去
            let band = bl.abs().max(br.abs());
            let input = xl.abs().max(xr.abs());
            let coef = if band > self.env { atk } else { rel };
            self.env = band + (self.env - band) * coef;
            let coef_in = if input > self.env_in { atk } else { rel };
            self.env_in = input + (self.env_in - input) * coef_in;

            // 频段在总电平里的占比：整段都是齿音时接近 1，低频为主时接近 0
            let share =
                if self.env_in > FLOOR { (self.env / self.env_in).clamp(0.0, 1.0) } else { 0.0 };

            // dB 域的超出量 × 占比 = 该压多少；再按 Amount 缩放，顶到 18 dB
            let env_db = 20.0 * self.env.max(FLOOR).log10();
            let overshoot = env_db - threshold;
            let reduction = if overshoot > 0.0 {
                (overshoot * share).clamp(0.0, MAX_REDUCTION_DB) * amount
            } else {
                0.0
            };
            worst = worst.max(reduction);

            // 只压齿音段：输入 - 齿音段 + 齿音段 × g（左右用同一个 g）
            let gain = 10f64.powf(-reduction / 20.0);
            let wet_l = xl + bl * (gain - 1.0);
            let wet_r = xr + br * (gain - 1.0);
            *l = (xl * dry + wet_l * mix) as f32;
            *r = (xr * dry + wet_r * mix) as f32;
        }

        self.reduction = worst;
    }

    /// 频率变了就重算一次带通系数（RBJ，峰值增益 0 dB）。
    fn tune(&mut self, frequency: f64) {
        // 先在参数范围内夹，再夹到奈奎斯特以下；采样率再低也不会算出 sin(∞)
        let top = (self.rate * 0.45).max(1.0);
        let f0 = finite(frequency, DEFAULT_FREQ).clamp(MIN_FREQ, MAX_FREQ).clamp(1.0, top);
        // 没变过（freq 为 0 表示作废）就跳过
        if self.freq > 0.0 && (f0 - self.freq).abs() <= RETUNE_EPSILON {
            return;
        }
        self.freq = f0;
        let w0 = TAU * f0 / self.rate;
        let (sin, cos) = w0.sin_cos();
        let alpha = sin / (2.0 * Q);
        let a0 = 1.0 + alpha;
        self.b0 = alpha / a0;
        self.b1 = 0.0;
        self.b2 = -alpha / a0;
        self.a1 = -2.0 * cos / a0;
        self.a2 = (1.0 - alpha) / a0;
    }
}

/// 包络一步的系数：时间常数 `ms` 毫秒。
fn step(ms: f64, rate: f64) -> f64 {
    (-1.0 / (ms * 0.001 * rate).max(1.0)).exp()
}

/// 参数里的 NaN / ∞ 兜底：实时路径不 panic，也不把 NaN 喂进滤波器。
fn finite(x: f64, fallback: f64) -> f64 {
    if x.is_finite() { x } else { fallback }
}

/// 一个样点的转置直接 II 型二阶带通，`z` 是该声道的两个状态变量。
#[inline]
fn bandpass(x: f64, z: &mut [f64; 2], b0: f64, b1: f64, b2: f64, a1: f64, a2: f64) -> f64 {
    let y = b0 * x + z[0];
    z[0] = b1 * x - a1 * y + z[1];
    z[1] = b2 * x - a2 * y;
    y
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f64 = 48_000.0;

    /// 一段正弦，左右相同。
    fn sine(hz: f64, amp: f64, n: usize) -> (Vec<f32>, Vec<f32>) {
        let phase = TAU * hz / RATE;
        let x: Vec<f32> = (0..n).map(|i| (amp * (phase * i as f64).sin()) as f32).collect();
        (x.clone(), x)
    }

    /// 峰值（绝对值）。
    fn peak(x: &[f32]) -> f32 {
        x.iter().fold(0.0f32, |m, &s| m.max(s.abs()))
    }

    /// 响亮的齿音（0.3 的 6 kHz，比阈值高近 20 dB）会被压到 18 dB 的上限。
    #[test]
    fn a_loud_sibilant_is_turned_down_to_the_limit() {
        let n = 24_000;
        let (mut l, mut r) = sine(6_000.0, 0.3, n);
        let dry = peak(&l);
        let mut d = DeEsser::default();
        d.set_sample_rate(RATE);
        d.process(&mut l, &mut r, 6_000.0, -30.0, 1.0, 1.0);

        let gr = d.reduction_db();
        assert!(gr > 15.0 && gr <= MAX_REDUCTION_DB, "衰减 {gr} dB 不在 15..18");
        // 整段都是齿音，占比≈1：输出只剩约 18 dB 之后那点电平
        let out = peak(&l[6_000..]);
        assert!(out < dry * 0.2, "输出峰值 {out} 没比干声 {dry} 低多少");
        assert!(out > 0.0);
    }

    /// 阈值以下的信号一个样点都不改。
    #[test]
    fn a_level_under_the_threshold_passes_untouched() {
        let n = 12_000;
        let (mut l, mut r) = sine(6_000.0, 0.001, n);
        let (dry_l, dry_r) = (l.clone(), r.clone());
        let mut d = DeEsser::default();
        d.set_sample_rate(RATE);
        d.process(&mut l, &mut r, 6_000.0, -30.0, 1.0, 1.0);

        assert_eq!(d.reduction_db(), 0.0);
        assert_eq!(l, dry_l);
        assert_eq!(r, dry_r);
    }

    /// 带外的低频落在齿音频段之外，几乎不该被压。
    #[test]
    fn a_tone_outside_the_band_is_almost_untouched() {
        let n = 24_000;
        let (mut l, mut r) = sine(200.0, 0.5, n);
        let dry = l.clone();
        let mut d = DeEsser::default();
        d.set_sample_rate(RATE);
        d.process(&mut l, &mut r, 6_000.0, -40.0, 1.0, 1.0);

        let gr = d.reduction_db();
        assert!(gr < 6.0, "带外信号被压了 {gr} dB");
        let err = l.iter().zip(dry.iter()).fold(0.0f32, |m, (&a, &b)| m.max((a - b).abs()));
        assert!(err < 0.05, "带外信号的改动 {err} 太大");
    }

    /// Mix = 0 就是纯干声，逐位相同。
    #[test]
    fn mix_zero_is_the_dry_signal() {
        let (mut l, mut r) = sine(7_000.0, 0.5, 4_800);
        let (dry_l, dry_r) = (l.clone(), r.clone());
        let mut d = DeEsser::default();
        d.set_sample_rate(RATE);
        d.process(&mut l, &mut r, 7_000.0, -40.0, 1.0, 0.0);

        assert_eq!(l, dry_l);
        assert_eq!(r, dry_r);
    }

    /// Amount = 0 时永远不压，输出和干声逐位相同。
    #[test]
    fn amount_zero_never_compresses() {
        let (mut l, mut r) = sine(7_000.0, 0.5, 4_800);
        let (dry_l, dry_r) = (l.clone(), r.clone());
        let mut d = DeEsser::default();
        d.set_sample_rate(RATE);
        d.process(&mut l, &mut r, 7_000.0, -40.0, 0.0, 1.0);

        assert_eq!(d.reduction_db(), 0.0);
        assert_eq!(l, dry_l);
        assert_eq!(r, dry_r);
    }

    /// 齿音停了之后，释放（60 ms）会把增益放回 1。
    #[test]
    fn the_reduction_returns_to_zero_after_the_sibilant_stops() {
        let mut d = DeEsser::default();
        d.set_sample_rate(RATE);
        let (mut l, mut r) = sine(6_000.0, 0.3, 4_800);
        d.process(&mut l, &mut r, 6_000.0, -30.0, 1.0, 1.0);
        assert!(d.reduction_db() > 10.0);

        // 再送 200 ms 静音（4 块 50 ms）：60 ms 的释放早该放完
        for _ in 0..4 {
            let mut silence = [0.0f32; 2_400];
            let mut silence_r = [0.0f32; 2_400];
            d.process(&mut silence, &mut silence_r, 6_000.0, -30.0, 1.0, 1.0);
        }
        assert_eq!(d.reduction_db(), 0.0);
    }

    /// 采样率 0 也不该 panic、不该出 NaN。
    #[test]
    fn a_zero_sample_rate_is_safe() {
        let (mut l, mut r) = sine(1_000.0, 0.5, 512);
        let mut d = DeEsser::default();
        d.set_sample_rate(0.0);
        d.process(&mut l, &mut r, 6_000.0, -30.0, 1.0, 1.0);

        assert!(l.iter().chain(r.iter()).all(|x| x.is_finite()));
        assert!(d.reduction_db().is_finite());
    }

    /// 频率旋钮从 3 kHz 拖到 9 kHz：系数跟着换，且每块开头才重算一次。
    #[test]
    fn changing_the_frequency_retunes_the_band() {
        let mut d = DeEsser::default();
        d.set_sample_rate(RATE);
        let (mut l, mut r) = sine(3_000.0, 0.3, 4_800);
        d.process(&mut l, &mut r, 3_000.0, -30.0, 1.0, 1.0);
        let first = d.b0;
        assert!((d.freq - 3_000.0).abs() < 1.0, "频率没落成 3 kHz：{}", d.freq);

        // 同一个频率再来一块：系数不该变
        d.process(&mut l, &mut r, 3_000.0, -30.0, 1.0, 1.0);
        assert!((d.b0 - first).abs() < f64::EPSILON);

        // 换到 9 kHz：系数跟着换
        d.process(&mut l, &mut r, 9_000.0, -30.0, 1.0, 1.0);
        assert!((d.freq - 9_000.0).abs() < 1.0, "频率没跟着换：{}", d.freq);
        assert!((d.b0 - first).abs() > 1e-6, "中心频率换了，系数却没变");
    }

    /// 同一段 3 kHz 的齿音：中心设在 3 kHz 时压得多，设在 9 kHz 时几乎不压。
    #[test]
    fn the_band_follows_the_frequency_setting() {
        let mut on = DeEsser::default();
        on.set_sample_rate(RATE);
        let (mut l, mut r) = sine(3_000.0, 0.3, 12_000);
        on.process(&mut l, &mut r, 3_000.0, -30.0, 1.0, 1.0);

        let mut off = DeEsser::default();
        off.set_sample_rate(RATE);
        let (mut l, mut r) = sine(3_000.0, 0.3, 12_000);
        off.process(&mut l, &mut r, 9_000.0, -30.0, 1.0, 1.0);

        assert!(on.reduction_db() > 10.0, "3 kHz 处只压了 {} dB", on.reduction_db());
        assert!(
            off.reduction_db() < on.reduction_db(),
            "9 kHz 中心反而压得更多：{} dB",
            off.reduction_db()
        );
    }
}
