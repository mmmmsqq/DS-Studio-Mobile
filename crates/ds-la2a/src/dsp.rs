//! 光电管压缩器（Teletronix OPTO COMP 风格）的 DSP：固定阈值、程序相关的双时间常数释放、高频侧链加重。
//!
//! 信号流：左右取和 → 一阶高通把高频拎出来，按 Emphasis 抬回侧链 → 整流 → 峰值包络跟随 →
//! 换算成 dB，过固定阈值（-10 dB）的部分按约 3:1 压掉 → 乘上 Peak Reduction 得到目标衰减量 →
//! 衰减量按"前 60% 快、后 40% 慢"两段释放滑过去 → 干声乘上衰减增益 → 输出补偿 Gain → 和干声 Mix。
//!
//! OPTO COMP 的脾气全在那条释放曲线上：T4 光电池亮起来慢、暗下去分两段——信号一停，它先飞快地
//! 把大部分压缩量放掉（前 60%），剩下的尾巴慢慢拖（后 40%）。所以同一段素材，压缩的"呼吸感"
//! 取决于它刚才压得有多深、压了多久，这就是所谓的 program dependent。
//!
//! 阈值和比率是固定的（OPTO COMP 只有 Peak Reduction 一个压缩量旋钮），Peak Reduction 只缩放
//! 压下去的量：0% 时一点不压，100% 时压满。
//!
//! 内部状态用 f64，进出都是 f32；没有 unsafe，不在音频线程里分配内存，也不依赖 `ds-dsp`。

/// 固定阈值（dBFS）：OPTO COMP 的压缩拐点大致落在这里。
const THRESHOLD_DB: f64 = -10.0;

/// 压缩比约 3:1：超过阈值 3 dB，输出只多 1 dB。
const RATIO: f64 = 3.0;

/// 侧链高频加重的转折频率（Hz）。
const EMPHASIS_HZ: f64 = 1_500.0;

/// Emphasis 到 100% 时侧链高频最多抬这么多 dB，让高频更容易顶过阈值。
const EMPHASIS_DB: f64 = 12.0;

/// 起音时间常数（毫秒）：光电池亮起来没那么快，但也不慢。
const ATTACK_MS: f64 = 10.0;

/// 检测包络的释放（毫秒）：只用来把波形抹平，比增益的释放快。
const DETECT_RELEASE_MS: f64 = 50.0;

/// 释放的两段：前 60% 的压缩量用 [`RELEASE_FAST_MS`]，后 40% 用 [`RELEASE_SLOW_MS`]。
const FAST_SHARE: f64 = 0.6;
const RELEASE_FAST_MS: f64 = 60.0;
const RELEASE_SLOW_MS: f64 = 800.0;

/// 最多压这么多 dB，免得把安静段也按到地里。
const MAX_REDUCTION_DB: f64 = 40.0;

/// 算 dB / 比值时的底，避免 log10(0)。
const FLOOR: f64 = 1e-9;

/// 包络小到这个值就当 0，免得 denormal 拖慢处理。
const DENORMAL: f64 = 1e-12;

/// 宿主给了 0、负数或者 NaN 时的兜底采样率。
const FALLBACK_RATE: f64 = 48_000.0;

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

/// 立体声联动的光电管压缩器：左右一起检测、一起压，声像不会被拧歪。
#[derive(Clone, Debug)]
pub struct Opto {
    rate: f64,
    /// 侧链一阶高通 `y[n] = a * (y[n-1] + x[n] - x[n-1])` 的系数、上个输出、上个输入。
    hp_a: f64,
    hp_y: f64,
    hp_x: f64,
    /// 检测包络（线性，已经过侧链加重）。
    env: f64,
    /// 当前衰减量（dB，正数 = 压了多少）。
    reduction: f64,
    /// 这一轮释放开始时的衰减量（dB），用来分"前 60% / 后 40%"。
    release_ref: f64,
}

impl Default for Opto {
    fn default() -> Self {
        let mut s = Self {
            rate: FALLBACK_RATE,
            hp_a: 0.0,
            hp_y: 0.0,
            hp_x: 0.0,
            env: 0.0,
            reduction: 0.0,
            release_ref: 0.0,
        };
        s.set_sample_rate(FALLBACK_RATE);
        s
    }
}

impl Opto {
    /// 按采样率建一个压缩器。
    pub fn new(rate: f64) -> Self {
        let mut s = Self::default();
        s.set_sample_rate(rate);
        s
    }

