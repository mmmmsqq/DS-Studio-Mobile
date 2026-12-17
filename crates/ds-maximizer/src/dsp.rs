//! DS Maximizer 的 DSP：单段母带最大化器。
//!
//! 信号链：5 ms 前瞻 → 软拐点压缩（knee 固定 6 dB，attack 固定 1 ms）→ 硬限幅到 Ceiling。
//! 检测器为立体声联动（取左右声道的较大峰值），避免单侧瞬态漏过。

use std::collections::VecDeque;

/// 软拐点宽度，固定 6 dB。
const KNEE_DB: f64 = 6.0;
/// Attack 时间，固定 1 ms。
const ATTACK_MS: f64 = 1.0;
/// 前瞻时间，固定 5 ms。
const LOOKAHEAD_MS: f64 = 5.0;
/// 低于此电平时按静音处理，避免 log(0)。
const SILENCE_DB: f64 = -120.0;

/// 线性幅度转 dB。
fn lin_to_db(x: f64) -> f64 {
    if x <= 1.0e-6 {
        SILENCE_DB
    } else {
        20.0 * x.log10()
    }
}

/// dB 转线性幅度。
fn db_to_lin(db: f64) -> f64 {
    10.0f64.powf(db / 20.0)
}

/// 一阶平滑系数：`ms` 毫秒时间常数，返回 `0..1`（越接近 1 越慢）。
fn smooth_coef(ms: f64, sample_rate: f64) -> f64 {
    let samples = (ms.max(0.01) * 0.001 * sample_rate).max(1.0);
    (-1.0 / samples).exp()
}

/// 软拐点静态曲线：返回应施加的增益（dB，`<= 0`）。
///
/// `level_db` 是检测到的输入电平，`ratio` 是压缩比（`>= 1`）。
/// 拐点下沿以下不压缩，上沿以上按 1:ratio 压缩，中间用二次曲线平滑过渡。
fn soft_knee_gain(level_db: f64, threshold_db: f64, ratio: f64) -> f64 {
    let ratio = ratio.max(1.0);
    let half_knee = KNEE_DB * 0.5;
    let over = level_db - threshold_db;
    let slope = 1.0 - 1.0 / ratio;

    let reduction = if over <= -half_knee {
        0.0
    } else if over >= half_knee {
        over * slope
    } else {
        // 拐点区间的二次插值：(over + knee/2)^2 / (2 * knee)。
        slope * (over + half_knee).powi(2) / (2.0 * KNEE_DB)
    };

    -reduction
}

/// 单段母带最大化器。
pub struct Maximizer {
    sample_rate: f64,
    /// 前瞻延迟的样本数，同时也是检测窗口覆盖的“未来”长度。
    look: usize,
    /// 环形延迟线的写入位置。
    pos: usize,
    delay_l: Vec<f32>,
    delay_r: Vec<f32>,
    /// 单调队列，保存检测窗口内的峰值（样本序号, 线性峰值），队首是最大值。
    window: VecDeque<(u64, f32)>,
    /// 当前的样本序号（从 1 开始计数）。
    index: u64,
    /// 平滑后的增益（dB，`<= 0`）。
    gain_db: f64,
}

impl Default for Maximizer {
    fn default() -> Self {
        let sample_rate = 48_000.0;
        let look = ((sample_rate * LOOKAHEAD_MS * 0.001).round() as usize).max(1);
        Self {
            sample_rate,
            look,
            pos: 0,
            delay_l: vec![0.0; look],
            delay_r: vec![0.0; look],
            window: VecDeque::with_capacity(look + 1),
            index: 0,
            gain_db: 0.0,
        }
    }
}

