//! 十段图示均衡的 DSP：十个串联的 peaking biquad，最后乘一个输出增益。
//!
//! 每一段都是一只 RBJ cookbook 的 peaking EQ（`Q = 1.4`），中心频率固定为 [`CENTERS`]
//! （31 / 62 / 125 / 250 / 500 / 1k / 2k / 4k / 8k / 16k Hz），增益由界面上的推子给（0.1 dB 整数，
//! 夹到 ±18 dB）。左右声道各一套状态，同一个样点上一路串下去：
//!
//! ```text
//! x -> [31 Hz] -> [62 Hz] -> … -> [16 kHz] -> * output -> y
//! ```
//!
//! 几条约定：
//!
//! * 全程 f64（进出是 f32），`process` 里不分配内存、不加锁、不 unwrap / panic：越界的频段增益夹回
//!   ±18 dB、输出夹回 ±12 dB，非有限值也一样落在这两个范围里；
//! * 采样率给 0（或太小、非有限）时退回 48 kHz，每只滤波器的中心频率再夹在 10 Hz .. 0.45 fs 之间
//!   （44.1 kHz 以上时 16 kHz 段原样，采样率更低时这一段往下让，不会翻到 Nyquist 外面）；
//! * 十个频段全是 0 dB 时整条滤波器链直接跳过，直通是逐位相同的（0 dB 的 biquad 数学上也是直通，
//!   但那要攒一丁点浮点误差，干脆不走）；
//! * 系数只在参数变了才重算（每块最多十次三角运算，两个声道共二十次），声音线程上没有分配。

use std::f64::consts::TAU;

/// 频段数：与界面上的十个推子一一对应。
pub const BANDS: usize = 10;

/// 十个频段的中心频率（Hz），顺序同参数 `b31`..`b16k`。
pub const CENTERS: [f64; BANDS] =
    [31.0, 62.0, 125.0, 250.0, 500.0, 1_000.0, 2_000.0, 4_000.0, 8_000.0, 16_000.0];

/// 每个频段的 Q：图形式窄带（差一个八度的相邻两段几乎不互相拖）。
const Q: f64 = 1.4;

/// 没有采样率（或给得太离谱）时的兜底。
const FALLBACK_RATE: f64 = 48_000.0;

/// 采样率低于这个值就当没给：再低连 31 Hz 都放不下。
const MIN_RATE: f64 = 8_000.0;

/// 中心频率的夹取下限（Hz）。
const MIN_HZ: f64 = 10.0;

/// 中心频率最多到采样率的这个比例（再往上就贴着 Nyquist 了）。
const MAX_RATE_SHARE: f64 = 0.45;

/// 频段增益的夹取（0.1 dB 一格：±18 dB）。
const MAX_BAND: i32 = 180;

/// 输出增益的夹取（0.1 dB 一格：±12 dB）。
const MAX_OUT: i32 = 120;

/// 递推里小于它的量按 0 记，免得攒出 denormal 拖慢音频线程。
const FLUSH: f64 = 1e-20;

/// dB 换线性增益。
#[inline]
fn db_to_gain(db: f64) -> f64 {
    10f64.powf(db / 20.0)
}

/// 采样率收拾成能用的值：0 / 负数 / 非有限 / 太低的一律退回 48 kHz。
fn sane_rate(rate: f64) -> f64 {
    if rate.is_finite() && rate >= MIN_RATE { rate } else { FALLBACK_RATE }
}

/// 一只 peaking biquad（direct form I）：五个系数 + 两对样点状态。
#[derive(Clone, Copy, Debug)]
struct Peaking {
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

impl Peaking {
    /// 直通：0 dB 的 RBJ peaking（分子分母一样，解出来就是 `y = x`）。
    const fn through() -> Self {
        Self { b0: 1.0, b1: 0.0, b2: 0.0, a1: 0.0, a2: 0.0, x1: 0.0, x2: 0.0, y1: 0.0, y2: 0.0 }
    }

    /// 按采样率、中心频率与增益（dB）重算系数；状态不动。
    ///
    /// RBJ cookbook 的 peaking 分支，`A = 10^(dB/40)`、`alpha = sin(w0) / (2Q)`，最后整体除以 `a0`。
    fn set(&mut self, rate: f64, hz: f64, db: f64) {
        let f = hz.clamp(MIN_HZ, rate * MAX_RATE_SHARE);
        let w0 = TAU * f / rate;
        let (sin, cos) = w0.sin_cos();
        let alpha = sin / (2.0 * Q);
        let a = db_to_gain(db / 2.0);
        let (b0, b1, b2) = (1.0 + alpha * a, -2.0 * cos, 1.0 - alpha * a);
        let (a0, a1, a2) = (1.0 + alpha / a, -2.0 * cos, 1.0 - alpha / a);
        self.b0 = b0 / a0;
        self.b1 = b1 / a0;
        self.b2 = b2 / a0;
        self.a1 = a1 / a0;
        self.a2 = a2 / a0;
    }

