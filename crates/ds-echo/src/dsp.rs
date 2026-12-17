//! DS Echo 的延迟 DSP：左右两条等长的环形缓冲 + 线性插值读 + 反馈低通。
//!
//! 结构：
//!
//! * 左右各一条环形缓冲，按 2 秒最大延迟分配（`2 * rate` 个 f64，加 4 个样点的余量），
//!   换采样率时整条重建；
//! * 每个样点先从缓冲里按（平滑后的）读延迟线性插值读回延迟信号，再把
//!   「干声 + 反馈量 × Damp 低通后的读回值」写进当前写指针。读在写之前，两者不打架；
//! * 右声道的读延迟是 `time * (1 + stereo / 100)`：Stereo 只让右边比左边晚一点，
//!   两条缓冲各写各的干声，反馈不会串声道；
//! * 输出是 `干声 * (1 - mix) + 读回值 * mix`，所以 mix = 0 时原样直通；
//! * Damp 是反馈回路里的一只一阶低通（每个声道一份状态，共用一个系数），系数
//!   `exp(-2 * PI * fc / rate)`，只衰减反复回来的部分，第一次回声仍是全频的。
//!
//! 时间旋钮改的其实是读指针：读延迟一变就是跳变，会发出拉链声。这里把读延迟按
//! 20 ms 的一阶平滑逐样点滑到目标，扫时间时是平滑的变调，而不是一格一格的咔哒。
//!
//! 内部运算全是 f64，进出都是 f32；实时路径不分配内存、不 unwrap / panic，所有参数
//! 进 DSP 后先夹回范围，采样率不是正数时退回 48 kHz。

use std::f64::consts::TAU;

/// 缓冲能存的最大延迟：2 秒。
const MAX_MS: f64 = 2000.0;

/// 采样率不是正数（或不是有限数）时的退路。
const FALLBACK_RATE: f64 = 48_000.0;

/// 采样率上限：再高也不会用到，止住一条离谱的分配。
const MAX_RATE: f64 = 768_000.0;

/// 读延迟（时间旋钮）的一阶平滑时间常数，毫秒。
const SMOOTH_MS: f64 = 20.0;

/// 夹取一个参数：有限数夹到 `lo..=hi`，NaN / inf 用 `fallback`。
fn sane(x: f64, lo: f64, hi: f64, fallback: f64) -> f64 {
    if x.is_finite() { x.clamp(lo, hi) } else { fallback }
}

/// 一阶低通的状态：`z[n] = x[n] + (z[n-1] - x[n]) * a`，`a = exp(-2π fc / sr)`。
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

/// 立体声回声：两条环形缓冲、平滑的读延迟、反馈回路里的一只低通。
#[derive(Clone, Debug)]
pub struct Echo {
    rate: f64,
    /// 左 / 右环形缓冲（各 2 秒最大延迟 + 余量）。
    left: Vec<f64>,
    right: Vec<f64>,
    /// 当前写指针（两条缓冲共用同一个位置）。
    write: usize,
    /// 平滑后的左右读延迟，单位样点。
    delay_l: f64,
    delay_r: f64,
    /// 第一块直接对齐到目标延迟，不从 0 滑过去。
    started: bool,
    /// 反馈回路里的 Damp 低通，每个声道一份状态。
    damp_l: OnePole,
    damp_r: OnePole,
}

impl Echo {
    /// 以 `rate` 建一条 2 秒的延迟线；`rate` 不是正数时用 48 kHz。
    pub fn new(rate: f64) -> Self {
        let mut e = Self {
            rate: FALLBACK_RATE,
            left: Vec::new(),
            right: Vec::new(),
            write: 0,
            delay_l: 1.0,
            delay_r: 1.0,
            started: false,
            damp_l: OnePole::default(),
            damp_r: OnePole::default(),
        };
        e.set_sample_rate(rate);
        e
    }

    /// 换采样率：两条缓冲按新采样率重建（仍是 2 秒容量），并清空状态。
    pub fn set_sample_rate(&mut self, rate: f64) {
        self.rate = if rate.is_finite() && rate > 0.0 { rate.min(MAX_RATE) } else { FALLBACK_RATE };
        let len = (MAX_MS * 0.001 * self.rate).ceil() as usize + 4;
        self.left = vec![0.0; len];
        self.right = vec![0.0; len];
        self.reset();
    }

    /// 清空两条延迟线与滤波器状态：一首歌的开头不该带着上一首的尾巴。
    pub fn reset(&mut self) {
        self.left.fill(0.0);
        self.right.fill(0.0);
        self.write = 0;
        self.delay_l = 1.0;
        self.delay_r = 1.0;
        self.started = false;
        self.damp_l.reset();
        self.damp_r.reset();
    }

    /// 缓冲里能读到的最大延迟（样点）。
    fn max_delay(&self) -> f64 {
        (self.left.len() as f64 - 4.0).max(1.0)
    }

    /// 从 `buf` 里读 `delay` 个样点前的值，线性插值，读在写指针之前。
    ///
    /// `i0` 是整数部分、`i1 = i0 + 1` 那个更老的样点，按小数部分在两者之间插值。
    fn read(buf: &[f64], write: usize, delay: f64) -> f64 {
        let n = buf.len();
        let d = delay.clamp(1.0, (n as f64 - 2.0).max(1.0));
        let i = d.floor() as usize;
        let f = d - i as f64;
        let i0 = (write + n - i) % n;
        let i1 = (write + n - i - 1) % n;
        buf[i0] + (buf[i1] - buf[i0]) * f
    }

