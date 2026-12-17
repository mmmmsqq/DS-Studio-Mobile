//! 分频延迟的 DSP：Linkwitz-Riley 分频 → 低 / 高两段各自延迟 → 按 MORPH / SHAPE 做时间与声像展开 →
//! 与直通的另一段相加 → 按 DRY / WET 混干声。
//!
//! 分频点用 4 阶 Linkwitz-Riley（LR4）：低通和高通各是两个 2 阶 Butterworth 串联（同一个分频点、
//! Q = 1/√2），与 `ds-multiband` 的写法一致。同一个分频点上 LR4 的低通与高通相加是幅度平坦的全通，所以
//! 「没选中的那一段直通 + 选中的那一段延迟回来」拼起来只在分频点附近留一点小波纹，不会在分频点上塌一个坑。
//!
//! 延迟是两层环形缓冲：每个声道两条 3 秒的线，一条归低频、一条归高频。只延迟选中的频段，反馈也只写在
//! 那一段自己的线上（低段的回声里不会混进高频）；Band = Both 时两段各走各的线，回声也各自留在自己那一段。
//! 两条线每块都照常写，所以切换 Band 时听到的是最近的信号，而不是一条停在那里发霉的旧缓冲。
//!
//! 这一版照原版面板补了四件事：
//! * **MORPH**：高段的延迟时间在 Time 的基础上最多再拉长一倍（100% = 低段的 2×），
//!   同时把两只频段按 SHAPE 做等功率声像展开；
//! * **SHAPE**：Flat / Rise / Fall 选展开方向，Wave 是慢慢摆动的 autopan，Rnd 是固定偏置的宽声场；
//! * **LOW CUT**：反馈回路里的 2 阶高通，挡住低频在延迟线里越滚越多的泥；
//! * **SMOOTH**：Time / Morph 改变时读指针滑过去的时间（2..250 ms），拧旋钮不爆音。
//!
//! 全程 f64 运算，没有 `unsafe`，也没有 `unwrap`：缓冲只在 `new` / `set_sample_rate` 里分配一次，
//! `process` 只碰固定大小的状态，不分配、不 panic。采样率给 0 / NaN / 离谱的值时退回 48 kHz，参数一律夹回
//! 各自的范围。

use std::f64::consts::{FRAC_1_SQRT_2, PI};

/// 采样率兜底值：宿主给了 0、负数或者 NaN 时按它算。
const FALLBACK_RATE: f64 = 48000.0;

/// 采样率能接受的范围（Hz）：太小的算不出来，太大的会分配出离谱的缓冲。
const MIN_RATE: f64 = 1000.0;
const MAX_RATE: f64 = 768_000.0;

/// 每条延迟线的长度（秒）。Time 上限 1.5 s，MORPH 100% 时高段拉到 2×，正好 3 s。
const MAX_DELAY_S: f64 = 3.0;

/// Time 的范围（毫秒），与 `lib.rs` 里参数的 `range` 对应。
const MIN_TIME_MS: f64 = 1.0;
const MAX_TIME_MS: f64 = 1500.0;

/// 参数平滑的时间常数（ms）：拧旋钮时逐样本滑过去，不爆音。
const SMOOTH_MS: f64 = 10.0;

/// SMOOTH 参数映射到的时间常数（ms）：0% 很跟手，100% 慢慢滑过去。
const MIN_SMOOTH_MS: f64 = 2.0;
const MAX_SMOOTH_MS: f64 = 250.0;

/// 分频点的范围（Hz），与 `lib.rs` 里 Split 的 `range` 对应。
const MIN_SPLIT: f64 = 100.0;
const MAX_SPLIT: f64 = 8000.0;

/// 新实例的分频点（Hz）。
const DEFAULT_SPLIT: f64 = 800.0;

/// 分频点最多贴到奈奎斯特频率的这个比例。
const NYQUIST_MARGIN: f64 = 0.45;

/// 反馈高通的范围与新实例值（Hz），与 `lib.rs` 里 Low Cut 的 `range` 对应。
const MIN_LOW_CUT: f64 = 20.0;
const MAX_LOW_CUT: f64 = 1000.0;
const DEFAULT_LOW_CUT: f64 = 80.0;

