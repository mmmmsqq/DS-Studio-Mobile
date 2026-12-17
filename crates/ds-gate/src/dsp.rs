//! 噪声门的 DSP：峰值包络跟随 + 指数增益平滑。
//!
//! 信号流：输入 → 峰值检测（左右取大）→ 包络跟随（峰来了立刻跟上，峰走了按 Release
//! 指数回落）→ 和 Threshold 比一下，得出"开 / 关"的目标 → 当前增益向目标指数滑过去
//! （打开用 Attack，关上用 Release）→ 乘回干声，再和干声做 Mix。
//!
//! 关键在于增益永远是一阶指数滑过去的，不存在单样点跳变，所以开关门都不会有咔哒声。
//!
//! 内部状态用 f64，进出都是 f32；没有 unsafe，也不依赖 `ds-dsp`。

/// dB 转线性增益。
fn db_to_gain(db: f64) -> f64 {
    10f64.powf(db / 20.0)
}

/// 一阶指数平滑的系数：时间常数 `ms` 毫秒、采样率 `rate` 时，每个样点把差值吃掉
/// `1 - exp(-1 / (ms * 0.001 * rate))` 这么多。
fn one_pole(ms: f64, rate: f64) -> f64 {
    let tau = (ms * 0.001 * rate).max(1.0);
    1.0 - (-1.0 / tau).exp()
}

/// 立体声联动的噪声门：左右一起检测、一起开关，声像不会被门拧歪。
#[derive(Clone, Debug)]
pub struct Gate {
    rate: f64,
    /// 峰值包络（线性，左右两个声道里较大的那个）。
    env: f64,
    /// 当前增益：0 = 完全关上，1 = 完全打开。
    gain: f64,
}

impl Default for Gate {
    fn default() -> Self {
        let mut s = Self { rate: 48_000.0, env: 0.0, gain: 1.0 };
        s.set_sample_rate(48_000.0);
        s
    }
}

impl Gate {
    pub fn set_sample_rate(&mut self, rate: f64) {
        self.rate = rate.max(1.0);
        self.reset();
    }

    /// 回到"门开着"的初始状态：一首歌的开头不该被门切掉第一个音。
    pub fn reset(&mut self) {
        self.env = 0.0;
        self.gain = 1.0;
    }

