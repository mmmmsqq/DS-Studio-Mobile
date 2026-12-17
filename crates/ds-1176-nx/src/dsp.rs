//! DS 1176 NX 的 DSP：FET（场效应管）风格的快速压缩器，从 `crates/ds-1176/src/dsp.rs` 抄过来。
//!
//! 和原版相比改了这几处：
//!
//! 1. Ratio 从四档变五档，第四档是 1176 的「四个按钮全按下」（ALL），比率按接近限制处理；
//! 2. 去掉 Mix（新外壳没有干湿比），换成 Output 输出增益，同样平滑，避免拉杆时咔哒；
//! 3. 每块记住这一块的最大增益衰减（[`Compressor1176::last_gain_reduction_db`]），给编辑器画 GR 表；
//! 4. 面板上的 SIDE CHAIN 开关给检测器加一路 120 Hz 单极高通：打开后低频不再推动压缩，
//!    底鼓踩下去也不会把整个混音压抽；
//! 5. 面板上的 BYPASS 开关直接旁通整条链（连 Input 增益也不算），按 10 ms 斜率混回干声，切换不咔哒。
//!
//! 信号链（每个声道）：
//!
//! 1. 输入增益（-24..+24 dB）先把信号推进固定的 -20 dBFS 阈值；
//! 2. 峰值检测器取左右声道绝对值的较大者，左右联动，立体声像不会压歪（SIDE CHAIN 打开时检测器先过一路
//!    120 Hz 低切）；
//! 3. 检测包络按 attack / release 一阶平滑，attack 最快约 20 µs，release 50 ms..1.1 s；
//! 4. 固定阈值、6 dB 软拐点，比率五档 4:1 / 8:1 / 12:1 / 20:1 / ALL，算出增益衰减；
//! 5. 乘上衰减后的增益，再乘输出增益。
//!
//! 这是 1176 式压缩器的近似：真正的 1176 从输出取侧链（反馈式），这里用输入侧链，但固定
//! 阈值、多档比率、极快 attack 和 FET 式的峰值响应都按它的手感来。峰值检测加极快 attack
//! 会带来一点谐波染色，那正是 FET 压缩器的味道。
//!
//! 全程 f64 运算，进出 f32；没有 `unsafe`，`process` 里不分配内存。

/// 固定阈值（dBFS）。1176 的阈值是固定的，靠 Input 把信号推上去。
const THRESHOLD_DB: f64 = -20.0;

/// 软拐点宽度（dB）：从 -23 dB 开始压，到 -17 dB 进入完整比率。
const KNEE_DB: f64 = 6.0;

/// 五档比率，与 `RATIO_NAMES` 一一对应；最后一档是四个按钮全按下（ALL），按接近限制处理。
const RATIOS: [f64; 5] = [4.0, 8.0, 12.0, 20.0, 1000.0];

/// Attack 的范围：0% → 20 µs，100% → 800 µs（对数映射）。
const ATTACK_MIN_US: f64 = 20.0;
const ATTACK_MAX_US: f64 = 800.0;

/// Release 的范围：0% → 50 ms，100% → 1.1 s（对数映射）。
const RELEASE_MIN_MS: f64 = 50.0;
const RELEASE_MAX_MS: f64 = 1100.0;

/// 单次最大增益衰减，防止极端输入把增益算到 0。
const MAX_REDUCTION_DB: f64 = 60.0;

/// 算 dB 时的底，避免 log10(0)。
const FLOOR: f64 = 1e-9;

/// Input / Output 的平滑时间常数（ms）：拉杆或自动化时滑过去，避免咔哒。
const SMOOTH_MS: f64 = 10.0;

/// 侧链低切的拐点（Hz）：SIDE CHAIN 打开时检测器只看这以上的频率（1176 常见的侧链低切改法）。
const SC_HZ: f64 = 120.0;

/// 采样率兜底值：宿主给了 0、负数或者 NaN 时按它算。
const FALLBACK_RATE: f64 = 48_000.0;

/// 采样率兜底。
fn sanitize_rate(rate: f64) -> f64 {
    if rate.is_finite() && rate >= 1_000.0 { rate } else { FALLBACK_RATE }
}