/// 采样率兜底：宿主给了 0、负数、NaN 或者小到算不出来的值时按 48 kHz 算，太大的一律夹到上限。
fn sanitize_rate(rate: f64) -> f64 {
    if rate.is_finite() && rate >= MIN_RATE { rate.min(MAX_RATE) } else { FALLBACK_RATE }
}

/// 分频点能落在的范围（Hz）：参数的 100..8000，并且仍低于 0.45·fs。
fn split_range(rate: f64) -> (f64, f64) {
    let hi = (rate * NYQUIST_MARGIN).min(MAX_SPLIT);
    let lo = MIN_SPLIT.min(hi);
    (lo, hi)
}

/// 反馈高通能落在的范围（Hz）：参数的 20..1000，并且仍低于 0.45·fs。
fn low_cut_range(rate: f64) -> (f64, f64) {
    let hi = (rate * NYQUIST_MARGIN).min(MAX_LOW_CUT);
    let lo = MIN_LOW_CUT.min(hi);
    (lo, hi)
}

/// 一阶平滑的系数：`ms` 的时间常数。
fn smoothing_for(rate: f64, ms: f64) -> f64 {
    (-1.0 / (ms.max(0.1) * 0.001 * rate).max(1.0)).exp()
}

/// 一阶平滑的系数：默认的 `SMOOTH_MS`。
fn smoothing(rate: f64) -> f64 {
    smoothing_for(rate, SMOOTH_MS)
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

    /// 换成本次 `SMOOTH` 指定的时间常数。
    fn set_time_constant(&mut self, rate: f64, ms: f64) {
        self.a = smoothing_for(rate, ms);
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

    /// 忘掉手里的值：下一次 `set_target` 会直接落上去（`reset` 用）。
    fn restart(&mut self) {
        self.v = 0.0;
        self.target = 0.0;
        self.init = false;
    }
}

/// 一个二阶节，Direct Form II Transposed，系数按 RBJ cookbook 算。
#[derive(Clone, Copy, Debug)]
struct Biquad {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
    z1: f64,
    z2: f64,
}

impl Biquad {
    /// 2 阶 Butterworth：`low` 为真做低通，否则做高通（Q = 1/√2）。
    fn design(rate: f64, fc: f64, low: bool) -> Self {
        // 分频点贴着奈奎斯特频率时 w0 太靠 π，先夹住，保证系数可用。
        let fc = fc.clamp(1.0, rate * 0.45);
        let w0 = 2.0 * PI * fc / rate;
        let (sin, cos) = w0.sin_cos();
        // Q = 1/√2 ⇒ alpha = sin(w0) / (2Q) = sin(w0) · (1/√2)。
        let alpha = sin * FRAC_1_SQRT_2;
        let a0 = 1.0 + alpha;
        let (b0, b1, b2) = if low {
            let k = 1.0 - cos;
            (0.5 * k, k, 0.5 * k)
        } else {
            let k = 1.0 + cos;
            (0.5 * k, -k, 0.5 * k)
        };
        Self {
            b0: b0 / a0,
            b1: b1 / a0,
            b2: b2 / a0,
            a1: -2.0 * cos / a0,
            a2: (1.0 - alpha) / a0,
            z1: 0.0,
            z2: 0.0,
        }
    }

    fn process(&mut self, x: f64) -> f64 {
        let y = self.b0 * x + self.z1;
        self.z1 = self.b1 * x - self.a1 * y + self.z2;
        self.z2 = self.b2 * x - self.a2 * y;
        y
    }

    fn reset(&mut self) {
        self.z1 = 0.0;
        self.z2 = 0.0;
    }

    /// 只换系数、留着状态：拖动低切 / 分频点时不会把滤波器里的声音清掉，也就不会爆音。
    fn copy_coeffs(&mut self, other: &Self) {
        self.b0 = other.b0;
        self.b1 = other.b1;
        self.b2 = other.b2;
        self.a1 = other.a1;
        self.a2 = other.a2;
    }
}

/// 分频点上的一侧滤波：两个 2 阶 Butterworth 串联，也就是 4 阶 Linkwitz-Riley。
#[derive(Clone, Copy, Debug)]
struct LinkwitzRiley {
    first: Biquad,
    second: Biquad,
}

impl LinkwitzRiley {
    fn lowpass(rate: f64, fc: f64) -> Self {
        Self { first: Biquad::design(rate, fc, true), second: Biquad::design(rate, fc, true) }
    }

    fn highpass(rate: f64, fc: f64) -> Self {
        Self { first: Biquad::design(rate, fc, false), second: Biquad::design(rate, fc, false) }
    }

    fn process(&mut self, x: f64) -> f64 {
        self.second.process(self.first.process(x))
    }

    fn reset(&mut self) {
        self.first.reset();
        self.second.reset();
    }

    fn copy_coeffs(&mut self, other: &Self) {
        self.first.copy_coeffs(&other.first);
        self.second.copy_coeffs(&other.second);
    }
}

/// 一条 3 秒的环形延迟线（一个频段、一个声道）。读的位置按小数延迟线性插值。
#[derive(Clone, Debug)]
struct Line {
    buf: Vec<f64>,
    /// 下一个样点写在哪。
    pos: usize,
}

impl Line {
    fn new(rate: f64) -> Self {
        let len = (rate * MAX_DELAY_S).ceil() as usize + 4;
        Self { buf: vec![0.0; len.max(8)], pos: 0 }
    }

    /// 这条线能给出的最长延迟（样点）：留两个格，读指针永远不追到写指针。
    fn max_delay(&self) -> f64 {
        (self.buf.len() - 2) as f64
    }

    fn reset(&mut self) {
        for s in &mut self.buf {
            *s = 0.0;
        }
        self.pos = 0;
    }

    /// 读一个延迟 `delay` 样点的样点（线性插值），不写。
    fn read(&self, delay: f64) -> f64 {
        let len = self.buf.len();
        let d = delay.clamp(1.0, self.max_delay());
        let r = self.pos as f64 - d;
        let i = r.floor();
        let frac = r - i;
        let i0 = (i as i64).rem_euclid(len as i64) as usize;
        let i1 = if i0 + 1 == len { 0 } else { i0 + 1 };
        self.buf[i0] + (self.buf[i1] - self.buf[i0]) * frac
    }

    /// 把一个样点写进当前位置并前进一格。
    fn write(&mut self, x: f64) {
        self.buf[self.pos] = x;
        self.pos += 1;
        if self.pos >= self.buf.len() {
            self.pos = 0;
        }
    }

    /// 读一个延迟 `delay` 样点的样点，再把 `x + 高通(回声)·fb` 写回去（反馈因此只留在这条线上）。
    fn process(&mut self, x: f64, delay: f64, fb: f64, hp: &mut Biquad) -> f64 {
        let y = self.read(delay);
        let fed = hp.process(y);
        self.write(x + fed * fb);
        y
    }
}

/// 左右各一套分频器。
#[derive(Clone, Copy, Debug)]
struct Splitter {
    low: LinkwitzRiley,
    high: LinkwitzRiley,
}

impl Splitter {
    fn new(rate: f64, fc: f64) -> Self {
        Self { low: LinkwitzRiley::lowpass(rate, fc), high: LinkwitzRiley::highpass(rate, fc) }
    }

    fn split(&mut self, x: f64) -> (f64, f64) {
        (self.low.process(x), self.high.process(x))
    }

    fn retune(&mut self, rate: f64, fc: f64) {
        let fresh = Self::new(rate, fc);
        self.low.copy_coeffs(&fresh.low);
        self.high.copy_coeffs(&fresh.high);
    }

    fn reset(&mut self) {
        self.low.reset();
        self.high.reset();
    }
}

/// 等功率声像的一对增益（左, 右）：p = 0 时两边都是 1（单声道不丢电平），
/// p = +1 时全在右（0, √2），p = -1 时全在左（√2, 0）。
fn pan_gain(p: f64) -> (f64, f64) {
    let p = p.clamp(-1.0, 1.0);
    ((1.0 - p).sqrt(), (1.0 + p).sqrt())
}

/// 本次采样的两只频段声像（-1 = 左，0 = 中，+1 = 右）。
///
/// * Flat：不展开；
/// * Rise：低段偏左、高段偏右（频段越高越靠右）；
/// * Fall：反过来；
/// * Wave：整体慢慢左右摆（autopan）；
/// * Rnd：固定的不对称宽声场。
fn pan_for(shape: i32, morph: f64, phase: &mut f64, rate: f64) -> (f64, f64) {
    let width = 0.85 * morph.clamp(0.0, 1.0);
    let (low, high) = match shape {
        0 => (0.0, 0.0),
        1 => (-width, width),
        2 => (width, -width),
        3 => {
            *phase += 2.0 * PI * 0.12 / rate;
            if *phase >= 2.0 * PI {
                *phase -= 2.0 * PI;
            }
            let p = (*phase).sin() * width;
            (p, p)
        }
        _ => (-0.55 * width, 0.85 * width),
    };
    (low.clamp(-1.0, 1.0), high.clamp(-1.0, 1.0))
}

/// 分频延迟：LR4 分频 → 低 / 高两段各自延迟 → 声像展开 → 与直通段相加 → 与干声按 DRY / WET 混合。
pub struct BandDelay {
    rate: f64,
    /// 当前的分频点（Hz）与反馈高通（Hz）。
    split: f64,
    low_cut: f64,
    /// 低段 / 高段延迟（样点）、反馈（0..0.9）、干湿比（0..1）、干声增益（0..1）、MORPH（0..1）。
    /// 全部逐样本平滑。
    delay_low: Smoothed,
    delay_high: Smoothed,
    feedback: Smoothed,
    mix: Smoothed,
    dry: Smoothed,
    morph: Smoothed,
    /// 左、右声道的分频器。
    splitter: [Splitter; 2],
    /// `lines[声道][频段]`：0 = 低频，1 = 高频。
    lines: [[Line; 2]; 2],
    /// `cut[声道][频段]`：反馈回路里的高通状态。
    cut: [[Biquad; 2]; 2],
    /// Wave 声像的相位（0..2π）。
    pan_phase: f64,
}

impl BandDelay {
    pub fn new(rate: f64) -> Self {
        let rate = sanitize_rate(rate);
        let (lo, hi) = split_range(rate);
        let split = DEFAULT_SPLIT.clamp(lo, hi);
        let (cut_lo, cut_hi) = low_cut_range(rate);
        let low_cut = DEFAULT_LOW_CUT.clamp(cut_lo, cut_hi);
        Self {
            rate,
            split,
            low_cut,
            delay_low: Smoothed::new(rate),
            delay_high: Smoothed::new(rate),
            feedback: Smoothed::new(rate),
            mix: Smoothed::new(rate),
            dry: Smoothed::new(rate),
            morph: Smoothed::new(rate),
            splitter: [Splitter::new(rate, split); 2],
            lines: std::array::from_fn(|_| std::array::from_fn(|_| Line::new(rate))),
            cut: std::array::from_fn(|_| std::array::from_fn(|_| Biquad::design(rate, low_cut, false))),
            pan_phase: 0.0,
        }
    }

    /// 新的采样率：分频系数与延迟线按新采样率重建（换采样率时本来也没有可延续的状态）。
    pub fn set_sample_rate(&mut self, rate: f64) {
        let rate = sanitize_rate(rate);
        if (rate - self.rate).abs() < 0.5 {
            return;
        }
        self.rate = rate;
        let (lo, hi) = split_range(rate);
        self.split = self.split.clamp(lo, hi);
        let (cut_lo, cut_hi) = low_cut_range(rate);
        self.low_cut = self.low_cut.clamp(cut_lo, cut_hi);
        for ch in 0..2 {
            self.splitter[ch] = Splitter::new(rate, self.split);
            self.lines[ch][0] = Line::new(rate);
            self.lines[ch][1] = Line::new(rate);
            self.cut[ch][0] = Biquad::design(rate, self.low_cut, false);
            self.cut[ch][1] = Biquad::design(rate, self.low_cut, false);
        }
        self.delay_low.set_rate(rate);
        self.delay_high.set_rate(rate);
        self.feedback.set_rate(rate);
        self.mix.set_rate(rate);
        self.dry.set_rate(rate);
        self.morph.set_rate(rate);
        self.reset();
    }

    /// 忘掉滤波器与延迟线里的残留（一首歌从头开始的时候）。
    pub fn reset(&mut self) {
        for ch in 0..2 {
            self.splitter[ch].reset();
            self.lines[ch][0].reset();
            self.lines[ch][1].reset();
            self.cut[ch][0].reset();
            self.cut[ch][1].reset();
        }
        self.delay_low.restart();
        self.delay_high.restart();
        self.feedback.restart();
        self.mix.restart();
        self.dry.restart();
        self.morph.restart();
        self.pan_phase = 0.0;
    }

    /// 换分频点：只换系数，留着滤波器状态。
    fn retune(&mut self, split_hz: f64) {
        let (lo, hi) = split_range(self.rate);
        let split = if split_hz.is_finite() { split_hz.clamp(lo, hi) } else { self.split };
        if (split - self.split).abs() <= 0.01 {
            return;
        }
        self.split = split;
        for ch in 0..2 {
            self.splitter[ch].retune(self.rate, split);
        }
    }

    /// 换反馈高通：只换系数，留着滤波器状态。
    fn retune_cut(&mut self, cut_hz: f64) {
        let (lo, hi) = low_cut_range(self.rate);
        let cut = if cut_hz.is_finite() { cut_hz.clamp(lo, hi) } else { self.low_cut };
        if (cut - self.low_cut).abs() <= 0.01 {
            return;
        }
        self.low_cut = cut;
        let fresh = Biquad::design(self.rate, cut, false);
        for ch in 0..2 {
            self.cut[ch][0].copy_coeffs(&fresh);
            self.cut[ch][1].copy_coeffs(&fresh);
        }
    }

    /// 处理一块立体声。参数：延迟（ms）、反馈（%）、分频点（Hz）、频段（0 = Low、1 = High、
    /// 2 = Both）、湿声比例（%）、干声增益（%）、时间平滑（%）、MORPH（%）、反馈高通（Hz）、
    /// SHAPE（0..4）。两个声道长度不同时只处理较短的那个长度。
    #[allow(clippy::too_many_arguments)]
    pub fn process(
        &mut self,
        left: &mut [f32],
        right: &mut [f32],
        time_ms: f64,
        feedback_pct: f64,
        split_hz: f64,
        band: i32,
        mix_pct: f64,
        dry_pct: f64,
        smooth_pct: f64,
        morph_pct: f64,
        low_cut_hz: f64,
        shape: i32,
    ) {
        let n = left.len().min(right.len());
        if n == 0 {
            return;
        }
        self.retune(split_hz);
        self.retune_cut(low_cut_hz);

        let time = if time_ms.is_finite() { time_ms.clamp(MIN_TIME_MS, MAX_TIME_MS) } else { 300.0 };
        let morph = if morph_pct.is_finite() { (morph_pct * 0.01).clamp(0.0, 1.0) } else { 0.0 };
        let max = self.lines[0][0].max_delay();
        self.delay_low.set_target((time * 0.001 * self.rate).clamp(1.0, max));
        // 高段最多是低段的 2×；MORPH = 0 时两段一样长。
        self.delay_high.set_target((time * (1.0 + morph) * 0.001 * self.rate).clamp(1.0, max));
        let smooth = if smooth_pct.is_finite() { smooth_pct.clamp(0.0, 100.0) } else { 20.0 };
        let smooth_ms = MIN_SMOOTH_MS + smooth * 0.01 * (MAX_SMOOTH_MS - MIN_SMOOTH_MS);
        self.delay_low.set_time_constant(self.rate, smooth_ms);
        self.delay_high.set_time_constant(self.rate, smooth_ms);

        let fb = if feedback_pct.is_finite() { (feedback_pct * 0.01).clamp(0.0, 0.9) } else { 0.0 };
        self.feedback.set_target(fb);
        let wet = if mix_pct.is_finite() { (mix_pct * 0.01).clamp(0.0, 1.0) } else { 0.0 };
        self.mix.set_target(wet);
        let dry = if dry_pct.is_finite() { (dry_pct * 0.01).clamp(0.0, 1.0) } else { 1.0 };
        self.dry.set_target(dry);
        self.morph.set_target(morph);

        let band = band.clamp(0, 2);
        let low_on = band == 0 || band == 2;
        let high_on = band == 1 || band == 2;
        let shape = shape.clamp(0, 4);
        let rate = self.rate;

        for i in 0..n {
            // 平滑值每样点推进一步，两个声道共用。
            let d_low = self.delay_low.next();
            let d_high = self.delay_high.next();
            let fb = self.feedback.next();
            let mix = self.mix.next();
            let dry = self.dry.next();
            let morph = self.morph.next();
            let phase = &mut self.pan_phase;
            let (pan_low, pan_high) = pan_for(shape, morph, phase, rate);
            let (low_l, low_r) = pan_gain(pan_low);
            let (high_l, high_r) = pan_gain(pan_high);

            for ch in 0..2 {
                let x = (if ch == 0 { left[i] } else { right[i] }) as f64;
                let (low, high) = self.splitter[ch].split(x);
                // 两条线都照常走，切换频段时听到的是最近的信号；反馈先过 LOW CUT 高通。
                let echo_low = {
                    let line = &mut self.lines[ch][0];
                    let hp = &mut self.cut[ch][0];
                    line.process(low, d_low, fb, hp)
                };
                let echo_high = {
                    let line = &mut self.lines[ch][1];
                    let hp = &mut self.cut[ch][1];
                    line.process(high, d_high, fb, hp)
                };
                // 直通没选中的那一段 + 延迟后的选中那一段；只给延迟的那一段做声像展开。
                let (low_gain, high_gain) = if ch == 0 { (low_l, high_l) } else { (low_r, high_r) };
                let low_out = if low_on { echo_low * low_gain } else { low };
                let high_out = if high_on { echo_high * high_gain } else { high };
                let mixed = x * dry * (1.0 - mix) + (low_out + high_out) * mix;
                if ch == 0 {
                    left[i] = mixed as f32;
                } else {
                    right[i] = mixed as f32;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 测试用的采样率与每次跑的长度（1 s）。
    const RATE: f64 = 48_000.0;
    const FRAMES: usize = 48_000;

    /// 单频正弦。
    fn sine(hz: f64, frames: usize) -> Vec<f32> {
        (0..frames).map(|i| (2.0 * PI * hz * i as f64 / RATE).sin() as f32).collect()
    }

    fn rms(x: &[f32]) -> f64 {
        if x.is_empty() {
            return 0.0;
        }
        (x.iter().map(|v| (*v as f64) * (*v as f64)).sum::<f64>() / x.len() as f64).sqrt()
    }

    /// 把输入跑一遍这只延迟，返回左声道输出；Mix 固定全湿，SHAPE = FLAT、MORPH = 0，
    /// 排除声像与高段拉伸，只测分频 / 延迟 / 反馈。
    fn run(input: &[f32], time: f64, feedback: f64, split: f64, band: i32) -> Vec<f32> {
        let mut left = input.to_vec();
        let mut right = input.to_vec();
        let mut bd = BandDelay::new(RATE);
        bd.process(&mut left, &mut right, time, feedback, split, band, 100.0, 100.0, 20.0, 0.0, 20.0, 0);
        left
    }

    /// 时间窗 `t0..t1`（秒）里的那一部分。
    fn window(x: &[f32], t0: f64, t1: f64) -> &[f32] {
        let a = ((t0 * RATE) as usize).min(x.len());
        let b = ((t1 * RATE) as usize).min(x.len());
        if a >= b { &x[a..a] } else { &x[a..b] }
    }

    /// Mix = 0% 原样输出干声（一分不差，连滤波器的直通都不掺）。
    #[test]
    fn mix_zero_is_dry() {
        let input = sine(1000.0, 2048);
        let mut left = input.clone();
        let mut right = input.clone();
        let mut bd = BandDelay::new(RATE);
        bd.process(&mut left, &mut right, 300.0, 35.0, 800.0, 2, 0.0, 100.0, 20.0, 0.0, 20.0, 0);
        assert_eq!(left, input);
        assert_eq!(right, input);
    }

    /// DRY = 0% 且 Mix = 0% 时一点信号都不剩。
    #[test]
    fn dry_zero_mutes_the_direct_path() {
        let input = sine(1000.0, 2048);
        let mut left = input.clone();
        let mut right = input.clone();
        let mut bd = BandDelay::new(RATE);
        bd.process(&mut left, &mut right, 300.0, 0.0, 800.0, 0, 0.0, 0.0, 20.0, 0.0, 20.0, 0);
        assert!(left.iter().all(|v| *v == 0.0));
        assert!(right.iter().all(|v| *v == 0.0));
    }

    /// Low 模式：100 Hz 被延迟 300 ms（前 250 ms 是空的，之后回声回来），8 kHz 直通（一开始就满幅）。
    #[test]
    fn low_mode_delays_the_low_band_and_passes_the_high_band() {
        let low = run(&sine(100.0, FRAMES), 300.0, 0.0, 800.0, 0);
        let early = rms(window(&low, 0.05, 0.25));
        let echo = rms(window(&low, 0.32, 0.42));
        assert!(early < 0.02, "Low 模式下 100 Hz 的直达声不该出现（RMS {early:.4}）");
        assert!(echo > 0.3, "300 ms 后低频回声应该回来（RMS {echo:.4}）");

        let high = run(&sine(8000.0, FRAMES), 300.0, 0.0, 800.0, 0);
        let through = rms(window(&high, 0.05, 0.25));
        assert!(through > 0.5, "未选中的高频段应该直通（RMS {through:.4}）");
        // 回声里没有高频：延迟 300 ms 之后的窗口仍然只有直通的那一份，不会突然多出一大块。
        let late = rms(window(&high, 0.32, 0.42));
        assert!((late - through).abs() < 0.1, "高频不该被延迟（{through:.4} → {late:.4}）");
    }

    /// 反馈 50%：每过一圈回声掉一半。
    #[test]
    fn feedback_decays_one_echo_at_a_time() {
        // 100 Hz 的 50 ms 短音，之后是静音。
        let mut input = sine(100.0, FRAMES);
        let cut = (0.05 * RATE) as usize;
        for s in &mut input[cut..] {
            *s = 0.0;
        }
        let out = run(&input, 100.0, 50.0, 800.0, 0);
        let e1 = rms(window(&out, 0.105, 0.145));
        let e2 = rms(window(&out, 0.205, 0.245));
        let e3 = rms(window(&out, 0.305, 0.345));
        assert!(e1 > 0.1, "第一声回声太小（RMS {e1:.4}）");
        assert!(e2 < e1 && e3 < e2, "回声没有衰减：{e1:.4} / {e2:.4} / {e3:.4}");
        let ratio = e2 / e1;
        assert!((0.4..=0.6).contains(&ratio), "反馈 50% 的衰减比量到 {ratio:.3}");
    }

    /// MORPH 把高段的回声推迟到低段的 2×：300 ms 处没有高段回声，600 ms 处才回来。
    #[test]
    fn morph_stretches_the_high_band() {
        let input = sine(8000.0, FRAMES);
        let mut left = input.clone();
        let mut right = input.clone();
        let mut bd = BandDelay::new(RATE);
        // Band = High：只延迟高段，低段直通；8 kHz 几乎全在高段里。
        bd.process(&mut left, &mut right, 300.0, 0.0, 800.0, 1, 100.0, 100.0, 20.0, 100.0, 20.0, 0);
        let at300 = rms(window(&left, 0.29, 0.31));
        let at600 = rms(window(&left, 0.605, 0.645));
        assert!(at300 < 0.02, "300 ms 处不该有高段回声（RMS {at300:.4}）");
        assert!(at600 > 0.3, "600 ms 处应出现被 MORPH 拉长的高段回声（RMS {at600:.4}）");
    }
}
