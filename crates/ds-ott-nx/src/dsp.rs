//! Xfer OTT 风格的三段上/下行压缩器（`ds-ott-nx` 用）。
//!
//! 从 `crates/ds-ott/src/dsp.rs` 抄来，改了这些地方：
//!
//! * 参数多了输入 / 输出增益、Downward（只缩放下行压缩）和三段各自的输出增益；
//! * 每块处理完留下三段各自的增益衰减与输入峰值（[`Ott::band_reduction_db`] /
//!   [`Ott::band_input_db`]），供 `ds-kit` 的三段电平表读。
//!
//! 信号链（每个声道）：
//!
//! - 一阶低通在 Split 处切出低段，剩下的高通信号再在 Split×3 处切出中段，余下的是高段；
//! - 三段各自做「上行压缩 + 下行压缩」：
//!   - 下行：阈值 -20 dB，比率 4:1（超过阈值 4 dB，只多出 1 dB），乘 Downward；
//!   - 上行：阈值 -40 dB，比率 1:2（低于阈值 1 dB，只少 0.5 dB，安静的段被提起来），乘 Upward；
//! - 三段各乘自己的输出增益后相加，再按 Mix 与干声交叉淡化，最后乘输出增益。
//!
//! 上行压缩带 40 dB 软拐点：拐点横跨 -60..-20 dB，在 -40 dB 处走到拐点中点，到 -20 dB
//!（下行阈值）正好归零，所以两段压缩在 -40..-20 dB 之间平滑交接，-30 dB 附近的素材也会被
//! 温和地提起来。上行提升最多 24 dB，免得把静音段的底噪也放大到天上。
//!
//! 检测器左右声道联动（取两声道该段绝对值的较大者），所以立体声像不会被压歪。Time 同时缩放
//! attack / release：attack 10..50 ms、release 50..100 ms；Depth 缩放全部压缩量。
//!
//! 全程 f64 运算，没有 `unsafe`，也不在音频线程里分配内存；分频用一阶滤波器，三段在增益都为
//! 0 dB 时直接相加就精确还原干声（低 + 中 + 高 = 输入），不需要全通补偿。

use std::f64::consts::TAU;

/// 中/高分频点相对低/中分频点的倍数。
const RATIO: f64 = 3.0;

/// Split 参数的范围（Hz），与 `lib.rs` 里 `SETTINGS` 的 range 对应。
const MIN_SPLIT: f64 = 100.0;
const MAX_SPLIT: f64 = 1000.0;

/// 新实例的分频点（Hz）。
const DEFAULT_SPLIT: f64 = 500.0;

/// 下行压缩：固定阈值（dB）与比率。
const DOWN_THRESHOLD_DB: f64 = -20.0;
const DOWN_RATIO: f64 = 4.0;

/// 下行压缩的软拐点宽度（dB）。
const DOWN_KNEE_DB: f64 = 6.0;

/// 上行压缩：固定阈值（dB）与比率 1:2。
const UP_THRESHOLD_DB: f64 = -40.0;
const UP_RATIO: f64 = 2.0;

/// 上行压缩的软拐点宽度（dB）：横跨 -60..-20 dB，在 -20 dB（下行阈值）处正好归零。
const UP_KNEE_DB: f64 = 40.0;

/// 单段上行提升的上限（dB）。
const MAX_UP_DB: f64 = 24.0;

/// 参数平滑的时间常数（ms）。
const SMOOTH_MS: f64 = 10.0;

/// Time = 0 时的 attack（ms）；Time = 100% 时到 [`ATTACK_MAX_MS`]。
const ATTACK_MIN_MS: f64 = 10.0;
const ATTACK_MAX_MS: f64 = 50.0;

/// Time = 0 时的 release（ms）；Time = 100% 时到 [`RELEASE_MAX_MS`]。
const RELEASE_MIN_MS: f64 = 50.0;
const RELEASE_MAX_MS: f64 = 100.0;

