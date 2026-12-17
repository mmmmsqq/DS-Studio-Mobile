//! DS Rewind 的磁带变速 DSP：1.5 秒环形缓冲 + 可正可负的插值读指针 + Tone 一阶低通。
//!
//! 结构：
//!
//! * 左右各一条 1.5 秒的环形缓冲（`1.5 * rate` 个 f64，再加几个样点的余量），换采样率时两条一起重建；
//! * 每个样点先把干声写进写指针，再在「写指针往回 delay 个样点」处线性插值读出湿声；
//! * delay 每样点按 `1 - speed` 变化，`speed` 是平滑后的播放速率（`speed / 100`，反向时取负）：正向
//!   时读指针慢慢追上写指针（放慢），反向时越落越远（往回走）。delay 夹在 `1..=(缓冲长度 - 3)` 里，
//!   走到缓冲最老的一端就绕回最新的一端——1.5 秒的磁带就这样循环；
//! * Speed / 反向的改变过一只一阶平滑：Brake 越大时间常数越长（2 ms..2 s），扫速度时是磁带变调，
//!   而不是一格一格的跳变；
//! * 读出的湿声过一只一阶低通（Tone 500..12000 Hz），再和干声按 Mix 混合，所以 mix = 0 时逐样点直通。
//!
//! 内部运算全是 f64，进出都是 f32；实时路径不分配内存、不 unwrap / panic，参数进 DSP 后先夹回范围，
//! 采样率不是正数时退回 48 kHz。

use std::f64::consts::TAU;

/// 环形缓冲能存多长的磁带：1.5 秒。
const MAX_SECONDS: f64 = 1.5;

/// 采样率不是正数（或不是有限数）时的退路。
const FALLBACK_RATE: f64 = 48_000.0;

/// 采样率上限：再高也不会用到，止住一条离谱的分配。
const MAX_RATE: f64 = 768_000.0;

/// Brake 0 / 100 时速度平滑的一阶时间常数（毫秒）：0 几乎立刻跟上，100 慢慢滑过去。
const BRAKE_MIN_MS: f64 = 2.0;
const BRAKE_MAX_MS: f64 = 2_000.0;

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

/// 磁带式变速播放：一条 1.5 秒的环形缓冲、可正可负的插值读指针、湿声路径上的一只低通。
#[derive(Clone, Debug)]
pub struct Rewind {
    rate: f64,
    /// 左 / 右环形缓冲（1.5 秒 + 余量）。
    left: Vec<f64>,
    right: Vec<f64>,
    /// 下一个写的位置（两条缓冲共用同一个位置）。
    write: usize,
    /// 读指针在写指针后面多少样点，夹在 `1..=(缓冲长度 - 3)`。
    delay: f64,
    /// 平滑后的播放速率：正向 `0..=1`、反向 `-1..=0`。
    speed: f64,
    /// 第一块直接对齐到目标速率，不从 0 滑过去。
    started: bool,
    /// Tone 低通，每个声道一份状态。
    tone_l: OnePole,
    tone_r: OnePole,
}

impl Rewind {
    /// 以 `rate` 建一条 1.5 秒的磁带；`rate` 不是正数时用 48 kHz。
    pub fn new(rate: f64) -> Self {
        let mut r = Self {
            rate: FALLBACK_RATE,
            left: Vec::new(),
            right: Vec::new(),
            write: 0,
            delay: 1.0,
            speed: 0.0,
            started: false,
            tone_l: OnePole::default(),
            tone_r: OnePole::default(),
        };
        r.set_sample_rate(rate);
        r
    }

    /// 换采样率：两条缓冲按新采样率重建（仍是 1.5 秒容量），并清空状态。
    pub fn set_sample_rate(&mut self, rate: f64) {
        self.rate = if rate.is_finite() && rate > 0.0 { rate.min(MAX_RATE) } else { FALLBACK_RATE };
        let len = ((MAX_SECONDS * self.rate).ceil() as usize).max(8) + 4;
        self.left = vec![0.0; len];
        self.right = vec![0.0; len];
        self.reset();
    }

    /// 清空磁带走带状态与低通：一首歌的开头不该带着上一首的尾巴。
    pub fn reset(&mut self) {
        self.left.fill(0.0);
        self.right.fill(0.0);
        self.write = 0;
        self.delay = 1.0;
        self.speed = 0.0;
        self.started = false;
        self.tone_l.reset();
        self.tone_r.reset();
    }

