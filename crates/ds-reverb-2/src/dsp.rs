//! DS Reverb 2 的混响 DSP：Freeverb 结构，输入先低切、再预延迟，最后进梳状 / 全通。
//!
//! 结构：
//!
//! * 每声道 8 个梳状滤波并联、4 个全通串联；延迟长度以 44.1 kHz 的基准长度乘 `rate / 44100`、再乘
//!   Room Size 的 0.55..1.45，右声道的梳状再各多 23 个样点——两条尾巴错开，听感才不是一个点；
//! * 每个梳状的回路上串一只一阶低通（`store = out * (1 - damp) + store * damp`）：Damping 越大，
//!   反复回来的高频掉得越快；
//! * 输入先合成单声道、过一只一阶高通（Low Cut：`y = x - lowpass(x)`），再进预延迟环形线（最长
//!   200 ms），最后才进梳状；干声不走这条路，所以低切只削湿声里的低频；
//! * 湿声分成三路总线（面板底下那三根推子）：干声 `dry`、早期反射 `early`、尾巴 `wet`。早期反射是
//!   预延迟环形线上再取的六个抽头（左右各三根、毫秒级错开），不额外分配，听上去是墙上那几下明确的
//!   反弹；尾巴才是 8 梳状 + 4 全通的扩散声。三路各自乘自己的增益，再按 Mix 做干湿交叉淡化；
//! * 湿声（早期反射 + 尾巴）出全通后再过一只一阶低通（High Cut），然后按 M/S 缩放侧信号得到宽度；
//!   Mode 选 STEREO 时 width 就是侧信号增益，MID/SIDE 时在 mid / side 之间等功率交叉淡化，MONO 时
//!   只留 mid；
//! * 内部全是 f64，进出都是 f32；实时路径不分配（缓冲都在 [`Reverb2::set_sample_rate`] 里建好）、
//!   不 unwrap / panic，参数进 DSP 后先夹回范围，采样率不是正数时退回 48 kHz。
//!
//! 梳状 / 全通用固定容量的环形线，读指针按当前 Room Size 退后相应样点，所以改房间尺寸不需要在
//! 音频线程里重新分配；延迟跳到新长度的那一块可能有轻微跳变，和原版 Freeverb 换反馈量同量级。

use std::f64::consts::TAU;

/// 采样率不是正数（或不是有限数）时的退路。
const FALLBACK_RATE: f64 = 48_000.0;

/// 采样率上限：再高也用不到，止住一条离谱的分配。
const MAX_RATE: f64 = 768_000.0;

/// 预延迟的上限（毫秒），也是环形线的容量。
const MAX_PREDELAY_MS: f64 = 200.0;

/// 44.1 kHz 下 8 个梳状的延迟长度（Freeverb 的原始调音）。
const COMB_TUNING: [usize; 8] = [1116, 1188, 1277, 1356, 1422, 1491, 1557, 1617];

/// 44.1 kHz 下 4 个全通的延迟长度。
const ALLPASS_TUNING: [usize; 4] = [556, 441, 341, 225];

/// 右声道的梳状延迟多这么多样点，两条尾巴才不一样长。
const STEREO_SPREAD: usize = 23;

/// 全通的反馈量（Freeverb 固定 0.5）。
const ALLPASS_FEEDBACK: f64 = 0.5;

/// 干声进梳状前的固定增益（Freeverb 的 fixedgain）：8 个梳状并联起来才不会炸。
const INPUT_GAIN: f64 = 0.015;

/// 湿声的总增益（Freeverb 的 scalewet）。
const WET_GAIN: f64 = 3.0;

/// Room Size 对延迟长度的缩放：0 % 时是 0.55 倍，100 % 时是 1.45 倍。
const MIN_ROOM_SCALE: f64 = 0.55;
const MAX_ROOM_SCALE: f64 = 1.45;

/// 阻尼低通系数的上限：再高就是一条直通的低通了，回路会振。
const MAX_DAMP: f64 = 0.60;

/// Decay 换算成梳状反馈量：0 % 时 0.50，100 % 时 0.985。
const MIN_FEEDBACK: f64 = 0.50;
const FEEDBACK_SPAN: f64 = 0.485;

