//! DS Multi Delay 的 DSP：每个声道一条 2.4 秒的环形缓冲，三个抽头、等功率声像和一阶平滑读延迟。
//!
//! 三个抽头各自在 `time × tap / 100` 处从缓冲里读（线性插值）：抽头 1 靠左、抽头 2 居中、抽头 3 靠右，
//! 按 `spread` 在左右之间做等功率分配。读延迟用 20 ms 的一阶平滑跟着参数走，免得拧旋钮时出现拉链。
//!
//! 反馈把三个抽头的和乘反馈量写回缓冲。三个抽头会同时读到同一份信号，所以写回时按 1/3 归一：三份合起来
//! 才是设定的反馈量，不然 `spread = 0` 时三份叠在一条路上，环路增益会到三倍、直接自激。
//!
//! 全部用 `f64` 算，缓冲也是 `f64`；[`MultiDelay::process`] 里不分配、不 panic。采样率非正（或非有限）
//! 退回 48 kHz，参数进 DSP 时再夹一次，采样率、块长、参数里有垃圾值也只是安静地退回安全值。

/// 采样率无效时的退路。
const FALLBACK_RATE: f64 = 48_000.0;

/// 缓冲按 2.4 秒分配：最长的抽头是 1200 ms × 200%。
const MAX_SECONDS: f64 = 2.4;

/// 三个抽头。
const TAPS: usize = 3;

/// 读延迟一阶平滑的时间常数（秒）。
const SMOOTH_SECONDS: f64 = 0.020;

/// 缓冲比 2.4 秒多留几个样点：线性插值要读下一个样点，回绕时也不碰边界。
const MARGIN: usize = 4;

/// 写回缓冲的样点上限：万一参数或输入里混进极端值，也不让反馈无限长上去。
const CEILING: f64 = 16.0;

/// 三个抽头的延迟线：两个声道的环形缓冲 + 三个抽头的平滑读位置。
pub struct MultiDelay {
    /// 采样率（Hz），构造和 [`MultiDelay::set_sample_rate`] 时定下来。
    rate: f64,
    /// 每条环形缓冲的长度（样点）。
    len: usize,
    /// 当前写入位置。
    write: usize,
    /// 左 / 右声道的环形缓冲。
    buf_l: Vec<f64>,
    buf_r: Vec<f64>,
    /// 三个抽头当前（平滑后）的读延迟，单位样点。
    smooth: [f64; TAPS],
    /// 一阶平滑每样点的系数。
    coef: f64,
    /// 第一块时直接落到目标延迟上，不从 0 样点滑过去。
    primed: bool,
}

impl MultiDelay {
    /// 按采样率建一个空的延迟线；`rate` 无效时按 48 kHz。
    pub fn new(rate: f64) -> Self {
        let mut fx = Self {
            rate: FALLBACK_RATE,
            len: 0,
            write: 0,
            buf_l: Vec::new(),
            buf_r: Vec::new(),
            smooth: [0.0; TAPS],
            coef: 0.0,
            primed: false,
        };
        fx.set_sample_rate(rate);
        fx
    }

    /// 换采样率：重分配 2.4 秒的缓冲，清空延迟线与平滑状态。采样率非正（或非有限）时按 48 kHz。
    ///
    /// 只应在初始化 / 宿主换采样率时调用；[`MultiDelay::process`] 里不会走到这里。
    pub fn set_sample_rate(&mut self, rate: f64) {
        let rate = if rate.is_finite() && rate > 0.0 { rate } else { FALLBACK_RATE };
        self.rate = rate;
        let len = ((MAX_SECONDS * rate).ceil() as usize).saturating_add(MARGIN).max(MARGIN * 2);
        if self.len != len {
            // 分配只发生在这里，音频线程的 `process` 只读写已经有的缓冲。
            self.buf_l = vec![0.0; len];
            self.buf_r = vec![0.0; len];
        } else {
            self.buf_l.fill(0.0);
            self.buf_r.fill(0.0);
        }
        self.len = len;
        self.write = 0;
        self.smooth = [0.0; TAPS];
        self.primed = false;
        let coef = 1.0 - (-1.0 / (SMOOTH_SECONDS * rate)).exp();
        self.coef = if coef.is_finite() { coef.clamp(0.0, 1.0) } else { 1.0 };
    }

    /// 清空延迟线与平滑状态（相当于回到歌曲开头）。
    pub fn reset(&mut self) {
        self.buf_l.fill(0.0);
        self.buf_r.fill(0.0);
        self.write = 0;
        self.smooth = [0.0; TAPS];
        self.primed = false;
    }