    /// 处理一块：`speed` 是播放速率百分比（5..100）、`reverse` 非 0 时倒放、`brake` 是变速平滑百分比
    /// （0..100，越大越慢）、`tone_hz` 是低通截止（500..12000 Hz）、`mix` 是干湿比百分比（0..100）。
    ///
    /// 参数越界一律夹回范围；实时路径里没有分配，也没有会 panic 的地方。
    pub fn process(
        &mut self,
        left: &mut [f32],
        right: &mut [f32],
        speed: f64,
        reverse: i32,
        brake: f64,
        tone_hz: f64,
        mix: f64,
    ) {
        let n = left.len().min(right.len());
        let len = self.left.len().min(self.right.len());
        if n == 0 || len < 8 {
            return;
        }

        // 参数先夹回范围：速率 5..100 %、Brake 0..100 %、Tone 500..12000 Hz（并压在奈奎斯特以下）、Mix 0..100 %。
        let speed = sane(speed, 5.0, 100.0, 100.0) * 0.01;
        let target = if reverse != 0 { -speed } else { speed };
        let brake = sane(brake, 0.0, 100.0, 40.0) * 0.01;
        let tone = sane(tone_hz, 500.0, 12_000.0, 8_000.0).min(self.rate * 0.45);
        let mix = sane(mix, 0.0, 100.0, 60.0) * 0.01;

        // Brake 越大，速度的一阶平滑越慢：2 ms .. 2 s。
        let tau = BRAKE_MIN_MS * (BRAKE_MAX_MS / BRAKE_MIN_MS).powf(brake) * 0.001;
        let smooth = 1.0 - (-1.0 / (tau * self.rate).max(1.0)).exp();
        // Tone：湿声路径上的一阶低通。
        let tone_a = (-TAU * tone / self.rate).exp();
        let dry = 1.0 - mix;

        let max_delay = (len as f64 - 3.0).max(1.0);
        if !self.started {
            self.speed = target;
            self.started = true;
        }
        let mut eff = self.speed;
        let mut delay = self.delay.clamp(1.0, max_delay);

        for i in 0..n {
            let dry_l = left[i] as f64;
            let dry_r = right[i] as f64;

            // 写进磁带。
            let w = self.write;
            self.left[w] = dry_l;
            self.right[w] = dry_r;

            // 从写指针往回 delay 个样点线性插值读出：i0 是较新的那格、i1 比它更老一格。
            let d = delay.clamp(1.0, max_delay);
            let i0 = d.floor() as usize;
            let frac = d - i0 as f64;
            let idx0 = (w + len - i0) % len;
            let idx1 = (idx0 + len - 1) % len;
            let wet_l = self.left[idx0] + (self.left[idx1] - self.left[idx0]) * frac;
            let wet_r = self.right[idx0] + (self.right[idx1] - self.right[idx0]) * frac;

            // 湿声过 Tone 低通，再和干声按 Mix 混合。
            let wet_l = self.tone_l.process(wet_l, tone_a);
            let wet_r = self.tone_r.process(wet_r, tone_a);
            left[i] = (dry_l * dry + wet_l * mix) as f32;
            right[i] = (dry_r * dry + wet_r * mix) as f32;

            // 写指针前进一格；读指针按平滑后的速率前进（反向时后退），delay 随之变化。
            self.write = if w + 1 == len { 0 } else { w + 1 };
            eff += (target - eff) * smooth;
            delay += 1.0 - eff;
            // 读指针走到磁带的任何一端就绕回另一端（1.5 秒的循环）。
            if delay > max_delay {
                delay -= max_delay - 1.0;
            } else if delay < 1.0 {
                delay += max_delay - 1.0;
            }
        }

        self.delay = delay;
        self.speed = eff;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f64 = 48_000.0;

    /// 一段左右相同的 0.5 幅度正弦。
    fn sine(n: usize, hz: f64) -> (Vec<f32>, Vec<f32>) {
        let mut l = vec![0.0f32; n];
        let mut r = vec![0.0f32; n];
        for (i, (a, b)) in l.iter_mut().zip(r.iter_mut()).enumerate() {
            let v = (0.5 * (TAU * hz * i as f64 / RATE).sin()) as f32;
            *a = v;
            *b = v;
        }
        (l, r)
    }

    /// 输出里向上过零的次数（估频率用）。
    fn crossings(x: &[f32]) -> usize {
        x.windows(2).filter(|w| w[0] <= 0.0 && w[1] > 0.0).count()
    }

    /// mix = 0 时不管方向、速率、Tone 都要逐样点直通。
    #[test]
    fn mix_at_zero_passes_the_dry_signal() {
        let mut rw = Rewind::new(RATE);
        let n = 4_800;
        let (mut l, mut r) = sine(n, 220.0);
        let (dry_l, dry_r) = (l.clone(), r.clone());
        rw.process(&mut l, &mut r, 50.0, 1, 100.0, 500.0, 0.0);
        assert_eq!(l, dry_l);
        assert_eq!(r, dry_r);
    }

    /// 全速正向时读指针只落后一个样点，Tone 开满，输出就是干声晚几个样点。
    #[test]
    fn full_speed_forward_is_the_dry_signal_a_couple_of_samples_late() {
        let mut rw = Rewind::new(RATE);
        let n = 4_800;
        let (mut l, mut r) = sine(n, 100.0);
        let (dry_l, dry_r) = (l.clone(), r.clone());
        rw.process(&mut l, &mut r, 100.0, 0, 40.0, 12_000.0, 100.0);
        // 读指针晚 1 个样点，12 kHz 低通在 100 Hz 处再带来不到一个样点的群延迟：错开两个样点就已经很接近。
        for i in 100..n {
            assert!((l[i] - dry_l[i - 2]).abs() < 0.01, "左声道第 {i} 个样点差得太多：{} vs {}", l[i], dry_l[i - 2]);
            assert!((r[i] - dry_r[i - 2]).abs() < 0.01, "右声道第 {i} 个样点差得太多：{} vs {}", r[i], dry_r[i - 2]);
        }
    }

    /// 半速播放把同样的正弦拉长一倍，过零次数应当正好减半。
    #[test]
    fn half_speed_plays_the_tape_back_slower() {
        let n = 24_000;
        let (mut fast_l, mut fast_r) = sine(n, 1_000.0);
        let mut fast = Rewind::new(RATE);
        fast.process(&mut fast_l, &mut fast_r, 100.0, 0, 40.0, 12_000.0, 100.0);

        let (mut slow_l, mut slow_r) = sine(n, 1_000.0);
        let mut slow = Rewind::new(RATE);
        slow.process(&mut slow_l, &mut slow_r, 50.0, 0, 40.0, 12_000.0, 100.0);

        let (a, b) = (crossings(&fast_l[2_000..]), crossings(&slow_l[2_000..]));
        assert!(b > 0, "半速输出不该是静音");
        let ratio = a as f64 / b as f64;
        assert!((ratio - 2.0).abs() < 0.05, "半速应把频率减半：全速 {a} 次过零、半速 {b} 次（比 {ratio:.3}）");
    }
}