/// 早期反射的抽头（毫秒、增益）：左三根、右三根，左右错开一点点，听上去才像房间而不是一串回声。
/// 抽头都从预延迟环形线上读，所以不会为了它们多开一条延迟线。
const EARLY_TAPS_L: [(f64, f64); 3] = [(7.0, 1.0), (11.3, -0.7), (17.9, 0.5)];
const EARLY_TAPS_R: [(f64, f64); 3] = [(8.5, 1.0), (13.1, -0.7), (19.7, 0.5)];

/// 早期反射总线的基础增益：六根抽头的绝对值之和是 6.6，再压到 0.5 才不至于盖过尾巴。
const EARLY_GAIN: f64 = 0.5;

/// 一次处理用的参数（顺序同界面上的十二个参数，数值都是“存进去的整数”直接转来的）。
#[derive(Clone, Copy, Debug)]
pub struct Params {
    /// 房间尺寸（%）：缩放梳状 / 全通的延迟长度。
    pub room: f64,
    /// 阻尼（%）：梳状回路低通的系数。
    pub damp: f64,
    /// 预延迟（毫秒）。
    pub predelay_ms: f64,
    /// 立体声宽度（%）。
    pub width: f64,
    /// 低切（Hz，只削湿声）。
    pub lowcut_hz: f64,
    /// 干湿比（%）。
    pub mix: f64,
    /// 衰减（%）：梳状反馈量。
    pub decay: f64,
    /// 高切（Hz，只削湿声）。
    pub highcut_hz: f64,
    /// 0 = STEREO、1 = MID/SIDE、2 = MONO。
    pub mode: u8,
    /// 干声总线（%）：面板底下第一根推子。
    pub dry: f64,
    /// 早期反射总线（%）：第二根推子。
    pub early: f64,
    /// 尾巴总线（%）：第三根推子。
    pub wet: f64,
}

impl Default for Params {
    fn default() -> Self {
        Self {
            room: 55.0,
            damp: 45.0,
            predelay_ms: 20.0,
            width: 90.0,
            lowcut_hz: 120.0,
            mix: 30.0,
            decay: 55.0,
            highcut_hz: 12_000.0,
            mode: 0,
            dry: 100.0,
            early: 30.0,
            wet: 100.0,
        }
    }
}

/// 夹一个参数：有限数夹到 `lo..=hi`，NaN / inf 用 `fallback`。
fn sane(x: f64, lo: f64, hi: f64, fallback: f64) -> f64 {
    if x.is_finite() { x.clamp(lo, hi) } else { fallback }
}

/// 一只一阶低通的状态：`z[n] = x[n] + (z[n-1] - x[n]) * a`，`a = exp(-2π fc / sr)`。
#[derive(Clone, Copy, Debug, Default)]
struct OnePole {
    z: f64,
}

impl OnePole {
    fn process(&mut self, x: f64, a: f64) -> f64 {
        self.z = x + (self.z - x) * a;
        self.z
    }

    fn reset(&mut self) {
        self.z = 0.0;
    }
}

/// 一个梳状滤波：一条固定容量的环形缓冲，读指针按 `delay` 退后，回路上串一只一阶低通。
#[derive(Clone, Debug, Default)]
struct Comb {
    buf: Vec<f64>,
    write: usize,
    /// 回路低通的状态。
    store: f64,
}

impl Comb {
    /// 按最大房间尺寸建好容量（只在换采样率时调用，实时路径里不再分配）。
    fn set_capacity(&mut self, cap: usize) {
        self.buf.clear();
        self.buf.resize(cap.max(2), 0.0);
        self.reset();
    }

    fn reset(&mut self) {
        self.buf.fill(0.0);
        self.write = 0;
        self.store = 0.0;
    }

    /// 读出一个样点、写回「输入 + 阻尼后的反馈」，写指针前移一格。
    fn process(&mut self, x: f64, feedback: f64, damp: f64, delay: usize) -> f64 {
        let n = self.buf.len();
        if n < 2 {
            return 0.0;
        }
        // 指针只在 0..n 里走；延迟至少 1、最多 n-1，读写不会撞在同一个格子上。
        let write = if self.write < n { self.write } else { 0 };
        let delay = delay.clamp(1, n - 1);
        let read = (write + n - delay) % n;
        let out = self.buf.get(read).copied().unwrap_or(0.0);
        self.store = out * (1.0 - damp) + self.store * damp;
        if let Some(slot) = self.buf.get_mut(write) {
            *slot = x + self.store * feedback;
        }
        self.write = if write + 1 >= n { 0 } else { write + 1 };
        out
    }
}