    /// 过一个样点。
    #[inline]
    fn run(&mut self, x: f64) -> f64 {
        let y = self.b0 * x + self.b1 * self.x1 + self.b2 * self.x2 - self.a1 * self.y1 - self.a2 * self.y2;
        self.x2 = self.x1;
        self.x1 = x;
        self.y2 = self.y1;
        self.y1 = if y.abs() < FLUSH { 0.0 } else { y };
        self.y1
    }

    /// 忘掉状态（换采样率、从头播放、重置时用）。
    fn reset(&mut self) {
        self.x1 = 0.0;
        self.x2 = 0.0;
        self.y1 = 0.0;
        self.y2 = 0.0;
    }
}

/// 一个样点过十个串联的滤波器。
#[inline]
fn chain(filters: &mut [Peaking; BANDS], x: f64) -> f64 {
    let mut y = x;
    for f in filters.iter_mut() {
        y = f.run(y);
    }
    y
}

/// 十段图示均衡：左右声道各十只 peaking（[声道][频段]）+ 一个输出增益。
pub struct GraphicEq {
    /// 当前采样率（已经 [`sane_rate`] 过）。
    rate: f64,
    /// 左右声道的滤波器组。
    chans: [[Peaking; BANDS]; 2],
    /// 上一块用的频段增益（0.1 dB 整数）：变了才重算系数。
    gains: [i32; BANDS],
    /// 输出增益（线性，已经夹好）。
    output: f64,
    /// 系数要不要重算。
    dirty: bool,
}

impl GraphicEq {
    /// 按采样率造一份：系数先按全 0 dB 算好（直通）。
    pub fn new(rate: f64) -> Self {
        let mut eq = Self {
            rate: sane_rate(rate),
            chans: [[Peaking::through(); BANDS]; 2],
            gains: [0; BANDS],
            output: 1.0,
            dirty: true,
        };
        eq.update();
        eq
    }

    /// 换采样率：下一次 `process` 重算系数（状态留着，宿主换率时会自己 `reset`）。
    pub fn set_sample_rate(&mut self, rate: f64) {
        let r = sane_rate(rate);
        if r != self.rate {
            self.rate = r;
            self.dirty = true;
        }
    }

    /// 忘掉两个声道十只滤波器的状态。
    pub fn reset(&mut self) {
        for channel in &mut self.chans {
            for f in channel {
                f.reset();
            }
        }
    }

    /// 按当前采样率与频段增益重算二十只滤波器的系数（不分配）。
    fn update(&mut self) {
        let rate = self.rate;
        for channel in &mut self.chans {
            for (i, f) in channel.iter_mut().enumerate() {
                f.set(rate, CENTERS[i], self.gains[i] as f64 / 10.0);
            }
        }
        self.dirty = false;
    }