    /// `threshold_db` 阈值（-60..0 dB），`attack_ms` 打开时间，`release_ms` 关上时间，
    /// `mix` 0..1 干湿比。
    pub fn process(
        &mut self,
        l: &mut [f32],
        r: &mut [f32],
        threshold_db: f64,
        attack_ms: f64,
        release_ms: f64,
        mix: f64,
    ) {
        let n = l.len().min(r.len());
        let threshold = db_to_gain(threshold_db.clamp(-60.0, 0.0));
        // 打开 / 关上各自的平滑系数；关上时包络也按 Release 回落，等于自带一点保持
        let atk = one_pole(attack_ms.clamp(1.0, 200.0), self.rate);
        let rel = one_pole(release_ms.clamp(10.0, 2000.0), self.rate);
        let decay = 1.0 - rel;
        let mix = mix.clamp(0.0, 1.0);
        let dry = 1.0 - mix;

        for i in 0..n {
            let peak = (l[i].abs() as f64).max(r[i].abs() as f64);
            // 峰值包络跟随：新的峰一到就立刻顶上去，没有峰时按 Release 指数回落
            if peak > self.env {
                self.env = peak;
            } else {
                self.env = peak + (self.env - peak) * decay;
            }
            // 目标增益只有 0 和 1：包络高过阈值就开门，低过阈值就关门
            let target = if self.env > threshold { 1.0 } else { 0.0 };
            // 指数滑向目标（打开用 Attack，关上用 Release），增益连续变化所以不会咔哒
            let coef = if target > self.gain { atk } else { rel };
            self.gain += (target - self.gain) * coef;
            // 干湿混合：mix = 0 时原样放行，mix = 1 时全走门
            let g = (dry + mix * self.gain) as f32;
            l[i] *= g;
            r[i] *= g;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f64 = 48_000.0;

    /// 一段正弦，左右相同，从峰值开始（第一个样点就是 `amp`），省得开头几个样点还在阈值下。
    fn sine(hz: f64, amp: f64, n: usize) -> (Vec<f32>, Vec<f32>) {
        let phase = std::f64::consts::TAU * hz / RATE;
        let x: Vec<f32> = (0..n)
            .map(|i| (amp * (phase * i as f64 + std::f64::consts::FRAC_PI_2).cos()) as f32)
            .collect();
        (x.clone(), x)
    }

    /// 按 480 样点一块处理，模拟宿主的分块调用。
    fn run(g: &mut Gate, l: &mut [f32], r: &mut [f32], threshold_db: f64, attack_ms: f64, release_ms: f64) {
        for (bl, br) in l.chunks_mut(480).zip(r.chunks_mut(480)) {
            g.process(bl, br, threshold_db, attack_ms, release_ms, 1.0);
        }
    }

    /// 峰值。
    fn peak(x: &[f32]) -> f32 {
        x.iter().fold(0.0f32, |m, &v| m.max(v.abs()))
    }

    #[test]
    fn a_signal_over_the_threshold_passes_unchanged() {
        // 0.5 幅度约 -6 dBFS，阈值 -20 dB：门一直开着，输出就是原信号
        let n = 48_000;
        let (mut l, mut r) = sine(1_000.0, 0.5, n);
        let (dry_l, dry_r) = (l.clone(), r.clone());
        let mut g = Gate::default();
        g.set_sample_rate(RATE);
        run(&mut g, &mut l, &mut r, -20.0, 1.0, 10.0);

        // 门打开有 1 ms 的 attack 过渡，跳过前 20 ms，检查稳态时原样通过。
        for i in 1_000..n {
            assert!((l[i] - dry_l[i]).abs() < 1e-6, "样点 {i}：{} 应等于 {}", l[i], dry_l[i]);
            assert!((r[i] - dry_r[i]).abs() < 1e-6, "样点 {i}：{} 应等于 {}", r[i], dry_r[i]);
        }
    }

    #[test]
    fn a_signal_under_the_threshold_falls_to_silence() {
        // 0.001 幅度约 -60 dBFS，阈值 -20 dB：门关上，输出衰减到接近 0
        let n = 48_000;
        let (mut l, mut r) = sine(1_000.0, 0.001, n);
        let mut g = Gate::default();
        g.set_sample_rate(RATE);
        run(&mut g, &mut l, &mut r, -20.0, 1.0, 10.0);

        let tail = peak(&l[n - 1_000..]);
        assert!(tail < 1e-6, "末尾峰值 {tail}，应当接近 0");
        // 右边一样
        assert!(peak(&r[n - 1_000..]) < 1e-6);
    }

    #[test]
    fn the_gate_opens_with_attack_and_closes_with_release() {
        let mut g = Gate::default();
        g.set_sample_rate(RATE);

        // 前半段：轻信号，门按 Release 关上
        let half = 24_000;
        let (mut l, mut r) = sine(1_000.0, 0.001, half);
        run(&mut g, &mut l, &mut r, -20.0, 10.0, 10.0);
        assert!(peak(&l[half - 1_000..]) < 1e-6, "门没有关上");

        // 后半段：正常电平进来。只跑开头 1 ms，门刚开始打开，输出还远小于干声
        let (mut l, mut r) = sine(1_000.0, 0.5, half);
        let dry = l.clone();
        let (mut head_l, mut head_r) = (l[..48].to_vec(), r[..48].to_vec());
        g.process(&mut head_l, &mut head_r, -20.0, 10.0, 10.0, 1.0);
        let (out_head, in_head) = (peak(&head_l), peak(&dry[..48]));
        assert!(out_head < in_head * 0.2, "开头峰值 {out_head} 应远小于干声 {in_head}");

        // 跑完剩下的：Attack 之后门全开，又和干声一样了
        run(&mut g, &mut l[48..], &mut r[48..], -20.0, 10.0, 10.0);
        for i in (half - 1_000)..half {
            assert!((l[i] - dry[i]).abs() < 1e-4, "样点 {i}：门没有按时打开");
        }
    }

    #[test]
    fn mix_at_zero_is_a_bypass() {
        let n = 4_800;
        let (mut l, mut r) = sine(1_000.0, 0.001, n);
        let (dry_l, dry_r) = (l.clone(), r.clone());
        let mut g = Gate::default();
        g.set_sample_rate(RATE);
        g.process(&mut l, &mut r, -20.0, 1.0, 10.0, 0.0);
        assert_eq!(l, dry_l);
        assert_eq!(r, dry_r);
    }
}