/// 一阶时间常数：`ms` 毫秒在 `rate` 采样率下的系数。
///
/// 时间常数短于一个采样时按一个采样算，免得系数变成 0 或者负数。
fn time_coef(ms: f64, rate: f64) -> f64 {
    (-1.0 / (ms.max(0.001) * 0.001 * rate).max(1.0)).exp()
}

/// 对数映射：0..100% → `min..max`。
fn log_map(pct: f64, min: f64, max: f64) -> f64 {
    let t = pct.clamp(0.0, 100.0) / 100.0;
    min * (max / min).powf(t)
}

/// Attack 的百分比换成微秒：0% = 20 µs，100% = 800 µs，中间按对数。
pub fn attack_us(pct: f64) -> f64 {
    log_map(pct, ATTACK_MIN_US, ATTACK_MAX_US)
}

/// Release 的百分比换成毫秒：0% = 50 ms，100% = 1.1 s，中间按对数。
pub fn release_ms(pct: f64) -> f64 {
    log_map(pct, RELEASE_MIN_MS, RELEASE_MAX_MS)
}

/// 软拐点增益计算：返回超过固定阈值后应该衰减的 dB 数（0 表示不压）。
///
/// 拐点下半段是二次曲线：在 -knee/2 处斜率为 0，在 +knee/2 处与完整比率的直线平滑衔接。
fn reduction_db(level_db: f64, ratio: f64) -> f64 {
    let overshoot = level_db - THRESHOLD_DB;
    let half = KNEE_DB * 0.5;
    let slope = 1.0 - 1.0 / ratio.max(1.0);
    let reduction = if overshoot <= -half {
        0.0
    } else if overshoot >= half {
        overshoot * slope
    } else {
        let x = overshoot + half;
        slope * x * x / (2.0 * KNEE_DB)
    };
    reduction.clamp(0.0, MAX_REDUCTION_DB)
}

/// 逐样本平滑的参数（一阶低通）。第一次收到目标值时直接跳到它，之后才慢慢滑过去。
#[derive(Clone, Copy, Debug)]
struct Smooth {
    v: f64,
    a: f64,
    init: bool,
}

impl Smooth {
    fn new(rate: f64) -> Self {
        Self { v: 0.0, a: time_coef(SMOOTH_MS, rate), init: false }
    }

    fn set_rate(&mut self, rate: f64) {
        self.a = time_coef(SMOOTH_MS, rate);
    }

    fn reset(&mut self) {
        self.v = 0.0;
        self.init = false;
    }

    fn next(&mut self, target: f64) -> f64 {
        if !self.init {
            self.v = target;
            self.init = true;
        } else {
            self.v = target + (self.v - target) * self.a;
            // 收敛到 1e-12 以内就直接吸附：既省一次乘法，也不留 denormal。
            if (self.v - target).abs() < 1e-12 {
                self.v = target;
            }
        }
        self.v
    }
}

/// 1176 风格的 FET 压缩器。
#[derive(Clone, Debug)]
pub struct Compressor1176 {
    rate: f64,
    /// 检测包络（线性峰值）。
    env: f64,
    input: Smooth,
    output: Smooth,
    /// 侧链高通的单极低通状态（左 / 右）与它的系数：高通后的信号 = 原信号 - 这个低通。
    sc_lp: [f64; 2],
    sc_coef: f64,
    /// 侧链开关（0 = 全频检测，1 = 低切）与旁通（0 = 处理，1 = 直通）的平滑值。
    sc: Smooth,
    bypass: Smooth,
    /// 上一块里最大的增益衰减（dB，正数）：给电平表用。
    gr_db: f64,
}

impl Default for Compressor1176 {
    fn default() -> Self {
        let mut s = Self {
            rate: FALLBACK_RATE,
            env: 0.0,
            input: Smooth::new(FALLBACK_RATE),
            output: Smooth::new(FALLBACK_RATE),
            sc_lp: [0.0; 2],
            sc_coef: 0.0,
            sc: Smooth::new(FALLBACK_RATE),
            bypass: Smooth::new(FALLBACK_RATE),
            gr_db: 0.0,
        };
        s.set_sample_rate(FALLBACK_RATE);
        s
    }
}

