//! DS Transient 的 DSP：SPL Transient Designer 式的双包络差分瞬态塑形。
//!
//! 思路是拿两个包络跟随器跟同一路信号的绝对值：
//!
//! * **fast**：起音 0.5 ms、释放 40 ms——快得能跟上鼓点的打击头；
//! * **slow**：起音 5 ms、释放 250 ms——只跟得住整体的「身体」和衰减。
//!
//! fast 冲在前面、slow 落后半步，两者的差就代表「这一刻是不是瞬态」：
//!
//! ```text
//! t = (env_fast - env_slow) / max(env_fast, env_slow, 1e-9)   夹到 -1..1
//! ```
//!
//! 起音那一下 `t > 0`，衰减段 `t < 0`。于是
//!
//! ```text
//! gain_db = 12.0 * attack * max(t, 0) + 9.0 * sustain * max(-t, 0)
//! ```
//!
//! attack 为正抬瞬态（打击头更硬），为负压瞬态（更软更平）；sustain 为正抬衰减段
//! （尾巴更长、房间感更多），为负收掉衰减段（更干、更紧）。两者互不打架：attack 只碰
//! `t > 0` 的起音，sustain 只碰 `t < 0` 的身体。
//!
//! 增益算出来以后：`10^(gain_db/20) * 10^(output_db/20)`，最后按 Mix 和干声线性混合。
//!
//! 逐样本、左右声道各自独立检测（一边敲鼓不会把另一边带歪），内部 f64、进出 f32。
//! `process` 里不分配内存、不用 `unwrap`、不会 panic；采样率还没设（0）时两个包络都
//! 退化成「立刻等于输入」，`t = 0`，等于只做 Output 与 Mix，绝不放大出怪声。

use std::f64::consts::E;

/// fast 包络的起音时间常数（秒）：0.5 ms，打击头的上升沿基本跟得住。
const FAST_ATTACK_S: f64 = 0.0005;
/// fast 包络的释放时间常数（秒）：40 ms，冲到顶之后很快落回来，只为抓「变化」。
const FAST_RELEASE_S: f64 = 0.040;
/// slow 包络的起音时间常数（秒）：5 ms，比 fast 慢一个数量级。
const SLOW_ATTACK_S: f64 = 0.005;
/// slow 包络的释放时间常数（秒）：250 ms，跟住衰减段的轮廓，也就是「身体」。
const SLOW_RELEASE_S: f64 = 0.250;

/// 瞬态量除以两者较大值时，分母的下限：静音时两个包络都是 0，靠它挡住 0/0。
const EPS: f64 = 1e-9;

/// Attack 满量程（±1）时对起音段的增益：+12 dB 抬、-12 dB 压。
const ATTACK_RANGE_DB: f64 = 12.0;
/// Sustain 满量程（±1）时对衰减段的增益：+9 dB 抬、-9 dB 压。
const SUSTAIN_RANGE_DB: f64 = 9.0;

/// dB 转线性增益。
fn db_to_gain(db: f64) -> f64 {
    10f64.powf(db / 20.0)
}

/// 一阶包络的每样点系数 `exp(-1 / (seconds * rate))`。
///
/// 时间常数 `seconds` 秒、采样率 `rate` 时，每个样点把「包络与目标之间的距离」吃掉
/// `1 - 系数` 那么多：系数越接近 0 跟得越紧，越接近 1 越慢。起音与释放各有自己的系数，
/// 所以同一个跟随器能「上升快、回落慢」。
fn coef(seconds: f64, rate: f64) -> f64 {
    // 采样率还没设（0）或秒数是坏值时返回 0：`env = 0*env + 1*level = level`，
    // 包络立刻等于输入，两个包络一样，`t` 恒为 0，等于不塑形。
    // （就算不挡这一下，`exp(-1/0)` 也只是 0，不会 panic，但写清楚更好读。）
    if !(rate > 0.0) || !(seconds > 0.0) || !rate.is_finite() {
        return 0.0;
    }
    E.powf(-1.0 / (seconds * rate))
}