/// 算 dB 时的底，避免 log10(0)。
const FLOOR: f64 = 1e-9;

/// 包络小到这个值就当 0，免得 denormal 拖慢处理。
const DENORMAL: f64 = 1e-12;

/// 电平表上静音的底（dBFS），与 `ds-kit::SILENT` 一致：静音段不会算出 -inf。
const SILENT_DB: f32 = -90.0;

/// 采样率兜底值：宿主给了 0、负数或者 NaN 时按它算。
const FALLBACK_RATE: f64 = 48_000.0;

/// 采样率兜底。
fn sanitize_rate(rate: f64) -> f64 {
    if rate.is_finite() && rate >= 1_000.0 { rate } else { FALLBACK_RATE }
}

/// dB 转线性增益；不是数字时按 0 dB 算，别把 NaN 带进音频。
fn db_to_gain(db: f64) -> f64 {
    let db = if db.is_finite() { db.clamp(-60.0, MAX_UP_DB) } else { 0.0 };
    10f64.powf(db / 20.0)
}

/// 一阶平滑的系数：`SMOOTH_MS` 的时间常数。
fn smoothing(rate: f64) -> f64 {
    (-1.0 / (SMOOTH_MS * 0.001 * rate).max(1.0)).exp()
}

/// 一阶包络的时间常数（ms）换成系数。
fn time_coef(ms: f64, rate: f64) -> f64 {
    (-1.0 / (ms.max(0.1) * 0.001 * rate).max(1.0)).exp()
}

/// 逐样本平滑的参数（一阶低通）。第一次收到目标值时直接跳到它，之后才慢慢滑过去。
#[derive(Clone, Copy, Debug)]
struct Smoothed {
    v: f64,
    target: f64,
    a: f64,
    init: bool,
}

impl Smoothed {
    fn new(rate: f64) -> Self {
        Self { v: 0.0, target: 0.0, a: smoothing(rate), init: false }
    }

    fn set_rate(&mut self, rate: f64) {
        self.a = smoothing(rate);
    }

    /// 新的目标值：第一次（还没初始化）直接落上去，免得插件一开声就从 0 滑上来。
    fn set_target(&mut self, target: f64) {
        self.target = target;
        if !self.init {
            self.v = target;
            self.init = true;
        }
    }

    fn next(&mut self) -> f64 {
        let d = self.v - self.target;
        // 收敛到 1e-9 以内就直接吸附：既省一次乘法，也不留 denormal。
        if d.abs() < 1e-9 {
            self.v = self.target;
        } else {
            self.v = self.target + d * self.a;
        }
        self.v
    }

    /// 立刻到目标值（复位时用）。
    fn snap(&mut self) {
        self.v = self.target;
    }
}

/// 一阶低通 / 高通（RC 型），系数 `a = exp(-2π·fc/fs)`。
#[derive(Clone, Copy, Debug)]
struct OnePole {
    a: f64,
    y: f64,
}

impl OnePole {
    fn lowpass(rate: f64, fc: f64) -> Self {
        Self { a: Self::coef(rate, fc), y: 0.0 }
    }

    /// 分频点贴着奈奎斯特频率时系数会跑飞，先夹住。
    fn coef(rate: f64, fc: f64) -> f64 {
        let fc = fc.clamp(1.0, rate * 0.45);
        (-TAU * fc / rate).exp()
    }

    fn set_fc(&mut self, rate: f64, fc: f64) {
        self.a = Self::coef(rate, fc);
    }

    fn process_low(&mut self, x: f64) -> f64 {
        // y[n] = (1 - a)·x[n] + a·y[n-1]
        self.y = x + (self.y - x) * self.a;
        self.y
    }

    fn reset(&mut self) {
        self.y = 0.0;
    }
}

/// 一个声道的三段分频器：低 / 中 / 高。
#[derive(Clone, Copy, Debug)]
struct Splitter {
    /// 低分频点的低通（低段）。
    low: OnePole,
    /// 高分频点的低通，作用在低分频点的高通信号上（中段）。
    mid: OnePole,
}