impl Compressor1176 {
    /// 设置采样率并清空状态。时间常数只跟采样率有关，在这里一次算好。
    pub fn set_sample_rate(&mut self, rate: f64) {
        self.rate = sanitize_rate(rate);
        self.input.set_rate(self.rate);
        self.output.set_rate(self.rate);
        self.sc.set_rate(self.rate);
        self.bypass.set_rate(self.rate);
        // 120 Hz 单极低通：高通 = 原信号 - 低通，系数只跟采样率有关。
        self.sc_coef = (-std::f64::consts::TAU * SC_HZ / self.rate).exp();
        self.reset();
    }

    /// 丢掉检测包络和平滑状态，像一首歌的开头。
    pub fn reset(&mut self) {
        self.env = 0.0;
        self.input.reset();
        self.output.reset();
        self.sc_lp = [0.0; 2];
        self.sc.reset();
        self.bypass.reset();
        self.gr_db = 0.0;
    }

    /// 上一块里最大的增益衰减，单位 dB（正数，0 表示没压）：编辑器画 GR 表用它。
    pub fn last_gain_reduction_db(&self) -> f64 {
        self.gr_db
    }

    /// 处理一个立体声块。
    ///
    /// 所有参数装在一个 [`CompParams`] 里，省得像老版本那样排七个位置参数；字段的含义见它的文档。
    /// 每块只碰自己那点状态，没有分配、没有 `unsafe`。
    pub fn process(&mut self, left: &mut [f32], right: &mut [f32], p: &CompParams) {
        let frames = left.len().min(right.len());
        self.gr_db = 0.0;
        if frames == 0 {
            return;
        }

        let input_db = if p.input_db.is_finite() { p.input_db.clamp(-24.0, 24.0) } else { 0.0 };
        let output_db = if p.output_db.is_finite() { p.output_db.clamp(-24.0, 24.0) } else { 0.0 };
        let input_target = 10f64.powf(input_db / 20.0);
        let output_target = 10f64.powf(output_db / 20.0);
        let ratio = RATIOS[p.ratio.clamp(0, 4) as usize];
        let atk = time_coef(attack_us(p.attack_pct) * 0.001, self.rate);
        let rel = time_coef(release_ms(p.release_pct), self.rate);
        let sc_target = if p.sidechain { 1.0 } else { 0.0 };
        let bypass_target = if p.bypass { 1.0 } else { 0.0 };

        for i in 0..frames {
            // 旁通与侧链也按 10 ms 滑过去：掰开关时不会「咔」一下。
            let bp = self.bypass.next(bypass_target);
            let sc = self.sc.next(sc_target);
            let g_in = self.input.next(input_target);
            let g_out = self.output.next(output_target);

            // 处理前的干声：旁通时要原样还回去。
            let in_l = left[i];
            let in_r = right[i];
            let dry_l = in_l as f64 * g_in;
            let dry_r = in_r as f64 * g_in;

            // 侧链高通：检测器听到的低频被削掉（低通一路跟踪，开关时不必从零重新收敛）。
            self.sc_lp[0] = dry_l + (self.sc_lp[0] - dry_l) * self.sc_coef;
            self.sc_lp[1] = dry_r + (self.sc_lp[1] - dry_r) * self.sc_coef;
            if self.sc_lp[0].abs() < 1e-15 && self.sc_lp[1].abs() < 1e-15 {
                self.sc_lp = [0.0; 2];
            }

            // 峰值检测：左右取大，立体声联动，声像不会被压歪；全频与高通两路按开关混。
            let full = dry_l.abs().max(dry_r.abs());
            let high = (dry_l - self.sc_lp[0]).abs().max((dry_r - self.sc_lp[1]).abs());
            let peak = full + (high - full) * sc;
            let coef = if peak > self.env { atk } else { rel };
            self.env = peak + (self.env - peak) * coef;
            // 包络小到可以忽略时直接归零，避免 denormal 拖慢处理。
            if self.env < 1e-12 {
                self.env = 0.0;
            }

            let level_db = 20.0 * self.env.max(FLOOR).log10();
            let reduction = reduction_db(level_db, ratio);
            if reduction > self.gr_db {
                self.gr_db = reduction;
            }
            let gain = 10f64.powf(-reduction / 20.0);

            let wet_l = dry_l * gain * g_out;
            let wet_r = dry_r * gain * g_out;
            // 旁通把整条链（含 Input / Output 增益）换成原声。
            left[i] = (in_l as f64 * bp + wet_l * (1.0 - bp)) as f32;
            right[i] = (in_r as f64 * bp + wet_r * (1.0 - bp)) as f32;
        }
    }
}