    pub fn set_sample_rate(&mut self, rate: f64) {
        self.rate = if rate.is_finite() && rate > 0.0 { rate } else { FALLBACK_RATE };
        // 一阶高通的系数：转折频率越高，a 越小，高频拎得越干净
        self.hp_a = 1.0 / (1.0 + std::f64::consts::TAU * EMPHASIS_HZ / self.rate);
        self.reset();
    }

    /// 回到"还没压过"的状态：一首歌的开头不该接手上一首的衰减。
    pub fn reset(&mut self) {
        self.hp_y = 0.0;
        self.hp_x = 0.0;
        self.env = 0.0;
        self.reduction = 0.0;
        self.release_ref = 0.0;
    }

    /// 当前衰减量（dB，正数），给测试和以后的面板用。
    pub fn reduction_db(&self) -> f64 {
        self.reduction
    }

    /// `peak_reduction` 0..1（压多少），`gain_db` -24..24（输出补偿），
    /// `emphasis` 0..1（侧链高频加重的量），`mix` 0..1（干湿比）。
    pub fn process(
        &mut self,
        l: &mut [f32],
        r: &mut [f32],
        peak_reduction: f64,
        gain_db: f64,
        emphasis: f64,
        mix: f64,
    ) {
        let n = l.len().min(r.len());
        if n == 0 {
            return;
        }

        // 一窗内不变的量先算好
        let det_rel = one_pole(DETECT_RELEASE_MS, self.rate);
        let atk = one_pole(ATTACK_MS, self.rate);
        let fast = one_pole(RELEASE_FAST_MS, self.rate);
        let slow = one_pole(RELEASE_SLOW_MS, self.rate);
        // Emphasis 100% 时把高通信号放大 12 dB 再叠加，高频段最多抬这么多
        let emph = emphasis.clamp(0.0, 1.0) * db_to_gain(EMPHASIS_DB);
        let amount = peak_reduction.clamp(0.0, 1.0);
        let makeup = db_to_gain(gain_db.clamp(-24.0, 24.0));
        let mix = mix.clamp(0.0, 1.0);
        let dry = 1.0 - mix;
        // 分界：衰减量掉到这一轮释放起点的一个比例以下，就换慢速尾巴
        let boundary = 1.0 - FAST_SHARE;

        for i in 0..n {
            // 左加右取平均当侧链；同相的信号最稳，硬声像也只是侧链小一点
            let x = 0.5 * (l[i] as f64 + r[i] as f64);
            // 一阶高通把高频拎出来，再按 Emphasis 抬回去
            let hp = self.hp_a * (self.hp_y + x - self.hp_x);
            self.hp_y = hp;
            self.hp_x = x;
            let side = x + emph * hp;

            // 峰值包络：峰一到立刻顶上去，没峰时按检测释放回落
            let rect = side.abs();
            if rect > self.env {
                self.env = rect;
            } else {
                self.env += (rect - self.env) * det_rel;
            }
            if self.env < DENORMAL {
                self.env = 0.0;
            }

            // 固定阈值 + 固定比率：超过阈值的那部分按 1 - 1/ratio 压掉
            let level_db = 20.0 * self.env.max(FLOOR).log10();
            let over = (level_db - THRESHOLD_DB).max(0.0);
            let target = (over * (1.0 - 1.0 / RATIO) * amount).min(MAX_REDUCTION_DB);

            // 衰减量的平滑：顶上去用起音，放下来用两段释放
            if target > self.reduction {
                // 新峰来了：这一轮释放就从这里算起
                self.release_ref = target;
                self.reduction += (target - self.reduction) * atk;
            } else {
                // 前 60% 的压缩量放得快，剩下的 40% 拖一条慢尾巴
                let ref_db = self.release_ref.max(self.reduction);
                let coef = if self.reduction > ref_db * boundary { fast } else { slow };
                self.reduction += (target - self.reduction) * coef;
            }

            // 干声乘衰减增益和输出补偿，再和干声 Mix
            let g = dry + mix * db_to_gain(-self.reduction) * makeup;
            let g = g as f32;
            l[i] *= g;
            r[i] *= g;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f64 = 48_000.0;

    /// 一段正弦，左右相同，从峰值开始（第一个样点就是 `amp`）。
    fn sine(hz: f64, amp: f64, n: usize) -> (Vec<f32>, Vec<f32>) {
        let phase = std::f64::consts::TAU * hz / RATE;
        let x: Vec<f32> = (0..n)
            .map(|i| (amp * (phase * i as f64 + std::f64::consts::FRAC_PI_2).cos()) as f32)
            .collect();
        (x.clone(), x)
    }

    /// 按 480 样点一块处理，模拟宿主的分块调用。
    fn run(o: &mut Opto, l: &mut [f32], r: &mut [f32], pr: f64, gain_db: f64, emph: f64, mix: f64) {
        for (bl, br) in l.chunks_mut(480).zip(r.chunks_mut(480)) {
            o.process(bl, br, pr, gain_db, emph, mix);
        }
    }

    /// 峰值。
    fn peak(x: &[f32]) -> f32 {
        x.iter().fold(0.0f32, |m, &v| m.max(v.abs()))
    }

    #[test]
    fn a_hot_signal_is_compressed() {
        // 0 dB（幅度 1.0）的正弦：比 -10 dB 阈值高 10 dB，3:1 之后该压掉约 6.7 dB
        let n = 48_000;
        let (mut l, mut r) = sine(1_000.0, 1.0, n);
        let dry = l.clone();
        let mut o = Opto::new(RATE);
        run(&mut o, &mut l, &mut r, 1.0, 0.0, 0.0, 1.0);

        let inp = peak(&dry[n - 2_000..]);
        let out = peak(&l[n - 2_000..]);
        assert!(out < inp * 0.7, "0 dB 输入应被压下来：输出 {out}，干声 {inp}");
        assert!(o.reduction_db() > 3.0, "衰减量只有 {} dB，太小", o.reduction_db());
    }

    #[test]
    fn a_quiet_signal_is_left_alone() {
        // -40 dB（幅度 0.01）的小信号在阈值以下：一点不压，原样放行
        let n = 48_000;
        let (mut l, mut r) = sine(1_000.0, 0.01, n);
        let (dry_l, dry_r) = (l.clone(), r.clone());
        let mut o = Opto::new(RATE);
        run(&mut o, &mut l, &mut r, 1.0, 0.0, 0.0, 1.0);

        assert_eq!(o.reduction_db(), 0.0, "阈值以下不该有衰减");
        assert_eq!(l, dry_l, "-40 dB 的信号该原样通过");
        assert_eq!(r, dry_r, "-40 dB 的信号该原样通过");
    }

    #[test]
    fn release_is_fast_first_then_slow() {
        let mut o = Opto::new(RATE);

        // 300 ms 的 0 dB 信号，把衰减顶上去
        let n = 14_400;
        let (mut l, mut r) = sine(1_000.0, 1.0, n);
        run(&mut o, &mut l, &mut r, 1.0, 0.0, 0.0, 1.0);
        let held = o.reduction_db();
        assert!(held > 4.0, "起音之后只压了 {held} dB");

        // 静音 150 ms：前 60% 的快速释放已经走完，慢速尾巴还在
        let (mut l, mut r) = (vec![0.0f32; 7_200], vec![0.0f32; 7_200]);
        run(&mut o, &mut l, &mut r, 1.0, 0.0, 0.0, 1.0);
        let after = o.reduction_db();
        assert!(after < held * 0.6, "快速释放没走完：还剩 {after} dB");
        assert!(after > 1.0, "慢速尾巴不该这么快就没了：只剩 {after} dB");

        // 再静音 3 秒：慢速尾巴基本放完
        let (mut l, mut r) = (vec![0.0f32; 144_000], vec![0.0f32; 144_000]);
        run(&mut o, &mut l, &mut r, 1.0, 0.0, 0.0, 1.0);
        assert!(o.reduction_db() < 0.3, "释放完还剩 {} dB", o.reduction_db());
    }

    #[test]
    fn emphasis_makes_the_highs_compress_first() {
        // 约 -16.5 dB 的 10 kHz：平直侧链在阈值以下，不压
        let n = 48_000;
        let amp = 0.15;
        let (mut l, mut r) = sine(10_000.0, amp, n);
        let (dry_l, dry_r) = (l.clone(), r.clone());
        let mut o = Opto::new(RATE);
        run(&mut o, &mut l, &mut r, 1.0, 0.0, 0.0, 1.0);
        assert_eq!(l, dry_l, "没有 Emphasis 时高压不该被压");
        assert_eq!(r, dry_r, "没有 Emphasis 时高压不该被压");

        // 侧链高频抬 12 dB：同样的信号顶过阈值，被压下来
        let (mut l, mut r) = sine(10_000.0, amp, n);
        let mut o = Opto::new(RATE);
        run(&mut o, &mut l, &mut r, 1.0, 0.0, 1.0, 1.0);
        let out = peak(&l[n - 2_000..]);
        assert!(out < (amp * 0.8) as f32, "Emphasis 应让高频更容易被压：输出峰值 {out}");
    }
}