/// 包络跟随走一步：`env = c * env + (1 - c) * level`，就是一阶低通。
fn follow(env: f64, level: f64, c: f64) -> f64 {
    c * env + (1.0 - c) * level
}

/// 把参数夹进范围；NaN（宿主传坏值或字段没初始化）按 `fallback` 处理，免得 NaN 污染整块音频。
fn limit(v: f64, lo: f64, hi: f64, fallback: f64) -> f64 {
    if v.is_nan() { fallback } else { v.clamp(lo, hi) }
}

/// 一块音频里不变的参数：每块换算一次，逐样点只用，省掉重复的 `powf` 与夹取。
struct Params {
    /// -1..1，正=抬瞬态、负=压瞬态。
    attack: f64,
    /// -1..1，正=抬衰减段、负=收衰减段。
    sustain: f64,
    /// Output 的线性增益（-24..12 dB 换来的），只乘在湿声上。
    output: f64,
    /// 0..1 干湿比。
    mix: f64,
    /// 干声权重 `1 - mix`。
    dry: f64,
}

/// 双包络差分的瞬态塑形器：状态只有四个包络与四个系数，实时路径上无分配。
#[derive(Clone, Debug)]
pub struct Transient {
    /// 当前采样率（Hz）；0 表示未知，此时系数全 0、只做 Output 与 Mix。
    rate: f64,
    /// fast 包络的起音系数 / 释放系数。
    fast_attack: f64,
    fast_release: f64,
    /// slow 包络的起音系数 / 释放系数。
    slow_attack: f64,
    slow_release: f64,
    /// 两个声道的 fast 包络（线性峰值）。
    fast: [f64; 2],
    /// 两个声道的 slow 包络（线性峰值）。
    slow: [f64; 2],
}

impl Default for Transient {
    fn default() -> Self {
        let mut s = Self {
            rate: 48_000.0,
            fast_attack: 0.0,
            fast_release: 0.0,
            slow_attack: 0.0,
            slow_release: 0.0,
            fast: [0.0; 2],
            slow: [0.0; 2],
        };
        // 先按 48 kHz 把系数算好；`sound()` 随后会用真实采样率再调一次。
        s.set_sample_rate(48_000.0);
        s
    }
}

impl Transient {
    /// 设定采样率，重算四个一阶系数并清空包络。
    ///
    /// 0、负数、NaN 一律当作「未知」：系数记 0，包络退化成直通，`process` 仍然安全。
    pub fn set_sample_rate(&mut self, rate: f64) {
        if rate.is_finite() && rate > 0.0 {
            self.rate = rate;
            self.fast_attack = coef(FAST_ATTACK_S, rate);
            self.fast_release = coef(FAST_RELEASE_S, rate);
            self.slow_attack = coef(SLOW_ATTACK_S, rate);
            self.slow_release = coef(SLOW_RELEASE_S, rate);
        } else {
            self.rate = 0.0;
            self.fast_attack = 0.0;
            self.fast_release = 0.0;
            self.slow_attack = 0.0;
            self.slow_release = 0.0;
        }
        self.reset();
    }

    /// 清空两个声道的两个包络：从这里重新开始跟，开头不会残留上一段的包络。
    pub fn reset(&mut self) {
        self.fast = [0.0; 2];
        self.slow = [0.0; 2];
    }