/// 一个全通：固定容量的延迟线，读指针按 `delay` 退后，反馈固定 0.5。
#[derive(Clone, Debug, Default)]
struct Allpass {
    buf: Vec<f64>,
    write: usize,
}

impl Allpass {
    fn set_capacity(&mut self, cap: usize) {
        self.buf.clear();
        self.buf.resize(cap.max(2), 0.0);
        self.reset();
    }

    fn reset(&mut self) {
        self.buf.fill(0.0);
        self.write = 0;
    }

    fn process(&mut self, x: f64, delay: usize) -> f64 {
        let n = self.buf.len();
        if n < 2 {
            return x;
        }
        let write = if self.write < n { self.write } else { 0 };
        let delay = delay.clamp(1, n - 1);
        let read = (write + n - delay) % n;
        let buf_out = self.buf.get(read).copied().unwrap_or(0.0);
        let out = buf_out - x;
        if let Some(slot) = self.buf.get_mut(write) {
            *slot = x + buf_out * ALLPASS_FEEDBACK;
        }
        self.write = if write + 1 >= n { 0 } else { write + 1 };
        out
    }
}

/// 立体声混响：每声道 8 梳状 + 4 全通，前面一串低切与预延迟，后面高切与 M/S 宽度。
#[derive(Clone, Debug)]
pub struct Reverb2 {
    rate: f64,
    /// `rate / 44100`，梳状 / 全通调音的缩放。
    rate_scale: f64,
    combs_l: [Comb; 8],
    combs_r: [Comb; 8],
    aps_l: [Allpass; 4],
    aps_r: [Allpass; 4],
    /// 预延迟环形线（单声道：湿声本来就是单声道合出来的），容量 [`MAX_PREDELAY_MS`]。
    pre: Vec<f64>,
    pre_write: usize,
    /// 低切那只一阶低通的状态（高通 = 输入减它的输出）。
    low: OnePole,
    /// 高切：左右各一只一阶低通。
    high_l: OnePole,
    high_r: OnePole,
}

impl Reverb2 {
    /// 以 `rate` 建好所有缓冲；`rate` 不是正数时用 48 kHz。
    pub fn new(rate: f64) -> Self {
        let mut r = Self {
            rate: FALLBACK_RATE,
            rate_scale: FALLBACK_RATE / 44_100.0,
            combs_l: std::array::from_fn(|_| Comb::default()),
            combs_r: std::array::from_fn(|_| Comb::default()),
            aps_l: std::array::from_fn(|_| Allpass::default()),
            aps_r: std::array::from_fn(|_| Allpass::default()),
            pre: Vec::new(),
            pre_write: 0,
            low: OnePole::default(),
            high_l: OnePole::default(),
            high_r: OnePole::default(),
        };
        r.set_sample_rate(rate);
        r
    }

    /// 换采样率：所有缓冲按新采样率、按最大房间尺寸重建，并清空状态。实时路径里唯一的分配就发生在
    /// 这里（`set_sample_rate` 不在音频线程里）。
    pub fn set_sample_rate(&mut self, rate: f64) {
        self.rate = if rate.is_finite() && rate > 0.0 { rate.min(MAX_RATE) } else { FALLBACK_RATE };
        self.rate_scale = self.rate / 44_100.0;
        // 容量按最大 Room Size 留足，运行时只改读指针，不 resize。
        let rate_scale = self.rate_scale;
        let cap = |t: usize| ((t as f64 * rate_scale * MAX_ROOM_SCALE).round() as usize + 2).max(2);
        for (i, c) in self.combs_l.iter_mut().enumerate() {
            c.set_capacity(cap(COMB_TUNING[i]));
        }
        for (i, c) in self.combs_r.iter_mut().enumerate() {
            c.set_capacity(cap(COMB_TUNING[i] + STEREO_SPREAD));
        }
        for (i, a) in self.aps_l.iter_mut().enumerate() {
            a.set_capacity(cap(ALLPASS_TUNING[i]));
        }
        for (i, a) in self.aps_r.iter_mut().enumerate() {
            a.set_capacity(cap(ALLPASS_TUNING[i]));
        }
        let pre_len = (MAX_PREDELAY_MS * 0.001 * self.rate).ceil() as usize + 2;
        self.pre = vec![0.0; pre_len];
        self.reset();
    }