    /// 处理一块：`gains` 是十个频段的增益（0.1 dB 整数），`output_db` 是输出增益（0.1 dB 整数）。
    ///
    /// 左右声道各自走完自己的十个滤波器再乘输出；长度不一样也各按自己的长度走，不会越界。
    pub fn process(&mut self, left: &mut [f32], right: &mut [f32], gains: &[i32; BANDS], output_db: i32) {
        // 增益夹取：频段 ±18 dB、输出 ±12 dB，越界与非有限值都落回范围里。
        let clamped: [i32; BANDS] = std::array::from_fn(|i| gains[i].clamp(-MAX_BAND, MAX_BAND));
        if clamped != self.gains {
            self.gains = clamped;
            self.dirty = true;
        }
        self.output = db_to_gain(output_db.clamp(-MAX_OUT, MAX_OUT) as f64 / 10.0);
        if self.dirty {
            self.update();
        }
        let gain = self.output;
        // 十个频段都在 0 dB：滤波器链整条跳过，只乘输出（逐位直通）。顺手把状态清零，这样某一
        // 段重新抬起来时不会先从上一段滤波留下的状态里蹦一下。
        let flat = self.gains.iter().all(|g| *g == 0);
        if flat {
            self.reset();
        }
        for (channel, buf) in self.chans.iter_mut().zip([left, right]) {
            if flat {
                for s in buf.iter_mut() {
                    *s = (*s as f64 * gain) as f32;
                }
            } else {
                for s in buf.iter_mut() {
                    *s = (chain(channel, *s as f64) * gain) as f32;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 测试都用 48 kHz。
    const RATE: f64 = 48_000.0;

    /// 一秒的 `hz` 正弦。
    fn sine(hz: f64, amp: f64) -> Vec<f32> {
        let n = RATE as usize;
        (0..n).map(|i| (amp * (TAU * hz * i as f64 / RATE).sin()) as f32).collect()
    }

    /// 后半段的 RMS（跳过起振的瞬态）。
    fn rms(s: &[f32]) -> f64 {
        let tail = &s[s.len() / 2..];
        (tail.iter().map(|&x| f64::from(x) * f64::from(x)).sum::<f64>() / tail.len() as f64).sqrt()
    }

    /// 一组频段增益在 `hz` 处量到的增益（dB）。
    fn gain_db(gains: [i32; BANDS], hz: f64) -> f64 {
        let mut eq = GraphicEq::new(RATE);
        let src = sine(hz, 0.25);
        let (mut l, mut r) = (src.clone(), src.clone());
        eq.process(&mut l, &mut r, &gains, 0);
        20.0 * (rms(&l) / rms(&src)).log10()
    }

    /// 十个频段都是 0 dB：逐位直通，连采样率给 0 也一样（退回 48 kHz，不 panic）。
    #[test]
    fn zero_gains_pass_the_signal_through_untouched() {
        let src = sine(440.0, 0.5);
        let mut eq = GraphicEq::new(RATE);
        let (mut l, mut r) = (src.clone(), src.clone());
        eq.process(&mut l, &mut r, &[0; BANDS], 0);
        assert_eq!(l, src, "十个频段都在 0 dB 时应该逐位直通");
        assert_eq!(r, src);

        let mut eq = GraphicEq::new(0.0);
        let (mut l, mut r) = (src.clone(), src.clone());
        eq.process(&mut l, &mut r, &[0; BANDS], 0);
        assert_eq!(l, src, "采样率 0 退回 48 kHz，直通照旧");
    }

    /// 1 kHz 段 +6 dB：在 1 kHz 附近生效，一个八度以外几乎不动；越界的增益夹到 +18 dB。
    #[test]
    fn the_one_kilohertz_band_works_around_one_kilohertz() {
        let mut gains = [0; BANDS];
        gains[5] = 60; // b1k：+6.0 dB
        let at_1k = gain_db(gains, 1_000.0);
        assert!((at_1k - 6.0).abs() < 0.3, "1 kHz 处该抬到 +6 dB，算到 {at_1k:+.2}");
        let below = gain_db(gains, 63.0);
        assert!(below.abs() < 0.6, "63 Hz 不该被 1k 段带上，算到 {below:+.2}");
        let above = gain_db(gains, 16_000.0);
        assert!(above.abs() < 0.6, "16 kHz 不该被 1k 段带上，算到 {above:+.2}");

        // 越界的增益（9999 = +999.9 dB）夹到 +18 dB，不会炸成 inf。
        let mut clipped = [0; BANDS];
        clipped[5] = 9_999;
        let top = gain_db(clipped, 1_000.0);
        assert!(top.is_finite(), "越界增益算出了非有限值：{top}");
        assert!((top - 18.0).abs() < 0.8, "越界增益该夹到 +18 dB，算到 {top:+.2}");
    }

    /// 输出增益：0 dB 不动、-6 dB 减半、+6 dB 加倍；越界夹到 ±12 dB。
    #[test]
    fn the_output_gain_scales_the_whole_result() {
        let level = |output: i32| {
            let mut eq = GraphicEq::new(RATE);
            let src = sine(1_000.0, 0.5);
            let (mut l, mut r) = (src.clone(), src.clone());
            eq.process(&mut l, &mut r, &[0; BANDS], output);
            rms(&l)
        };
        let flat = level(0);
        assert!(flat > 0.0);
        let down = level(-60) / flat;
        assert!((down - 0.501_187).abs() < 1e-3, "-6 dB 该是 0.501 倍，算到 {down:.4}");
        let up = level(60) / flat;
        assert!((up - 1.995_262).abs() < 1e-2, "+6 dB 该是 1.995 倍，算到 {up:.4}");
        let top = level(9_999) / flat;
        assert!((top - 3.981_072).abs() < 0.02, "越界的输出该夹到 +12 dB（3.981 倍），算到 {top:.4}");
    }
}