    /// 处理一块立体声。
    ///
    /// * `attack`   -1..1（界面上的 -100..100% 已除过 100）
    /// * `sustain`  -1..1
    /// * `output_db` -24.0..12.0
    /// * `mix`      0..1
    pub fn process(
        &mut self,
        left: &mut [f32],
        right: &mut [f32],
        attack: f64,
        sustain: f64,
        output_db: f64,
        mix: f64,
    ) {
        // 参数先夹好：宿主给越界值也只是到头，不会乘出 +∞ dB。
        let mix = limit(mix, 0.0, 1.0, 0.0);
        let p = Params {
            attack: limit(attack, -1.0, 1.0, 0.0),
            sustain: limit(sustain, -1.0, 1.0, 0.0),
            output: db_to_gain(limit(output_db, -24.0, 12.0, 0.0)),
            mix,
            dry: 1.0 - mix,
        };

        // 两边长度不一致时按短的来，只处理成对的样点，绝不越界。
        let n = left.len().min(right.len());
        if self.rate > 0.0 {
            for i in 0..n {
                let l = left[i] as f64;
                let r = right[i] as f64;
                // 左右各自跟包络：敲在左边的鼓不会把右边的增益带歪。
                left[i] = (l * self.gain_at(0, l, &p)) as f32;
                right[i] = (r * self.gain_at(1, r, &p)) as f32;
            }
        } else {
            // 采样率未知：包络的时间常数没有意义（系数为 0 时 t 恒为 0），干脆旁路塑形，
            // 只留 Output 与 Mix，等于一个纯增益块——不猜、不炸。
            let g = p.dry + p.mix * p.output;
            for i in 0..n {
                left[i] = (left[i] as f64 * g) as f32;
                right[i] = (right[i] as f64 * g) as f32;
            }
        }
    }