impl Splitter {
    fn new(rate: f64, split: f64) -> Self {
        Self {
            low: OnePole::lowpass(rate, split),
            mid: OnePole::lowpass(rate, split * RATIO),
        }
    }

    /// 分出低、中、高三段；三者相加就是 `x`。
    fn split(&mut self, x: f64) -> (f64, f64, f64) {
        let low = self.low.process_low(x);
        let rest = x - low;
        let mid = self.mid.process_low(rest);
        let high = rest - mid;
        (low, mid, high)
    }

    /// 换分频点：只换系数、保留滤波器状态，拖动 Split 时不会爆音。
    fn retune(&mut self, rate: f64, split: f64) {
        self.low.set_fc(rate, split);
        self.mid.set_fc(rate, split * RATIO);
    }

    fn reset(&mut self) {
        self.low.reset();
        self.mid.reset();
    }
}

/// 一个频段的检波器：左右联动的一阶峰值包络。
#[derive(Clone, Copy, Debug, Default)]
struct Detector {
    env: f64,
}

impl Detector {
    /// 喂进本段两声道绝对值的较大者，返回包络电平（dB）。
    fn level_db(&mut self, peak: f64, attack: f64, release: f64) -> f64 {
        let peak = if peak.is_finite() { peak.abs() } else { 0.0 };
        let coef = if peak > self.env { attack } else { release };
        self.env = peak + (self.env - peak) * coef;
        if self.env < DENORMAL {
            self.env = 0.0;
        }
        20.0 * self.env.max(FLOOR).log10()
    }

    fn reset(&mut self) {
        self.env = 0.0;
    }
}

/// 固定阈值、固定比率的上行 + 下行压缩量（dB），`depth` 缩放全部，`upward` 只缩放上行，
/// `downward` 只缩放下行。
fn gain_db(level_db: f64, depth: f64, upward: f64, downward: f64) -> f64 {
    // 下行：超过 -20 dB 的部分按 4:1 压下去。
    let over = level_db - DOWN_THRESHOLD_DB;
    let down_half = DOWN_KNEE_DB * 0.5;
    let down = if over > down_half {
        -(1.0 - 1.0 / DOWN_RATIO) * over
    } else if over > -down_half {
        // 软拐点：在 ±3 dB 内二次过渡，拧到阈值附近时不会突然压一下。
        -(1.0 - 1.0 / DOWN_RATIO) * (over + down_half).powi(2) / (2.0 * DOWN_KNEE_DB)
    } else {
        0.0
    };

    // 上行：低于 -40 dB 的部分按 1:2 提起来（d = 阈值 - 电平）。
    let d = UP_THRESHOLD_DB - level_db;
    let up_half = UP_KNEE_DB * 0.5;
    let up = if d >= up_half {
        (1.0 - 1.0 / UP_RATIO) * d
    } else if d > -up_half {
        // 软拐点横跨 -60..-20 dB：往下逐渐到满，到 -20 dB 时正好归零。
        (1.0 - 1.0 / UP_RATIO) * (d + up_half).powi(2) / (2.0 * UP_KNEE_DB)
    } else {
        0.0
    };
    let up = up.min(MAX_UP_DB) * upward;

    (down * downward + up) * depth
}

/// 三段上/下行压缩器。
pub struct Ott {
    rate: f64,
    /// 低/中分频点（Hz）；中/高固定在它的 [`RATIO`] 倍处。
    split: f64,
    /// Time 参数（0..1），换采样率时用它重算 attack/release。
    time: f64,
    depth: Smoothed,
    upward: Smoothed,
    downward: Smoothed,
    /// 输入 / 输出增益（线性；`set` 里把 dB 换成线性）。
    in_gain: Smoothed,
    out_gain: Smoothed,
    mix: Smoothed,
    /// 三段各自的输出增益（线性；不逐样本平滑，拖参数时按块换）。
    band_gain: [f64; 3],
    /// 包络上升 / 下降的系数。
    attack: f64,
    release: f64,
    /// 三个频段各一个检波器（左右联动）。
    bands: [Detector; 3],
    /// 左、右声道的分频器。
    channels: [Splitter; 2],
    /// 上一块三段各自的增益衰减（dB，正数，取块内最大值）；`process` 开头清零。
    last_gr: [f32; 3],
    /// 上一块三段各自的输入峰值（dBFS，静音为 [`SILENT_DB`]）。
    last_in: [f32; 3],
}