/// 一块要用的全部参数：面板上八个参数里，跟声音有关的那七个（`meter` 只管画表，进不来）。
///
/// 各字段的范围与面板一致：
///
/// * `input_db` / `output_db`：-24..+24 dB，输入增益推动固定阈值，输出增益补回被压掉的电平；
/// * `ratio`：0..4 对应 4:1 / 8:1 / 12:1 / 20:1 / ALL（见 [`RATIOS`]，面板上的五格按钮）；
/// * `attack_pct` / `release_pct`：0..100%，对数映射到 20 µs..800 µs、50 ms..1.1 s；
/// * `sidechain`：检测器 120 Hz 低切（面板上的 SIDE CHAIN）；
/// * `bypass`：整体旁通（面板上的 BYPASS），旁通时输出就是输入。
#[derive(Clone, Copy, Debug)]
pub struct CompParams {
    pub input_db: f64,
    pub output_db: f64,
    pub ratio: i32,
    pub attack_pct: f64,
    pub release_pct: f64,
    pub sidechain: bool,
    pub bypass: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::TAU;

    const SR: f64 = 48_000.0;

    /// 生成一段左右相同的正弦波。
    fn sine(frames: usize, amp: f64, hz: f64) -> (Vec<f32>, Vec<f32>) {
        let mut l = Vec::with_capacity(frames);
        let mut r = Vec::with_capacity(frames);
        for i in 0..frames {
            let v = (amp * (TAU * hz * i as f64 / SR).sin()) as f32;
            l.push(v);
            r.push(v);
        }
        (l, r)
    }

    fn peak(x: &[f32]) -> f64 {
        x.iter().fold(0.0f64, |m, &v| m.max(v.abs() as f64))
    }

    /// 测试用的参数：输入 / 输出 0 dB，不开侧链、不旁通；比率与两个时间由调用者给。
    fn params(ratio: i32, attack_pct: f64, release_pct: f64) -> CompParams {
        CompParams { input_db: 0.0, output_db: 0.0, ratio, attack_pct, release_pct, sidechain: false, bypass: false }
    }

    /// 0 dBFS 的正弦远远超过 -20 dB 的固定阈值，应被大幅压缩。
    #[test]
    fn zero_db_input_is_compressed_hard() {
        let frames = SR as usize;
        let (mut l, mut r) = sine(frames, 1.0, 1_000.0);
        let mut dsp = Compressor1176::default();
        dsp.set_sample_rate(SR);
        dsp.process(&mut l, &mut r, &params(0, 50.0, 50.0));

        // 丢掉起音段，看稳态。
        let out = peak(&l[frames / 2..]);
        // 0 dB 超过阈值 20 dB，4:1 的稳态衰减是 15 dB，输出约 -15 dBFS。
        let expected = 10f64.powf(-15.0 / 20.0);
        assert!(out < 0.3, "0 dB 信号没有被大幅压缩：输出峰值 {out}");
        assert!(out > 0.1, "压缩过头了：输出峰值 {out}");
        assert!((out - expected).abs() < 0.02, "4:1 的衰减应约 15 dB：输出 {out}，期望 {expected}");
        // 这一块的 GR 也报出来了，和稳态衰减对得上。
        assert!((dsp.last_gain_reduction_db() - 15.0).abs() < 0.2, "GR {}", dsp.last_gain_reduction_db());
    }

    /// -30 dBFS 在软拐点下方，即使 ALL 也不该动它。
    #[test]
    fn minus_thirty_db_input_passes_almost_unchanged() {
        let frames = SR as usize;
        let amp = 10f64.powf(-30.0 / 20.0);
        let (mut l, mut r) = sine(frames, amp, 1_000.0);
        let (orig_l, orig_r) = (l.clone(), r.clone());

        let mut dsp = Compressor1176::default();
        dsp.set_sample_rate(SR);
        dsp.process(&mut l, &mut r, &params(4, 50.0, 50.0));

        let mut max_diff = 0.0f64;
        for i in frames / 2..frames {
            max_diff = max_diff.max((l[i] - orig_l[i]).abs() as f64);
            max_diff = max_diff.max((r[i] - orig_r[i]).abs() as f64);
        }
        assert!(max_diff < 1e-5, "-30 dB 信号被改变了 {max_diff}");
        assert_eq!(dsp.last_gain_reduction_db(), 0.0);
    }