    /// 一个样点、一个声道：推进两个包络，返回这一点的总乘数（含 Output 与干湿混合）。
    ///
    /// 返回的是乘在原始样点上的系数，所以干声 / 湿声的插值在这里一次算完：
    /// `(1 - mix) + mix * 湿声增益`，Mix = 0 时正好是 1.0（纯干声）。
    fn gain_at(&mut self, ch: usize, x: f64, p: &Params) -> f64 {
        let level = x.abs();

        // 包络跟随：信号比包络大就用起音系数（追得快），比包络小就用释放系数（落得慢）。
        // 这一步就是「上升沿 / 下降沿用不同时间常数」的包络跟随器。
        let fast = self.fast[ch];
        self.fast[ch] = if level > fast {
            follow(fast, level, self.fast_attack)
        } else {
            follow(fast, level, self.fast_release)
        };
        let slow = self.slow[ch];
        self.slow[ch] = if level > slow {
            follow(slow, level, self.slow_attack)
        } else {
            follow(slow, level, self.slow_release)
        };

        let fast = self.fast[ch];
        let slow = self.slow[ch];
        // 归一化的瞬态量：fast 比 slow 领先多少。分母取两者较大者，结果与绝对电平无关；
        // `max(.., EPS)` 挡住静音时两个包络都是 0 的 0/0。夹到 -1..1 是因为快慢两个包络
        // 的差再大也超不过较大者，夹一下只是给数值噪声兜底。
        let t = ((fast - slow) / fast.max(slow).max(EPS)).clamp(-1.0, 1.0);

        // t > 0 是起音段（打击头），t < 0 是衰减段（身体）。attack 只吃正的一半、
        // sustain 只吃负的一半，满量程时分别给到 12 dB 和 9 dB。
        let gain_db = ATTACK_RANGE_DB * p.attack * t.max(0.0)
            + SUSTAIN_RANGE_DB * p.sustain * (-t).max(0.0);

        // 动态增益转线性，再乘 Output：输出增益只算在湿声上，先压后提，Mix 才对得上刻度。
        let wet = db_to_gain(gain_db) * p.output;
        // 干湿线性混合：Mix = 0 是纯干声，1 是纯湿声。
        p.dry + p.mix * wet
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 造一块 48 kHz 的测试信号。
    fn block(samples: &[f32]) -> (Vec<f32>, Vec<f32>) {
        (samples.to_vec(), samples.to_vec())
    }

    /// Mix = 0 或 Attack / Sustain 都为 0 时，输出和输入逐位相同。
    #[test]
    fn flat_settings_pass_through() {
        let (mut l, mut r) = block(&[0.5, -0.25, 0.0, 0.9, -0.1]);
        let mut t = Transient::default();
        t.set_sample_rate(48_000.0);
        t.process(&mut l, &mut r, 0.0, 0.0, 0.0, 1.0);
        assert_eq!(l, vec![0.5, -0.25, 0.0, 0.9, -0.1]);

        let (mut l, mut r) = block(&[0.5, -0.25, 0.0, 0.9, -0.1]);
        let mut t = Transient::default();
        t.set_sample_rate(48_000.0);
        t.process(&mut l, &mut r, 1.0, 1.0, 0.0, 0.0);
        assert_eq!(l, vec![0.5, -0.25, 0.0, 0.9, -0.1]);
    }

    /// 采样率未知（0）时不能 panic，也不能放大出怪值：只剩 Output 与 Mix 有用。
    #[test]
    fn unknown_sample_rate_is_safe() {
        let (mut l, mut r) = block(&[0.3, -0.2, 1.0]);
        let mut t = Transient::default();
        t.set_sample_rate(0.0);
        t.process(&mut l, &mut r, 1.0, 1.0, 0.0, 1.0);
        assert_eq!(l, vec![0.3, -0.2, 1.0]);

        // Output 仍然照常生效（+6 dB 左右），Mix 也照常。
        let (mut l, mut r) = block(&[0.25]);
        let mut t = Transient::default();
        t.set_sample_rate(0.0);
        t.process(&mut l, &mut r, 1.0, 1.0, 6.0, 1.0);
        assert!((l[0] - 0.25 * db_to_gain(6.0) as f32).abs() < 1e-6);
    }

    /// 静音进来还是静音出去，没有 NaN。
    #[test]
    fn silence_stays_silent() {
        let (mut l, mut r) = (vec![0.0f32; 64], vec![0.0f32; 64]);
        let mut t = Transient::default();
        t.set_sample_rate(44_100.0);
        t.process(&mut l, &mut r, 1.0, 1.0, 12.0, 1.0);
        assert!(l.iter().chain(r.iter()).all(|s| s.is_finite() && *s == 0.0));
    }

    /// Attack 为正时，起音那一下被抬起来；为负时被压下去。左右一致（同一路信号）。
    #[test]
    fn attack_boosts_or_cuts_the_head() {
        let step = [1.0f32; 32];

        let (mut l, mut r) = block(&step);
        let mut up = Transient::default();
        up.set_sample_rate(48_000.0);
        up.process(&mut l, &mut r, 1.0, 0.0, 0.0, 1.0);
        assert!(l[0] > 1.0, "attack 正应当抬起第一个样点");
        assert_eq!(l, r);

        let (mut l, mut r) = block(&step);
        let mut down = Transient::default();
        down.set_sample_rate(48_000.0);
        down.process(&mut l, &mut r, -1.0, 0.0, 0.0, 1.0);
        assert!(l[0] < 1.0, "attack 负应当压住第一个样点");
    }

    /// 稳态（一直是 1.0）时两个包络追上同一个值，增益回到 0 dB：
    /// 也就是说塑形只发生在变化处，长音的电平不会被推走。
    #[test]
    fn steady_state_returns_to_unity() {
        // 4 秒 @48 kHz：slow 包络的释放是 250 ms，16 个时间常数之后已经追上 1.0。
        let (mut l, mut r) = block(&[1.0; 192_000]);
        let mut t = Transient::default();
        t.set_sample_rate(48_000.0);
        t.process(&mut l, &mut r, 1.0, 1.0, 0.0, 1.0);
        // 末尾几个样点应该几乎等于原值。
        assert!((l[191_990] - 1.0).abs() < 1e-3, "末尾 {}", l[191_990]);
    }

    /// 左右长度不一致时只处理成对的部分，不 panic；reset 之后包络归零。
    #[test]
    fn uneven_lengths_and_reset() {
        let mut l = vec![0.8f32; 8];
        let mut r = vec![0.8f32; 3];
        let mut t = Transient::default();
        t.set_sample_rate(96_000.0);
        t.process(&mut l, &mut r, 1.0, 1.0, 0.0, 1.0);
        assert_eq!(r.len(), 3);
        assert!(l[3..].iter().all(|&s| s == 0.8), "超出右声道的样点不该被改");

        t.reset();
        assert_eq!(t.fast, [0.0; 2]);
        assert_eq!(t.slow, [0.0; 2]);
    }
}