    /// 处理一块：`time_ms` 是基准延迟（20..1200 ms），`tap1..3` 是相对 Time 的百分比（25..200），
    /// `feedback` / `spread` / `mix` 都是 0..100 的百分比。超出范围的参数按边界夹取。
    #[allow(clippy::too_many_arguments)]
    pub fn process(
        &mut self,
        left: &mut [f32],
        right: &mut [f32],
        time_ms: f64,
        tap1: f64,
        tap2: f64,
        tap3: f64,
        feedback: f64,
        spread: f64,
        mix: f64,
    ) {
        let len = self.len;
        if len < MARGIN * 2 || self.buf_l.len() < len || self.buf_r.len() < len {
            return;
        }
        let n = left.len().min(right.len());
        if n == 0 {
            return;
        }

        let time = sane(time_ms, 20.0, 1200.0);
        let taps = [sane(tap1, 25.0, 200.0), sane(tap2, 25.0, 200.0), sane(tap3, 25.0, 200.0)];
        // 反馈量 0..80 %；三个抽头按 1/3 归一（三份合起来才是设定的反馈量）。
        let fb = sane(feedback, 0.0, 80.0) / 100.0 / TAPS as f64;
        let spread = sane(spread, 0.0, 100.0) / 100.0;
        let mix = sane(mix, 0.0, 100.0) / 100.0;
        let rate = if self.rate.is_finite() && self.rate > 0.0 { self.rate } else { FALLBACK_RATE };
        let max_delay = len.saturating_sub(MARGIN) as f64;

        // 每个抽头的目标延迟（样点）：time × tap%，夹在缓冲里。
        let targets: [f64; TAPS] = std::array::from_fn(|t| {
            (time * taps[t] / 100.0 * 0.001 * rate).clamp(1.0, max_delay)
        });

        // 抽头 1 在左、2 在中、3 在右；spread 决定它们离开中间多远（等功率）。
        let gains: [(f64, f64); TAPS] = std::array::from_fn(|t| pan_gains((t as f64 - 1.0) * spread));

        // 第一块直接落在目标上：从 0 样点滑过去会把最早的几个抽头读错位。
        if !self.primed {
            self.smooth = targets;
            self.primed = true;
        }

        for i in 0..n {
            // 一阶平滑：参数变的时候读位置慢慢滑过去，而不是一步跳过去（防拉链）。
            for t in 0..TAPS {
                let d = self.smooth[t];
                self.smooth[t] = d + (targets[t] - d) * self.coef;
            }

            let mut tl = [0.0; TAPS];
            let mut tr = [0.0; TAPS];
            for t in 0..TAPS {
                let d = self.smooth[t].clamp(1.0, max_delay);
                tl[t] = read(&self.buf_l, len, self.write, d);
                tr[t] = read(&self.buf_r, len, self.write, d);
            }

            let dry_l = left.get(i).copied().map_or(0.0, |x| x) as f64;
            let dry_r = right.get(i).copied().map_or(0.0, |x| x) as f64;

            let wet_l = tl[0] * gains[0].0 + tl[1] * gains[1].0 + tl[2] * gains[2].0;
            let wet_r = tr[0] * gains[0].1 + tr[1] * gains[1].1 + tr[2] * gains[2].1;

            // 反馈：三个抽头的和乘反馈量，写回这一刻的缓冲。
            let fb_l = (tl[0] + tl[1] + tl[2]) * fb;
            let fb_r = (tr[0] + tr[1] + tr[2]) * fb;
            if let Some(slot) = self.buf_l.get_mut(self.write) {
                *slot = limit(dry_l + fb_l);
            }
            if let Some(slot) = self.buf_r.get_mut(self.write) {
                *slot = limit(dry_r + fb_r);
            }

            // 干湿比：mix = 0 时输出就是输入本身。
            let out_l = dry_l + (wet_l - dry_l) * mix;
            let out_r = dry_r + (wet_r - dry_r) * mix;
            if let Some(slot) = left.get_mut(i) {
                *slot = out_l as f32;
            }
            if let Some(slot) = right.get_mut(i) {
                *slot = out_r as f32;
            }

            self.write += 1;
            if self.write >= len {
                self.write = 0;
            }
        }
    }
}

impl Default for MultiDelay {
    fn default() -> Self {
        Self::new(FALLBACK_RATE)
    }
}

/// 把 `v` 夹进 `lo..=hi`；非有限值退回 `lo`（参数里的 NaN / inf 不许污染反馈）。
fn sane(v: f64, lo: f64, hi: f64) -> f64 {
    if v.is_finite() { v.clamp(lo, hi) } else { lo }
}

/// 写回缓冲的样点：非有限值归零，极端值夹到 [`CEILING`]。
fn limit(v: f64) -> f64 {
    if v.is_finite() { v.clamp(-CEILING, CEILING) } else { 0.0 }
}