    /// 清空所有延迟线与滤波器状态：一首歌的开头不该带着上一首的尾巴。
    pub fn reset(&mut self) {
        for c in self.combs_l.iter_mut().chain(self.combs_r.iter_mut()) {
            c.reset();
        }
        for a in self.aps_l.iter_mut().chain(self.aps_r.iter_mut()) {
            a.reset();
        }
        self.pre.fill(0.0);
        self.pre_write = 0;
        self.low.reset();
        self.high_l.reset();
        self.high_r.reset();
    }

    /// 处理一块。参数越界一律夹回：Room / Damp / Decay / Width / Mix / Dry / Early / Wet 0..100、
    /// Pre-Delay 0..200 ms、Low Cut 20..1000 Hz、High Cut 1..20 kHz，Mode 0..2；低切 / 高切都压在
    /// 奈奎斯特以下。
    ///
    /// 实时路径里没有分配，也没有会 panic 的地方；`mix` 为 0 且 Dry 在 100 % 时输出逐样点等于输入。
    pub fn process(&mut self, left: &mut [f32], right: &mut [f32], p: Params) {
        let n = left.len().min(right.len());
        if n == 0 {
            return;
        }

        // 参数先夹回范围，再换算成增益 / 系数。
        let room = sane(p.room, 0.0, 100.0, 55.0);
        let feedback = (MIN_FEEDBACK + FEEDBACK_SPAN * sane(p.decay, 0.0, 100.0, 55.0) / 100.0).clamp(0.0, 0.985);
        let damp = (sane(p.damp, 0.0, 100.0, 45.0) / 100.0 * MAX_DAMP).clamp(0.0, MAX_DAMP);
        let predelay = sane(p.predelay_ms, 0.0, MAX_PREDELAY_MS, 20.0);
        let width = sane(p.width, 0.0, 100.0, 90.0) / 100.0;
        let lowcut = sane(p.lowcut_hz, 20.0, 1000.0, 120.0).min(self.rate * 0.45);
        let highcut = sane(p.highcut_hz, 1000.0, 20_000.0, 12_000.0).min(self.rate * 0.45);
        let mix = sane(p.mix, 0.0, 100.0, 30.0) / 100.0;
        let dry_amt = 1.0 - mix;
        // 三根推子：干声、早期反射、尾巴各一级增益（相对电平，0 % 就是把这路关掉）。
        let dry_gain = sane(p.dry, 0.0, 100.0, 100.0) / 100.0;
        let early_gain = sane(p.early, 0.0, 100.0, 30.0) / 100.0;
        let wet_gain = sane(p.wet, 0.0, 100.0, 100.0) / 100.0;
        let mode = p.mode.min(2);

        // 低切 / 高切两只一阶滤波的系数，和预延迟的样点整数延迟。
        let a_lo = (-TAU * lowcut / self.rate).exp();
        let a_hi = (-TAU * highcut / self.rate).exp();
        let pre_len = self.pre.len();
        let pre_delay = if pre_len > 1 {
            ((predelay * 0.001 * self.rate).round() as usize).min(pre_len - 1)
        } else {
            0
        };
        // 早期反射六根抽头的样点延迟（栈上定长数组，不分配）。
        let tap_l: [usize; 3] = std::array::from_fn(|k| (EARLY_TAPS_L[k].0 * 0.001 * self.rate).round() as usize);
        let tap_r: [usize; 3] = std::array::from_fn(|k| (EARLY_TAPS_R[k].0 * 0.001 * self.rate).round() as usize);

        // Room Size 缩放延迟长度。数组很短，放在栈上；`from_fn` 不分配。
        let scale = MIN_ROOM_SCALE + (MAX_ROOM_SCALE - MIN_ROOM_SCALE) * room / 100.0;
        let comb_l: [usize; 8] = std::array::from_fn(|i| {
            (COMB_TUNING[i] as f64 * self.rate_scale * scale).round() as usize
        });
        let comb_r: [usize; 8] = std::array::from_fn(|i| {
            (COMB_TUNING[i] as f64 * self.rate_scale * scale).round() as usize + STEREO_SPREAD
        });
        let ap_l: [usize; 4] = std::array::from_fn(|i| {
            (ALLPASS_TUNING[i] as f64 * self.rate_scale * scale).round() as usize
        });

        for i in 0..n {
            let dry_l = left[i] as f64;
            let dry_r = right[i] as f64;

            // 湿声先合成单声道，再过低切（一阶高通 = 输入减一阶低通）。
            let mut x = (dry_l + dry_r) * 0.5;
            x -= self.low.process(x, a_lo);

            // 预延迟 + 早期反射：写进环形线，再从更早的格子里读主延迟与六根抽头。`pre_delay` 为 0 时
            // 主延迟就是当前样点；抽头永远比主延迟更早，读的是同一根线，不另开缓冲。
            let mut er_l = 0.0;
            let mut er_r = 0.0;
            if pre_len > 0 {
                let w = if self.pre_write < pre_len { self.pre_write } else { 0 };
                if let Some(slot) = self.pre.get_mut(w) {
                    *slot = x;
                }
                let at = |d: usize| {
                    let d = d.min(pre_len - 1);
                    self.pre.get((w + pre_len - d) % pre_len).copied().unwrap_or(0.0)
                };
                x = at(pre_delay);
                for (k, &(_, gain)) in EARLY_TAPS_L.iter().enumerate() {
                    er_l += at(pre_delay + tap_l[k]) * gain;
                }
                for (k, &(_, gain)) in EARLY_TAPS_R.iter().enumerate() {
                    er_r += at(pre_delay + tap_r[k]) * gain;
                }
                self.pre_write = if w + 1 >= pre_len { 0 } else { w + 1 };
            }

            // 进梳状：先缩到固定增益，再 8 个梳状并联相加。
            let feed = x * INPUT_GAIN;
            let mut wet_l = 0.0;
            let mut wet_r = 0.0;
            for ((cl, &dl), (cr, &dr)) in self
                .combs_l
                .iter_mut()
                .zip(comb_l.iter())
                .zip(self.combs_r.iter_mut().zip(comb_r.iter()))
            {
                wet_l += cl.process(feed, feedback, damp, dl);
                wet_r += cr.process(feed, feedback, damp, dr);
            }

            // 4 个全通串联，把梳状的金属味磨掉。
            for (ap, &d) in self.aps_l.iter_mut().zip(ap_l.iter()) {
                wet_l = ap.process(wet_l, d);
            }
            for (ap, &d) in self.aps_r.iter_mut().zip(ap_l.iter()) {
                wet_r = ap.process(wet_r, d);
            }

            // 三路总线在这里合起来：早期反射 + 尾巴各乘自己的推子增益（干声在最后和它们按 Mix 交叉）。
            wet_l = er_l * EARLY_GAIN * early_gain + wet_l * WET_GAIN * wet_gain;
            wet_r = er_r * EARLY_GAIN * early_gain + wet_r * WET_GAIN * wet_gain;

            // 高切：只削湿声的高频，干声不动。
            wet_l = self.high_l.process(wet_l, a_hi);
            wet_r = self.high_r.process(wet_r, a_hi);

            // 宽度 / 模式：先变 M/S，再按模式解码。
            let mid = (wet_l + wet_r) * 0.5;
            let side = (wet_l - wet_r) * 0.5;
            let (out_l, out_r) = match mode {
                // MID/SIDE：在 mid / side 之间等功率交叉淡化，width = 0 全是 mid，100 全是 side。
                1 => {
                    let mg = (1.0 - width).sqrt();
                    let sg = width.sqrt();
                    (mid * mg + side * sg, mid * mg - side * sg)
                }
                // MONO：只留 mid，左右完全一样。
                2 => (mid, mid),
                // STEREO：侧信号乘 width，和原来的做法一样。
                _ => (mid + side * width, mid - side * width),
            };

            left[i] = (dry_l * dry_gain * dry_amt + out_l * mix) as f32;
            right[i] = (dry_r * dry_gain * dry_amt + out_r * mix) as f32;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f64 = 48_000.0;

    /// 一个只有第 0 个样点是 1 的冲激，左右相同。
    fn impulse(n: usize) -> (Vec<f32>, Vec<f32>) {
        let mut l = vec![0.0; n];
        let mut r = vec![0.0; n];
        l[0] = 1.0;
        r[0] = 1.0;
        (l, r)
    }

    /// `x` 在 `from..to` 秒之间的均方根。
    fn rms(x: &[f32], from: f64, to: f64) -> f64 {
        let a = ((from * RATE) as usize).min(x.len());
        let b = ((to * RATE) as usize).min(x.len());
        if b <= a {
            return 0.0;
        }
        let sum: f64 = x[a..b].iter().map(|v| (*v as f64) * (*v as f64)).sum();
        (sum / (b - a) as f64).sqrt()
    }

    /// 全湿的一组参数：早期反射关掉，只有尾巴（`dry` 留在 100 %，好让 mix = 0 的用例逐样点过得去）。
    fn wet() -> Params {
        Params {
            room: 70.0,
            damp: 45.0,
            predelay_ms: 20.0,
            width: 80.0,
            lowcut_hz: 20.0,
            mix: 100.0,
            decay: 70.0,
            highcut_hz: 20_000.0,
            mode: 0,
            dry: 100.0,
            early: 0.0,
            wet: 100.0,
        }
    }

    /// 干声推子只削干声：Mix 拉到 0（全是干声）时把 Dry 关掉，输出就该是干净的静音。
    #[test]
    fn the_dry_fader_trims_only_the_dry_path() {
        let mut r = Reverb2::new(RATE);
        let n = 4_800;
        let l: Vec<f32> = (0..n).map(|i| (i as f32 * 0.017).sin() * 0.5).collect();
        let mut right = l.clone();
        let mut left = l.clone();
        r.process(&mut left, &mut right, Params { mix: 0.0, dry: 0.0, ..wet() });
        assert!(left.iter().chain(right.iter()).all(|x| *x == 0.0), "Dry 关掉之后还有干声");
    }

    /// 早期反射和尾巴是两个总线：只开早期反射时，抽头的位置（7 ms 起）有能量、50 ms 之后干净；
    /// 只开尾巴时 7..20 ms 那一段比早期反射那条路弱得多——两根推子确实各管一路。
    #[test]
    fn early_reflections_are_their_own_bus() {
        let n = (RATE * 0.5) as usize;

        let mut er_only = Reverb2::new(RATE);
        let (mut l1, mut r1) = impulse(n);
        er_only.process(&mut l1, &mut r1, Params { predelay_ms: 0.0, early: 100.0, wet: 0.0, ..wet() });

        let mut tail_only = Reverb2::new(RATE);
        let (mut l2, mut r2) = impulse(n);
        tail_only.process(&mut l2, &mut r2, Params { predelay_ms: 0.0, early: 0.0, wet: 100.0, ..wet() });

        // 第一根抽头在 7 ms：5 ms 之前没有东西，7..20 ms 之间有三根抽头。
        let before = (0.005 * RATE) as usize;
        assert!(l1[..before].iter().all(|x| x.abs() < 1e-9), "早期反射来早了");
        assert!(rms(&l1, 0.007, 0.020) > 1e-6, "早期反射没有出来");
        // 同时刻尾巴那条路还只是刚起振，量级小得多。
        assert!(rms(&l1, 0.007, 0.020) > rms(&l2, 0.007, 0.020) * 4.0, "早期反射和尾巴混在一起了");
        // 早期反射是离散的几下，50 ms 之后就是干净的；尾巴不是。
        assert!(rms(&l1, 0.05, 0.2) < 1e-3, "早期反射总线不该拖尾巴");
        assert!(rms(&l2, 0.05, 0.2) > 1e-7, "尾巴总线没有接上");
    }

    /// mix = 0 时湿声一点都不掺，输出逐样点等于输入（低切、预延迟都不该漏到干声上）。
    #[test]
    fn mix_at_zero_passes_the_dry_signal() {
        let mut r = Reverb2::new(RATE);
        let n = 4_800;
        let l: Vec<f32> = (0..n).map(|i| (i as f32 * 0.017).sin() * 0.5).collect();
        let mut right = l.clone();
        let mut left = l.clone();
        r.process(&mut left, &mut right, Params { mix: 0.0, ..wet() });
        assert_eq!(left, l);
        assert_eq!(right, l);
    }

    /// 一个冲激之后应该留下一条尾巴：先是预延迟的一段静音，然后能量铺开，再随时间一路衰减。
    #[test]
    fn an_impulse_leaves_a_tail_that_decays() {
        let mut r = Reverb2::new(RATE);
        let n = (RATE * 2.0) as usize;
        let (mut l, mut right) = impulse(n);
        // 全湿、Room 70 %、Damp 45 %、预延迟 20 ms、Decay 70 %。
        r.process(&mut l, &mut right, wet());

        // 前 20 ms 是预延迟，全湿时该是静音。
        let pre = (0.02 * RATE) as usize - 2;
        assert!(l[..pre].iter().all(|x| x.abs() < 1e-9), "预延迟之前不该有湿声");
        // 尾巴确实在（不是一路静音到结束）。
        assert!(l[pre..].iter().any(|x| x.abs() > 1e-6), "冲激之后没有尾巴");

        // 0.3 s 之后能量应该一段比一段小。
        let windows = [(0.30, 0.60), (0.60, 0.90), (0.90, 1.20), (1.20, 1.50)];
        let energy: Vec<f64> = windows.iter().map(|&(a, b)| rms(&l, a, b)).collect();
        assert!(energy[0] > 1e-5, "尾巴一开始就太弱：{:?}", energy);
        for k in 1..energy.len() {
            assert!(
                energy[k] < energy[k - 1],
                "尾巴没有随时间衰减：{:.9} 不小于 {:.9}（{:?}）",
                energy[k],
                energy[k - 1],
                energy
            );
        }
    }

    /// `reset` 之后延迟线与滤波器都空掉：再喂静音，出来的必须是干净的全零。
    #[test]
    fn reset_silences_the_tail() {
        let mut r = Reverb2::new(RATE);
        let n = 24_000;
        let (mut l, mut right) = impulse(n);
        r.process(&mut l, &mut right, wet());
        assert!(l.iter().any(|x| x.abs() > 1e-6), "冲激之后没有尾巴");

        r.reset();
        let m = 4_800;
        let mut quiet_l = vec![0.0; m];
        let mut quiet_r = vec![0.0; m];
        r.process(&mut quiet_l, &mut quiet_r, wet());
        assert!(quiet_l.iter().chain(quiet_r.iter()).all(|x| *x == 0.0), "reset 之后还有声音");
    }

    /// MONO 模式把湿声收成 mid，左右输出应当完全一样（干声也全湿，不掺进来）。
    #[test]
    fn mono_mode_outputs_the_same_wet_signal_on_both_sides() {
        let mut r = Reverb2::new(RATE);
        let n = 12_000;
        let mut l = vec![0.0f32; n];
        let mut right = vec![0.0f32; n];
        l[0] = 1.0;
        right[0] = -0.35;
        r.process(&mut l, &mut right, Params { mode: 2, ..wet() });
        for (a, b) in l.iter().zip(right.iter()) {
            assert!((*a - *b).abs() < 1e-9, "MONO 模式左右不一样：{a} / {b}");
        }
    }

    /// 高切 / 低切的参数改变频响，而不是只改界面：全湿时把高切拉低，尾巴的高频能量应明显变少。
    #[test]
    fn high_cut_darkens_the_tail() {
        let n = 24_000;
        let mut bright = Reverb2::new(RATE);
        let (mut l1, mut r1) = impulse(n);
        bright.process(&mut l1, &mut r1, Params { highcut_hz: 20_000.0, ..wet() });

        let mut dark = Reverb2::new(RATE);
        let (mut l2, mut r2) = impulse(n);
        dark.process(&mut l2, &mut r2, Params { highcut_hz: 1_500.0, ..wet() });

        // 高频用相邻样点的差分能量看；低切后它应该小一截。
        let hf = |x: &[f32]| -> f64 {
            let a = (0.2 * RATE) as usize;
            x[a..].windows(2).map(|w| ((w[1] - w[0]) as f64).powi(2)).sum()
        };
        assert!(hf(&l2) < hf(&l1) * 0.9, "高切没有削掉高频");
    }
}