impl Default for Ott {
    fn default() -> Self {
        Self::new(FALLBACK_RATE)
    }
}

impl Ott {
    pub fn new(rate: f64) -> Self {
        let rate = sanitize_rate(rate);
        let split = DEFAULT_SPLIT.clamp(MIN_SPLIT, MAX_SPLIT);
        let mut s = Self {
            rate,
            split,
            time: 0.5,
            depth: Smoothed::new(rate),
            upward: Smoothed::new(rate),
            downward: Smoothed::new(rate),
            in_gain: Smoothed::new(rate),
            out_gain: Smoothed::new(rate),
            mix: Smoothed::new(rate),
            band_gain: [1.0; 3],
            attack: time_coef(ATTACK_MIN_MS, rate),
            release: time_coef(RELEASE_MIN_MS, rate),
            bands: [Detector::default(); 3],
            channels: [Splitter::new(rate, split); 2],
            last_gr: [0.0; 3],
            last_in: [SILENT_DB; 3],
        };
        // 默认全量压缩、Time 居中、Split 500 Hz、全湿、增益都是 0 dB。
        s.set(1.0, 0.5, 0.0, 0.0, 1.0, 1.0, DEFAULT_SPLIT, 1.0);
        s.set_band_gains([0.0; 3]);
        s.reset();
        s
    }

    /// 新的采样率：滤波器系数和包络时间按新采样率重算，状态清空（换采样率时本来也没有可延续的状态）。
    pub fn set_sample_rate(&mut self, rate: f64) {
        let rate = sanitize_rate(rate);
        if (rate - self.rate).abs() < 0.5 {
            return;
        }
        self.rate = rate;
        self.depth.set_rate(rate);
        self.upward.set_rate(rate);
        self.downward.set_rate(rate);
        self.in_gain.set_rate(rate);
        self.out_gain.set_rate(rate);
        self.mix.set_rate(rate);
        self.update_times();
        let split = self.clamp_split(self.split);
        self.split = split;
        for ch in &mut self.channels {
            *ch = Splitter::new(rate, self.split);
        }
    }

    /// 新参数（顺序同 `lib.rs` 的 `SETTINGS`）：Depth（0..1）、Time（0..1）、输入增益（dB）、
    /// 输出增益（dB）、Upward（0..1）、Downward（0..1）、Split（Hz）、Mix（0..1）。
    pub fn set(&mut self, depth: f64, time: f64, in_gain_db: f64, out_gain_db: f64, upward: f64, downward: f64, split_hz: f64, mix: f64) {
        let sane = |v: f64, fallback: f64| if v.is_finite() { v } else { fallback };
        let depth = sane(depth, 1.0).clamp(0.0, 1.0);
        let upward = sane(upward, 1.0).clamp(0.0, 1.0);
        let downward = sane(downward, 1.0).clamp(0.0, 1.0);
        let time = sane(time, 0.5).clamp(0.0, 1.0);
        let mix = sane(mix, 1.0).clamp(0.0, 1.0);

        self.time = time;
        self.update_times();

        let split = if split_hz.is_finite() { self.clamp_split(split_hz) } else { self.split };
        if (split - self.split).abs() > 0.01 {
            self.split = split;
            for ch in &mut self.channels {
                ch.retune(self.rate, split);
            }
        }

        self.depth.set_target(depth);
        self.upward.set_target(upward);
        self.downward.set_target(downward);
        self.in_gain.set_target(db_to_gain(in_gain_db));
        self.out_gain.set_target(db_to_gain(out_gain_db));
        self.mix.set_target(mix);
    }