/// 等功率声像：`pan` -1 全左、0 全中、+1 全右，返回 (左增益, 右增益)。
fn pan_gains(pan: f64) -> (f64, f64) {
    let angle = (sane(pan, -1.0, 1.0) + 1.0) * std::f64::consts::FRAC_PI_4;
    (angle.cos(), angle.sin())
}

/// 从环形缓冲里读 `delay` 个样点之前的样点，中间做线性插值。
fn read(buf: &[f64], len: usize, write: usize, delay: f64) -> f64 {
    if len == 0 || delay <= 0.0 {
        return 0.0;
    }
    let lenf = len as f64;
    let mut pos = write as f64 - delay;
    // delay 最大是 len - MARGIN，正常一次就够；`while` 只是兜住垃圾值。
    while pos < 0.0 {
        pos += lenf;
    }
    while pos >= lenf {
        pos -= lenf;
    }
    let base = pos.floor();
    let mut i0 = base as usize;
    if i0 >= len {
        i0 %= len;
    }
    let frac = pos - base;
    let i1 = if i0 + 1 == len { 0 } else { i0 + 1 };
    let a = buf.get(i0).copied().map_or(0.0, |x| x);
    let b = buf.get(i1).copied().map_or(0.0, |x| x);
    a + (b - a) * frac
}

#[cfg(test)]
mod tests {
    use super::*;

    /// mix = 0 时完全是直通：一点湿声都不许混进来。
    #[test]
    fn mix_zero_is_a_clean_passthrough() {
        let mut d = MultiDelay::new(48_000.0);
        let mut left: Vec<f32> = (0..64).map(|i| (i as f32 * 0.031).sin()).collect();
        let mut right: Vec<f32> = (0..64).map(|i| (i as f32 * 0.017).cos()).collect();
        let want_l = left.clone();
        let want_r = right.clone();
        d.process(&mut left, &mut right, 300.0, 50.0, 100.0, 150.0, 30.0, 50.0, 0.0);
        assert_eq!(left, want_l);
        assert_eq!(right, want_r);
    }

    /// 抽头 1 在 time × 50% 处读：1000 ms → 500 ms（48 kHz 下 24000 个样点），左声道先响，
    /// 右声道（抽头 1 靠左、其余抽头更晚）在这一刻还是静音。
    #[test]
    fn the_first_tap_lands_on_its_delay() {
        let rate = 48_000.0;
        let mut d = MultiDelay::new(rate);
        let n = 40_000usize;
        let mut left = vec![0.0f32; n];
        let mut right = vec![0.0f32; n];
        left[0] = 1.0;
        right[0] = 1.0;
        // 抽头 1 硬左（spread = 100），抽头 2 / 3 的时间更晚，不会抢先。
        d.process(&mut left, &mut right, 1000.0, 50.0, 100.0, 150.0, 0.0, 100.0, 100.0);

        let delay = (1000.0 * 50.0 / 100.0 * 0.001 * rate).round() as usize; // 24000
        assert_eq!(delay, 24_000);
        assert!(left[..delay].iter().all(|x| x.abs() < 1e-9), "抽头 1 的延迟之前不该有声音");
        assert!((left[delay] - 1.0).abs() < 1e-3, "左声道的第一个抽头应在 {delay} 处：{}", left[delay]);
        assert!(right[delay].abs() < 1e-6, "抽头 1 硬左，右声道这时不该有它");
    }

    /// 反馈让后来的回声一次比一次小；三个抽头都在 25% 时每 1200 个样点一次，衰减比等于反馈量。
    #[test]
    fn feedback_echoes_decay() {
        let rate = 48_000.0;
        let mut d = MultiDelay::new(rate);
        let n = 6_000usize;
        let mut left = vec![0.0f32; n];
        let mut right = vec![0.0f32; n];
        left[0] = 1.0;
        right[0] = 1.0;
        d.process(&mut left, &mut right, 100.0, 25.0, 25.0, 25.0, 60.0, 0.0, 100.0);

        let step = (100.0 * 25.0 / 100.0 * 0.001 * rate).round() as usize; // 1200
        assert_eq!(step, 1_200);
        let (p1, p2, p3) = (left[step] as f64, left[step * 2] as f64, left[step * 3] as f64);
        assert!(p1 > p2 && p2 > p3 && p3 > 0.0, "回声应逐次变小：{p1} {p2} {p3}");
        let ratio = p2 / p1;
        assert!((ratio - 0.6).abs() < 0.02, "反馈 60% 时相邻回声的比应接近 0.6：{ratio}");
    }
}