    /// 处理一块：`time_ms` 毫秒、`feedback` / `stereo` / `mix` 是百分比、`damp_hz` 是低通截止。
    ///
    /// 参数越界一律夹回：Time 1..2000 ms、Feedback 0..95 %、Damp 500..16000 Hz（并压在奈奎斯特
    /// 以下）、Stereo 0..100 %、Mix 0..100 %。实时路径里没有分配，也没有会 panic 的地方。
    pub fn process(
        &mut self,
        left: &mut [f32],
        right: &mut [f32],
        time_ms: f64,
        feedback: f64,
        damp_hz: f64,
        stereo: f64,
        mix: f64,
    ) {
        let n = left.len().min(right.len());
        if n == 0 || self.left.len() < 4 || self.right.len() < 4 {
            return;
        }

        // 参数先夹回范围，再换算成样点 / 增益。
        let time = sane(time_ms, 1.0, MAX_MS, 350.0);
        let feedback = sane(feedback, 0.0, 95.0, 40.0) / 100.0;
        let stereo = sane(stereo, 0.0, 100.0, 60.0);
        let mix = sane(mix, 0.0, 100.0, 35.0) / 100.0;
        let fc = sane(damp_hz, 500.0, 16_000.0, 8000.0).min(self.rate * 0.45);

        let max_d = self.max_delay();
        let target_l = (time * 0.001 * self.rate).clamp(1.0, max_d);
        // 右声道多等一点：Stereo 是相对 Time 的百分比。
        let target_r = (time * (1.0 + stereo / 100.0) * 0.001 * self.rate).clamp(1.0, max_d);
        // 读指针的一阶平滑系数；第一个样点会 snap 到目标。
        let smooth = 1.0 - (-1.0 / (SMOOTH_MS * 0.001 * self.rate).max(1.0)).exp();
        // Damp：反馈回路的一阶低通。
        let a = (-TAU * fc / self.rate).exp();
        let dry = 1.0 - mix;

        if !self.started {
            self.delay_l = target_l;
            self.delay_r = target_r;
            self.started = true;
        }

        let len = self.left.len().min(self.right.len());
        for i in 0..n {
            let dry_l = left[i] as f64;
            let dry_r = right[i] as f64;

            // 时间旋钮动了：读延迟滑过去，不跳。
            self.delay_l += (target_l - self.delay_l) * smooth;
            self.delay_r += (target_r - self.delay_r) * smooth;

            let w = self.write;
            // 先读（写之前），读回的是上一圈写进去的干声 + 反馈。
            let wet_l = Self::read(&self.left, w, self.delay_l);
            let wet_r = Self::read(&self.right, w, self.delay_r);

            // 反馈回路串一只低通：反复回来的部分一次比一次暗。
            let fb_l = self.damp_l.process(wet_l, a);
            let fb_r = self.damp_r.process(wet_r, a);

            // 写进缓冲：这一声的干声 + 上一圈回来的反馈。
            self.left[w] = dry_l + fb_l * feedback;
            self.right[w] = dry_r + fb_r * feedback;
            self.write = if w + 1 >= len { 0 } else { w + 1 };

            // 干湿混合：mix = 0 时完全是干声。
            left[i] = (dry_l * dry + wet_l * mix) as f32;
            right[i] = (dry_r * dry + wet_r * mix) as f32;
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

    /// 绝对值最大的样点下标（测试里用，实时路径不碰）。
    fn peak_index(x: &[f32]) -> usize {
        let mut best = 0;
        let mut peak = 0.0f32;
        for (i, &v) in x.iter().enumerate() {
            if v.abs() > peak {
                peak = v.abs();
                best = i;
            }
        }
        best
    }

    #[test]
    fn mix_at_zero_passes_the_dry_signal() {
        let mut e = Echo::new(RATE);
        let n = 4_800;
        let (mut l, mut r) = impulse(n);
        let (dry_l, dry_r) = (l.clone(), r.clone());
        // 时间 / 反馈都不重要：mix = 0 时输出必须逐样点等于输入。
        e.process(&mut l, &mut r, 350.0, 40.0, 8000.0, 60.0, 0.0);
        assert_eq!(l, dry_l);
        assert_eq!(r, dry_r);
    }

    #[test]
    fn an_impulse_comes_back_after_the_set_time() {
        let mut e = Echo::new(RATE);
        let n = 12_000;
        let (mut l, mut r) = impulse(n);
        // 100 ms = 4800 个样点；Stereo 100 % 让右声道等 200 ms；反馈 0，只回一声。
        e.process(&mut l, &mut r, 100.0, 0.0, 16_000.0, 100.0, 100.0);
        assert_eq!(peak_index(&l), 4_800, "左声道应在 100 ms 处回来");
        assert_eq!(peak_index(&r), 9_600, "右声道应在 200 ms 处回来");
        assert!((l[4_800] - 1.0).abs() < 1e-6, "左声道第一次回声应等于原样");
        assert!((r[9_600] - 1.0).abs() < 1e-6, "右声道第一次回声应等于原样");
        // 全湿时干声不该留在原处。
        assert!(l[0].abs() < 1e-6 && r[0].abs() < 1e-6);
    }

    #[test]
    fn feedback_makes_each_repeat_quieter() {
        let mut e = Echo::new(RATE);
        let n = 2_000;
        let (mut l, mut r) = impulse(n);
        // 5 ms = 240 个样点；反馈 50 %：每次回来的峰都应比上一次小，但不会消失。
        e.process(&mut l, &mut r, 5.0, 50.0, 16_000.0, 0.0, 100.0);
        let (a, b, c) = (l[240].abs(), l[480].abs(), l[720].abs());
        assert!(a > 0.1, "第一次回声 {a} 太弱");
        assert!(b > 0.0 && b < a, "第二次回声 {b} 应比第一次 {a} 小");
        assert!(c > 0.0 && c < b, "第三次回声 {c} 应比第二次 {b} 小");
    }
}