    /// 三段各自的输出增益（dB，顺序低 / 中 / 高）。0 dB 时三段相加就是干声。
    pub fn set_band_gains(&mut self, gains_db: [f64; 3]) {
        self.band_gain = gains_db.map(db_to_gain);
    }

    /// 忘掉滤波器与包络里的残留（一首歌从头开始的时候）。
    pub fn reset(&mut self) {
        for ch in &mut self.channels {
            ch.reset();
        }
        for b in &mut self.bands {
            b.reset();
        }
        self.depth.snap();
        self.upward.snap();
        self.downward.snap();
        self.in_gain.snap();
        self.out_gain.snap();
        self.mix.snap();
        self.last_gr = [0.0; 3];
        self.last_in = [SILENT_DB; 3];
    }

    /// 上一块三段各自的增益衰减（dB，正数，块内最大值），顺序低 / 中 / 高。
    pub fn band_reduction_db(&self) -> [f32; 3] {
        self.last_gr
    }

    /// 上一块三段各自的输入峰值（dBFS），顺序低 / 中 / 高。
    pub fn band_input_db(&self) -> [f32; 3] {
        self.last_in
    }

    /// 把 Split 夹进参数范围，并保证 3 倍之后仍在奈奎斯特频率以内。
    fn clamp_split(&self, split: f64) -> f64 {
        let hi = (self.rate * 0.45 / RATIO).min(MAX_SPLIT).max(MIN_SPLIT);
        split.clamp(MIN_SPLIT, hi)
    }

    /// Time → attack / release 系数。
    fn update_times(&mut self) {
        let attack_ms = ATTACK_MIN_MS + (ATTACK_MAX_MS - ATTACK_MIN_MS) * self.time;
        let release_ms = RELEASE_MIN_MS + (RELEASE_MAX_MS - RELEASE_MIN_MS) * self.time;
        self.attack = time_coef(attack_ms, self.rate);
        self.release = time_coef(release_ms, self.rate);
    }