impl Maximizer {
    /// 设置采样率并重新分配前瞻延迟线，同时清空内部状态。
    pub fn set_sample_rate(&mut self, rate: f64) {
        self.sample_rate = if rate.is_finite() && rate > 0.0 { rate } else { 48_000.0 };
        self.look = ((self.sample_rate * LOOKAHEAD_MS * 0.001).round() as usize).max(1);
        self.delay_l = vec![0.0; self.look];
        self.delay_r = vec![0.0; self.look];
        self.window = VecDeque::with_capacity(self.look + 1);
        self.pos = 0;
        self.index = 0;
        self.gain_db = 0.0;
    }

    /// 清空延迟线和检测状态（不重新分配内存）。
    pub fn reset(&mut self) {
        self.delay_l.fill(0.0);
        self.delay_r.fill(0.0);
        self.window.clear();
        self.pos = 0;
        self.index = 0;
        self.gain_db = 0.0;
    }

    /// 处理一个立体声块。
    ///
    /// 参数与界面存储值解耦：`threshold_db`、`ceiling_db` 已换算成 dB，
    /// `ratio` 是实际压缩比（1..20），`release_ms` 是毫秒，`mix` 是 0..1 的干湿比。
    #[allow(clippy::too_many_arguments)]
    pub fn process(
        &mut self,
        left: &mut [f32],
        right: &mut [f32],
        threshold_db: f64,
        ratio: f64,
        release_ms: f64,
        ceiling_db: f64,
        mix: f64,
    ) {
        let frames = left.len().min(right.len());
        if frames == 0 || self.look == 0 {
            return;
        }

        let ceiling_db = ceiling_db.min(0.0);
        let ceiling = db_to_lin(ceiling_db) as f32;
        let mix = mix.clamp(0.0, 1.0) as f32;
        let attack = smooth_coef(ATTACK_MS, self.sample_rate);
        let release = smooth_coef(release_ms.clamp(1.0, 10_000.0), self.sample_rate);
        let look = self.look as u64;

        for i in 0..frames {
            let in_l = left[i];
            let in_r = right[i];

            // 先取出 look 个样本之前的旧样本，再把当前样本写进环形延迟线。
            let dry_l = self.delay_l[self.pos];
            let dry_r = self.delay_r[self.pos];
            self.delay_l[self.pos] = in_l;
            self.delay_r[self.pos] = in_r;
            self.pos += 1;
            if self.pos >= self.look {
                self.pos = 0;
            }

            // 立体声联动检测：取左右声道的较大峰值。
            self.index += 1;
            let peak = in_l.abs().max(in_r.abs());

            // 单调队列维护最近 look+1 个样本的滑动最大值：
            // 队尾弹出不大于当前峰值的元素，队首弹出已经滑出窗口的元素。
            while let Some(&(_, back_peak)) = self.window.back() {
                if back_peak <= peak {
                    self.window.pop_back();
                } else {
                    break;
                }
            }
            self.window.push_back((self.index, peak));

            while let Some(&(front_index, _)) = self.window.front() {
                if front_index + look < self.index {
                    self.window.pop_front();
                } else {
                    break;
                }
            }

            // 检测窗口覆盖当前输入到 look 个样本之后，因此输出端（延迟 look 个样本）
            // 的每个样本都在窗口内，释放阶段不会让延迟线里的瞬态重新冒头。
            let held_peak = self.window.front().map_or(0.0, |&(_, p)| p as f64);
            let target_db = soft_knee_gain(lin_to_db(held_peak), threshold_db, ratio);

            // 增益下降（压缩变深）走 attack，增益回升走 release。
            if target_db < self.gain_db {
                self.gain_db = target_db + (self.gain_db - target_db) * attack;
            } else {
                self.gain_db = target_db + (self.gain_db - target_db) * release;
            }

            let gain = db_to_lin(self.gain_db) as f32;
            let wet_l = dry_l * gain;
            let wet_r = dry_r * gain;
            let out_l = dry_l * (1.0 - mix) + wet_l * mix;
            let out_r = dry_r * (1.0 - mix) + wet_r * mix;

            // 输出前硬限幅，保证任何 mix 下都不超过 Ceiling。
            left[i] = out_l.clamp(-ceiling, ceiling);
            right[i] = out_r.clamp(-ceiling, ceiling);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: f64 = 48_000.0;

    /// 生成 0 dBFS 方波（左右声道相同）。
    fn square(frames: usize) -> (Vec<f32>, Vec<f32>) {
        let mut l = Vec::with_capacity(frames);
        let mut r = Vec::with_capacity(frames);
        for i in 0..frames {
            // 1 kHz：每 24 个样本翻转一次。
            let v = if (i / 24) % 2 == 0 { 1.0 } else { -1.0 };
            l.push(v);
            r.push(v);
        }
        (l, r)
    }

    /// 生成小幅正弦波（左右声道相同）。
    fn sine(frames: usize, amp: f32, freq: f64) -> (Vec<f32>, Vec<f32>) {
        let mut l = Vec::with_capacity(frames);
        let mut r = Vec::with_capacity(frames);
        for i in 0..frames {
            let v = amp * (2.0 * std::f64::consts::PI * freq * i as f64 / SR).sin() as f32;
            l.push(v);
            r.push(v);
        }
        (l, r)
    }

    fn peak(x: &[f32]) -> f32 {
        x.iter().fold(0.0f32, |m, &v| m.max(v.abs()))
    }

    #[test]
    fn square_peak_stays_under_ceiling() {
        // 方波共 1 s，再补 0.1 s 静音把前瞻延迟线里的尾巴放出来。
        let frames = SR as usize + (SR * 0.1) as usize;
        let ceiling_db = -6.0;
        let ceiling = 10.0f64.powf(ceiling_db / 20.0) as f32;

        // 情况一：正常压缩（threshold -12 dB，ratio 4:1），输出应被压到 Ceiling 以下。
        let (mut l, mut r) = square(frames);
        let mut dsp = Maximizer::default();
        dsp.set_sample_rate(SR);
        dsp.process(&mut l, &mut r, -12.0, 4.0, 100.0, ceiling_db, 1.0);
        let compressed_peak = peak(&l).max(peak(&r));
        assert!(
            compressed_peak <= ceiling + 1.0e-6,
            "压缩后方波峰值 {compressed_peak} 超过 Ceiling {ceiling}"
        );
        assert!(
            compressed_peak < 0.45,
            "压缩比对 0 dBFS 方波几乎没有作用：{compressed_peak}"
        );

        // 情况二：ratio 1:1 让压缩器不动作，硬限幅必须独自把峰值压到 Ceiling。
        let (mut l, mut r) = square(frames);
        let mut dsp = Maximizer::default();
        dsp.set_sample_rate(SR);
        dsp.process(&mut l, &mut r, -12.0, 1.0, 100.0, ceiling_db, 1.0);
        let clipped_peak = peak(&l).max(peak(&r));
        assert!(
            clipped_peak <= ceiling + 1.0e-6,
            "硬限幅后方波峰值 {clipped_peak} 超过 Ceiling {ceiling}"
        );
        assert!(
            clipped_peak >= ceiling - 1.0e-6,
            "硬限幅没有真正压到 Ceiling：{clipped_peak} < {ceiling}"
        );
    }

    #[test]
    fn small_signal_passes_through_unchanged() {
        // -60 dBFS 的小信号远低于 -40 dB 阈值，不应触发任何压缩。
        let frames = SR as usize;
        let amp = 0.001f32;
        let (mut l, mut r) = sine(frames, amp, 440.0);
        let input_peak = peak(&l);

        let mut dsp = Maximizer::default();
        dsp.set_sample_rate(SR);
        dsp.process(&mut l, &mut r, -40.0, 20.0, 100.0, 0.0, 1.0);

        let output_peak = peak(&l).max(peak(&r));
        assert!(
            (output_peak - input_peak).abs() < 1.0e-5,
            "小信号被改变了：输入峰值 {input_peak}，输出峰值 {output_peak}"
        );
    }
}