    /// 两个时间旋钮的端点要正好落在 1176 的范围内（对数映射）。
    #[test]
    fn time_controls_map_to_the_1176_ranges() {
        assert!((attack_us(0.0) - 20.0).abs() < 1e-9);
        assert!((attack_us(100.0) - 800.0).abs() < 1e-9);
        assert!((release_ms(0.0) - 50.0).abs() < 1e-9);
        assert!((release_ms(100.0) - 1_100.0).abs() < 1e-9);
    }

    /// 软拐点细节：-30 dB 不压，-20 dB 开始温和地压，越往上压得越多。
    #[test]
    fn knee_is_soft_and_only_bites_near_the_threshold() {
        assert_eq!(reduction_db(-30.0, 20.0), 0.0);
        let at_threshold = reduction_db(-20.0, 20.0);
        assert!(at_threshold > 0.0);
        assert!(at_threshold < reduction_db(-10.0, 20.0));
    }

    /// 五档比率越高，压得越多（ALL 比 20:1 还多）。
    #[test]
    fn higher_ratios_reduce_more() {
        let frames = SR as usize;
        let mut last = 1.0;
        for ratio in 0..5 {
            let (mut l, mut r) = sine(frames, 1.0, 1_000.0);
            let mut dsp = Compressor1176::default();
            dsp.set_sample_rate(SR);
            dsp.process(&mut l, &mut r, &params(ratio, 50.0, 50.0));
            let out = peak(&l[frames / 2..]);
            assert!(out < last, "第 {ratio} 档没有比上一档压得更多：输出 {out}");
            last = out;
        }
    }

    /// Output 是压缩之后的增益：+6 dB 让输出正好翻倍，-6 dB 正好减半。
    #[test]
    fn output_gain_scales_the_compressed_signal() {
        let frames = SR as usize;
        let run = |out_db: f64| {
            let (mut l, mut r) = sine(frames, 1.0, 1_000.0);
            let mut dsp = Compressor1176::default();
            dsp.set_sample_rate(SR);
            dsp.process(&mut l, &mut r, &CompParams { output_db: out_db, ..params(3, 50.0, 50.0) });
            peak(&l[frames / 2..])
        };
        let unity = run(0.0);
        assert!((run(6.0) / unity - 2.0).abs() < 0.01);
        assert!((run(-6.0) / unity - 0.5).abs() < 0.01);
    }

    /// BYPASS：输出和输入逐个采样一模一样，连 Input 增益都不算（这里把 Input 推了 +12 dB 验证）。
    #[test]
    fn bypass_returns_the_input_untouched() {
        let frames = SR as usize;
        let (mut l, mut r) = sine(frames, 0.25, 440.0);
        let (orig_l, orig_r) = (l.clone(), r.clone());
        let mut dsp = Compressor1176::default();
        dsp.set_sample_rate(SR);
        dsp.process(&mut l, &mut r, &CompParams { input_db: 12.0, bypass: true, ..params(4, 50.0, 50.0) });
        for i in 0..frames {
            assert_eq!(l[i], orig_l[i], "第 {i} 个采样被旁通改掉了");
            assert_eq!(r[i], orig_r[i], "第 {i} 个采样被旁通改掉了");
        }
    }

    /// SIDE CHAIN：打开 120 Hz 低切后，低频信号触发的增益衰减明显变少。
    #[test]
    fn sidechain_low_cut_lets_bass_through() {
        let frames = SR as usize;
        let bass = |sidechain: bool| {
            let (mut l, mut r) = sine(frames, 1.0, 60.0);
            let mut dsp = Compressor1176::default();
            dsp.set_sample_rate(SR);
            dsp.process(&mut l, &mut r, &CompParams { sidechain, ..params(0, 50.0, 50.0) });
            dsp.last_gain_reduction_db()
        };
        let (flat, cut) = (bass(false), bass(true));
        assert!(flat > 2.0, "60 Hz 全频检测应该压下去：GR {flat}");
        assert!(cut < flat - 1.5, "低切后 60 Hz 不该被压得一样多：全频 {flat}，低切 {cut}");
    }
}