    /// 处理一块立体声；两个声道长度不同时只处理较短的那个长度。处理完顺手记下三段的衰减与输入峰值。
    pub fn process(&mut self, left: &mut [f32], right: &mut [f32]) {
        let n = left.len().min(right.len());
        // 本块内 attack/release 不变，先取出来，免得上百次读字段。
        let (attack, release) = (self.attack, self.release);
        // 本块三段的输入峰值（线性），块尾换成 dBFS。
        let mut peak_in = [0.0f64; 3];
        self.last_gr = [0.0; 3];
        for i in 0..n {
            let depth = self.depth.next();
            let upward = self.upward.next();
            let downward = self.downward.next();
            let in_gain = self.in_gain.next();
            let out_gain = self.out_gain.next();
            let mix = self.mix.next();

            // 输入增益在分频之前，干声也吃同一份，Mix 拧到 0 时输出是「输入 + 输入增益 + 输出增益」。
            let dry_l = left[i] as f64 * in_gain;
            let dry_r = right[i] as f64 * in_gain;
            let (l0, l1, l2) = self.channels[0].split(dry_l);
            let (r0, r1, r2) = self.channels[1].split(dry_r);
            let lo = [l0, l1, l2];
            let ro = [r0, r1, r2];

            let mut wet_l = 0.0;
            let mut wet_r = 0.0;
            for (b, band) in self.bands.iter_mut().enumerate() {
                // 左右联动：两个声道看同一个包络，立体声像不会被压歪。
                let peak = lo[b].abs().max(ro[b].abs());
                if peak > peak_in[b] {
                    peak_in[b] = peak;
                }
                let level = band.level_db(peak, attack, release);
                let total_db = gain_db(level, depth, upward, downward);
                // 增益衰减只记正数：上行压缩是提升，不点亮 GR 表。
                let gr = (-total_db).max(0.0) as f32;
                if gr > self.last_gr[b] {
                    self.last_gr[b] = gr;
                }
                let gain = db_to_gain(total_db) * self.band_gain[b];
                wet_l += lo[b] * gain;
                wet_r += ro[b] * gain;
            }

            left[i] = ((dry_l * (1.0 - mix) + wet_l * mix) * out_gain) as f32;
            right[i] = ((dry_r * (1.0 - mix) + wet_r * mix) * out_gain) as f32;
        }
        for b in 0..3 {
            self.last_in[b] = if peak_in[b] > 0.0 {
                (20.0 * peak_in[b].log10()).max(SILENT_DB as f64) as f32
            } else {
                SILENT_DB
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::TAU;

    /// 测试用的采样率与每次量的长度：1 s，开头 0.25 s 的包络建立不算。
    const RATE: f64 = 48_000.0;
    const FRAMES: usize = 48_000;
    const SKIP: usize = 12_000;

    /// 单频正弦，左右相同。
    fn sine(hz: f64, amp: f64, n: usize) -> Vec<f32> {
        (0..n).map(|i| (amp * (TAU * hz * i as f64 / RATE).sin()) as f32).collect()
    }

    /// 三个单音：100 Hz（低段）、900 Hz（中段）、5 kHz（高段），总 RMS 约 -30 dBFS。
    fn quiet_three_tone(n: usize) -> Vec<f32> {
        // 三个等幅正弦相加的 RMS 是 amp·√(3/2)；要让总 RMS 是 -30 dB，amp 就得先除这个系数。
        let amp = 10f64.powf(-30.0 / 20.0) / 1.5f64.sqrt();
        (0..n)
            .map(|i| {
                let t = i as f64 / RATE;
                let s = (TAU * 100.0 * t).sin() + (TAU * 900.0 * t).sin() + (TAU * 5_000.0 * t).sin();
                (amp * s) as f32
            })
            .collect()
    }

    fn rms(x: &[f32]) -> f64 {
        if x.is_empty() {
            return 0.0;
        }
        (x.iter().map(|v| (*v as f64) * (*v as f64)).sum::<f64>() / x.len() as f64).sqrt()
    }

    fn db(x: f64) -> f64 {
        20.0 * x.max(1e-12).log10()
    }

    /// 用和 DSP 同一套分频器量三段能量（跳过开头，避开滤波器与包络的过渡）。
    fn band_rms(signal: &[f32], split: f64) -> [f64; 3] {
        let mut s = Splitter::new(RATE, split);
        let mut sum = [0.0f64; 3];
        let mut n = 0usize;
        for &x in signal.iter().skip(SKIP) {
            let (low, mid, high) = s.split(x as f64);
            sum[0] += low * low;
            sum[1] += mid * mid;
            sum[2] += high * high;
            n += 1;
        }
        [(sum[0] / n as f64).sqrt(), (sum[1] / n as f64).sqrt(), (sum[2] / n as f64).sqrt()]
    }

    /// 默认参数（全湿、全深度、上下行都 100%）。
    fn full(ott: &mut Ott) {
        ott.set(1.0, 0.5, 0.0, 0.0, 1.0, 1.0, DEFAULT_SPLIT, 1.0);
    }

    /// 恒定 -30 dBFS 的信号经过压缩器后，低/中/高三段能量都该被上行压缩提起来。
    #[test]
    fn a_minus_thirty_db_signal_is_lifted_in_all_three_bands() {
        let input = quiet_three_tone(FRAMES);
        let input_db = db(rms(&input[SKIP..]));
        assert!((input_db + 30.0).abs() < 0.5, "测试信号不是 -30 dBFS：{input_db:+.2} dB");
        let before = band_rms(&input, DEFAULT_SPLIT);

        let mut left = input.clone();
        let mut right = input.clone();
        let mut ott = Ott::new(RATE);
        full(&mut ott);
        ott.process(&mut left, &mut right);
        let after = band_rms(&left, DEFAULT_SPLIT);

        for b in 0..3 {
            let lift = db(after[b]) - db(before[b]);
            assert!(lift > 0.5, "第 {} 段只提升了 {lift:+.2} dB（前 {:.1} dB，后 {:.1} dB），上行压缩没生效", b + 1, db(before[b]), db(after[b]));
        }
        // 整段信号的能量也一起上去。
        let total = db(rms(&left[SKIP..])) - db(rms(&input[SKIP..]));
        assert!(total > 0.8, "整体只提升了 {total:+.2} dB");
        assert!(left.iter().chain(right.iter()).all(|v| v.is_finite()), "输出出现 NaN/inf");
    }

    /// 0 dBFS（1.0 幅度）的正弦高于下行阈值，三段都该被压下来。
    #[test]
    fn a_zero_db_signal_is_pushed_down() {
        let input = sine(1_000.0, 1.0, FRAMES);
        let before = band_rms(&input, DEFAULT_SPLIT);

        let mut left = input.clone();
        let mut right = input.clone();
        let mut ott = Ott::new(RATE);
        full(&mut ott);
        ott.process(&mut left, &mut right);
        let after = band_rms(&left, DEFAULT_SPLIT);

        for b in 0..3 {
            let drop = db(after[b]) - db(before[b]);
            assert!(drop < -2.0, "第 {} 段只被压了 {drop:+.2} dB（前 {:.1} dB，后 {:.1} dB）", b + 1, db(before[b]), db(after[b]));
        }
        let total = db(rms(&left[SKIP..])) - db(rms(&input[SKIP..]));
        assert!(total < -3.0, "整体只被压了 {total:+.2} dB");
        // 三段都压了，GR 表的三个数都该是正的。
        for (b, &gr) in ott.band_reduction_db().iter().enumerate() {
            assert!(gr > 0.0, "第 {} 段的 GR 是 {gr:.2} dB", b + 1);
        }
    }

    /// 三段相加精确还原干声：Depth = 0、Mix = 100%、三段增益都是 0 dB 时输出就是输入。
    #[test]
    fn the_bands_add_back_up_to_the_input() {
        let input = sine(900.0, 0.5, 4_096);
        let mut left = input.clone();
        let mut right = input.clone();
        let mut ott = Ott::new(RATE);
        ott.set(0.0, 0.5, 0.0, 0.0, 1.0, 1.0, DEFAULT_SPLIT, 1.0);
        // set 之后参数还在 10 ms 平滑里，先复位一下，让 Depth 直接落在 0。
        ott.reset();
        ott.process(&mut left, &mut right);

        for (i, (&a, &b)) in left.iter().zip(input.iter()).enumerate() {
            assert!((a - b).abs() < 1e-6, "样点 {i}：{a} 应等于 {b}");
        }
    }

    /// Mix = 0% 原样输出干声（增益都是 0 dB）。
    #[test]
    fn mix_zero_is_dry() {
        let input = sine(1_000.0, 0.5, 2_048);
        let mut left = input.clone();
        let mut right = input.clone();
        let mut ott = Ott::new(RATE);
        ott.set(1.0, 0.5, 0.0, 0.0, 1.0, 1.0, DEFAULT_SPLIT, 0.0);
        // 同上：Mix 直接落在 0，才和干声逐样点相等。
        ott.reset();
        ott.process(&mut left, &mut right);
        assert_eq!(left, input);
        assert_eq!(right, input);
    }

    /// 输入 / 输出增益就是 dB：-6 dB 的输入增益把 -6 dBFS 的正弦变成 -12 dBFS 左右（Mix = 0）。
    #[test]
    fn the_input_and_output_gains_are_db() {
        let input = sine(1_000.0, 0.5, 4_096);
        let mut left = input.clone();
        let mut right = input.clone();
        let mut ott = Ott::new(RATE);
        ott.set(0.0, 0.5, -6.0, 6.0, 1.0, 1.0, DEFAULT_SPLIT, 0.0);
        ott.reset();
        ott.process(&mut left, &mut right);
        let change = db(rms(&left)) - db(rms(&input));
        assert!((change).abs() < 0.1, "-6 dB 进、+6 dB 出应回到原电平，实际 {change:+.2} dB");
    }

    /// 三段各自的输出增益就是 dB：三段都 -6 dB 时，Depth = 0、Mix = 100% 的干声整体小 6 dB。
    #[test]
    fn the_band_gains_are_db() {
        let input = sine(900.0, 0.5, 4_096);
        let mut left = input.clone();
        let mut right = input.clone();
        let mut ott = Ott::new(RATE);
        ott.set(0.0, 0.5, 0.0, 0.0, 1.0, 1.0, DEFAULT_SPLIT, 1.0);
        ott.set_band_gains([-6.0; 3]);
        ott.reset();
        ott.process(&mut left, &mut right);
        let change = db(rms(&left)) - db(rms(&input));
        assert!((change + 6.0).abs() < 0.1, "三段都 -6 dB 时整体应低 6 dB，实际 {change:+.2} dB");
    }

    /// 每块的三段输入峰值与 GR 都记下来了：静音是 -90 dBFS、没有衰减；-30 dB 的三音各段都有电平。
    #[test]
    fn each_block_reports_its_bands() {
        let mut ott = Ott::new(RATE);
        let mut left = vec![0.0f32; 512];
        let mut right = vec![0.0f32; 512];
        ott.process(&mut left, &mut right);
        assert_eq!(ott.band_input_db(), [SILENT_DB; 3]);
        assert_eq!(ott.band_reduction_db(), [0.0; 3]);

        let input = quiet_three_tone(FRAMES);
        let mut left = input.clone();
        let mut right = input.clone();
        let mut ott = Ott::new(RATE);
        full(&mut ott);
        ott.process(&mut left, &mut right);
        let levels = ott.band_input_db();
        let reduction = ott.band_reduction_db();
        for (b, &level) in levels.iter().enumerate() {
            assert!((-40.0..-20.0).contains(&level), "第 {} 段的输入峰值是 {level:.1} dBFS", b + 1);
            assert!(reduction[b] >= 0.0);
        }
    }

    /// Split 的两个极值、Depth/Upward 拉满：输出有限、不发散。
    #[test]
    fn stays_finite_at_the_split_extremes() {
        for &split in &[MIN_SPLIT, MAX_SPLIT] {
            let input = quiet_three_tone(FRAMES);
            let mut left = input.clone();
            let mut right = input.clone();
            let mut ott = Ott::new(RATE);
            ott.set(1.0, 0.0, 0.0, 0.0, 1.0, 1.0, split, 1.0);
            ott.process(&mut left, &mut right);
            assert!(left.iter().chain(right.iter()).all(|v| v.is_finite()), "Split = {split} Hz 时出现 NaN/inf");
            assert!(rms(&left[SKIP..]) > 0.0, "Split = {split} Hz 时输出被压没了");
        }
    }

    /// 换采样率后系数重算，处理不发散。
    #[test]
    fn survives_a_sample_rate_change() {
        let mut ott = Ott::new(RATE);
        ott.set(1.0, 0.5, 0.0, 0.0, 1.0, 1.0, 700.0, 1.0);
        let mut left = sine(1_000.0, 0.5, 1_024);
        let mut right = left.clone();
        ott.process(&mut left, &mut right);

        ott.set_sample_rate(96_000.0);
        ott.set(1.0, 0.5, 0.0, 0.0, 1.0, 1.0, 700.0, 1.0);
        let mut left = sine(1_000.0, 0.5, 1_024);
        let mut right = left.clone();
        ott.process(&mut left, &mut right);
        assert!(left.iter().chain(right.iter()).all(|v| v.is_finite()), "换采样率后出现 NaN/inf");
    }
}
