//! DS Tape Echo 的磁带回声 DSP：一条 2.5 秒的环形缓冲、带抖动的读指针、饱和 + 低通的反馈回路，
//! 再加上磁头间距、输入驱动、低 / 高架 EQ 与立体声宽度。
//!
//! 结构（照 EPM HNL Tape Echo 的走带顺序）：
//!
//! * 左右各一条环形缓冲，按 2.5 秒最大延迟分配；换采样率时整条重建。磁头最多把 Time 乘 3
//!   （800 ms × 3 = 2400 ms，留 100 ms 余量），所以缓冲比老版本长；
//! * 进带前先乘 Input 的 dB 增益；读位置 = Time × 磁头倍数 + wobble：
//!   `(0.6 Hz 正弦 + 一点随机游走) × Wow × 3 ms`，按样点线性插值读出；
//! * 写进缓冲的是「干声 + 反馈」，反馈 = `tanh(读回值 × (1 + 4 × Saturate))` → 一阶低通
//!   （Tone，300..12000 Hz）→ 乘 Feedback。饱和在低通前面，和录音头先推爆、放音头再抹掉一点高频一样；
//! * 读回来的湿声再走 Bass / Treble 两只一阶架式 EQ（低频 250 Hz 分频点），Bass 抬 / 砍低频、
//!   Treble 抬 / 砍高频；两只都放在反馈回路**外面**，所以拧 EQ 不会改变回声的衰减；
//! * Width 是湿声的 M/S 宽度：0 = 单声道、50 = 原样、100 = 两侧拉开一倍；
//! * Dry 关掉时只留湿声；Dry 打开时输出 = 干声 × (1 - Mix) + 湿声 × Mix，
//!   所以 Mix = 0、Dry = 开时逐样点原样直通；
//! * 内部全是 f64，进出是 f32；实时路径不分配、不 unwrap / panic，参数进 DSP 先夹回范围，
//!   采样率不是正数时退回 48 kHz。

use std::f64::consts::TAU;

/// 缓冲能存的最大延迟：2.5 秒（Time 最多 800 ms × 3 号磁头 = 2400 ms，再加 Wow 的 3 ms 也还有余量）。
const MAX_MS: f64 = 2_500.0;

/// Wow 满档时读位置的抖动幅度，毫秒。
const WOW_MS: f64 = 3.0;

/// Wow 的 LFO 频率（Hz）：慢到能听出「走带一松一紧」，又不至于变成颤音。
const LFO_HZ: f64 = 0.6;

/// 随机游走的分量上限（相对 Wow 的 0..1）：比正弦小一点，只是让晃得不那么规整。
const WALK_LIMIT: f64 = 0.3;

/// 随机游走每秒最多走多少（Wow 的 0..1 单位）。
const WALK_RATE: f64 = 0.5;

/// Bass / Treble 架式 EQ 的分频点（Hz）。
const SHELF_HZ: f64 = 250.0;

/// 采样率不是正数（或不是有限数）时的退路。
const FALLBACK_RATE: f64 = 48_000.0;

/// 采样率上限：再高也不会用到，止住一条离谱的分配。
const MAX_RATE: f64 = 768_000.0;

/// 小随机数发生器的种子：`reset` 回到它，同一段输入每次都晃得一样。
const SEED: u32 = 0x9E37_79B9;

/// 一组参数：顺序和插件设置一致（input / time / feedback / mix / saturate / bass / treble /
/// wow / tone / width / head / dry）。实时线程只读这一份，不分配。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    /// 输入增益，dB（-12..12）：推的是进带前的干声与写进缓冲的干声。
    pub input_db: f64,
    /// Time 旋钮，毫秒（50..800）：还要乘磁头倍数。
    pub time_ms: f64,
    /// 反馈量，%（0..90）。
    pub feedback: f64,
    /// 湿声量，%（0..100）：与 Dry 一起决定干湿比。
    pub mix: f64,
    /// 录音头饱和，%（0..100）。
    pub saturate: f64,
    /// 低架 EQ，dB（-12..12）。
    pub bass_db: f64,
    /// 高架 EQ，dB（-12..12）。
    pub treble_db: f64,
    /// 走带抖动，%（0..100）。
    pub wow: f64,
    /// 反馈回路低通的音色，%（0..100，越大越亮）。
    pub tone: f64,
    /// 湿声立体声宽度，%（0 = 单声道、50 = 原样、100 = 拉开一倍）。
    pub width: f64,
    /// 磁头：0 = FREE、1..3 = 1..3 号头；决定延迟是 Time 的几倍。
    pub head: i32,
    /// 干声开关：false 时只留湿声。
    pub dry: bool,
}

impl Default for Settings {
    /// 和插件设置的起始值相同。
    fn default() -> Self {
        Self {
            input_db: 0.0,
            time_ms: 125.0,
            feedback: 35.0,
            mix: 60.0,
            saturate: 30.0,
            bass_db: 0.0,
            treble_db: 0.0,
            wow: 25.0,
            tone: 55.0,
            width: 50.0,
            head: 2,
            dry: true,
        }
    }
}

/// 磁头倍数：FREE 和 1 号头都是 1×（FREE 表示不锁磁头，直接走 Time），2 号头 2×，3 号头 3×。
///
/// 面板上的毫秒读数就是 `time_ms × head_mult(head)`：Time = 125 ms 时三个头分别是
/// 125 / 250 / 375 ms，和原版 HEAD 1 / 2 / 3 的读数一致。
pub fn head_mult(head: i32) -> f64 {
    match head {
        2 => 2.0,
        3 => 3.0,
        _ => 1.0,
    }
}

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

/// 磁带式回声：两条环形缓冲、带 Wow 抖动的读指针、反馈回路里串饱和与一只低通，湿声再走架式 EQ。
#[derive(Clone, Debug)]
pub struct TapeEcho {
    rate: f64,
    /// 左 / 右环形缓冲（各 2.5 秒最大延迟 + 余量）。
    left: Vec<f64>,
    right: Vec<f64>,
    /// 当前写指针（两条缓冲共用同一个位置）。
    write: usize,
    /// Wow 的 LFO 相位（0..1）。
    phase: f64,
    /// 随机游走的当前值（`-WALK_LIMIT..WALK_LIMIT`）。
    walk: f64,
    /// 小随机数发生器的状态（xorshift32，非零）。
    rng: u32,
    /// 反馈回路里的低通，每个声道一份状态。
    tone_l: OnePole,
    tone_r: OnePole,
    /// Bass / Treble 架式 EQ 的低频分频，每个声道一份状态。
    shelf_l: OnePole,
    shelf_r: OnePole,
}

impl TapeEcho {
    /// 以 `rate` 建两条 2.5 秒的延迟线；`rate` 不是正数时用 48 kHz。
    pub fn new(rate: f64) -> Self {
        let mut e = Self {
            rate: FALLBACK_RATE,
            left: Vec::new(),
            right: Vec::new(),
            write: 0,
            phase: 0.0,
            walk: 0.0,
            rng: SEED,
            tone_l: OnePole::default(),
            tone_r: OnePole::default(),
            shelf_l: OnePole::default(),
            shelf_r: OnePole::default(),
        };
        e.set_sample_rate(rate);
        e
    }

    /// 换采样率：两条缓冲按新采样率重建（仍是 2.5 秒容量），并清空状态。
    pub fn set_sample_rate(&mut self, rate: f64) {
        self.rate = if rate.is_finite() && rate > 0.0 { rate.min(MAX_RATE) } else { FALLBACK_RATE };
        let len = (MAX_MS * 0.001 * self.rate).ceil() as usize + 4;
        self.left = vec![0.0; len];
        self.right = vec![0.0; len];
        self.reset();
    }

    /// 清空两条延迟线、滤波器与抖动状态：一首歌的开头不该带着上一首的尾巴。
    pub fn reset(&mut self) {
        self.left.fill(0.0);
        self.right.fill(0.0);
        self.write = 0;
        self.phase = 0.0;
        self.walk = 0.0;
        self.rng = SEED;
        self.tone_l.reset();
        self.tone_r.reset();
        self.shelf_l.reset();
        self.shelf_r.reset();
    }

    /// 缓冲里能读到的最大延迟（样点）。
    fn max_delay(&self) -> f64 {
        (self.left.len() as f64 - 4.0).max(1.0)
    }

    /// 下一个 0..1 的随机数（xorshift32）。
    fn rand01(&mut self) -> f64 {
        let mut x = self.rng;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.rng = x;
        // 取高 24 位：低位的随机性差一些，做抖动够用。
        (x >> 8) as f64 / 16_777_216.0
    }

    /// 从 `buf` 里读 `delay` 个样点前的值，线性插值，读在写之前。
    fn read(buf: &[f64], write: usize, delay: f64) -> f64 {
        let n = buf.len();
        let d = delay.clamp(1.0, (n as f64 - 2.0).max(1.0));
        let i = d.floor() as usize;
        let f = d - i as f64;
        let i0 = (write + n - i) % n;
        let i1 = (write + n - i - 1) % n;
        buf[i0] + (buf[i1] - buf[i0]) * f
    }

    /// 处理一块：参数见 [`Settings`]。
    ///
    /// 参数越界一律夹回：Input -12..12 dB、Time 50..800 ms、Feedback 0..90 %、Mix / Saturate /
    /// Wow / Tone / Width 0..100 %、Bass / Treble -12..12 dB、Head 0..3、Dry 0 / 1。实时路径里
    /// 没有分配，也没有会 panic 的地方。
    pub fn process(&mut self, left: &mut [f32], right: &mut [f32], s: &Settings) {
        let n = left.len().min(right.len());
        if n == 0 || self.left.len() < 4 || self.right.len() < 4 {
            return;
        }

        // 参数先夹回范围，再换算成样点 / 增益。
        let input_db = sane(s.input_db, -12.0, 12.0, 0.0);
        let time = sane(s.time_ms, 50.0, 800.0, 125.0) * head_mult(s.head);
        let feedback = sane(s.feedback, 0.0, 90.0, 35.0) / 100.0;
        let wow = sane(s.wow, 0.0, 100.0, 25.0) / 100.0;
        let saturate = sane(s.saturate, 0.0, 100.0, 30.0) / 100.0;
        let tone = sane(s.tone, 0.0, 100.0, 55.0) / 100.0;
        let mix = sane(s.mix, 0.0, 100.0, 60.0) / 100.0;
        let bass_gain = 10f64.powf(sane(s.bass_db, -12.0, 12.0, 0.0) / 20.0);
        let treble_gain = 10f64.powf(sane(s.treble_db, -12.0, 12.0, 0.0) / 20.0);
        let width = sane(s.width, 0.0, 100.0, 50.0) / 50.0;
        let in_gain = 10f64.powf(input_db / 20.0);
        // Dry 关掉时干声整段让出来；Dry 打开时还是老的线性干湿比。
        let dry_gain = if s.dry { 1.0 - mix } else { 0.0 };
        let wet_gain = mix;

        // 录音头饱和：Saturate 推的是进 tanh 之前的增益。
        let drive = 1.0 + 4.0 * saturate;
        // Tone：反馈回路低通的截止，压在奈奎斯特以下。
        let fc = (300.0 + tone * (12_000.0 - 300.0)).min(self.rate * 0.45);
        let a = (-TAU * fc / self.rate).exp();
        // Bass / Treble 的低频分频点同样压在奈奎斯特以下。
        let shelf_fc = SHELF_HZ.min(self.rate * 0.45);
        let a_shelf = (-TAU * shelf_fc / self.rate).exp();
        // 读位置：Time × 磁头倍数换成样点，Wow 换成抖动幅度（样点）。
        let base = (time * 0.001 * self.rate).clamp(1.0, self.max_delay());
        let wobble = wow * WOW_MS * 0.001 * self.rate;
        let phase_step = (LFO_HZ / self.rate).clamp(0.0, 0.5);
        let walk_step = WALK_RATE / self.rate;

        let len = self.left.len().min(self.right.len());
        for i in 0..n {
            // 输入驱动：干声先乘 Input，推录音头也推直通。
            let dry_l = left[i] as f64 * in_gain;
            let dry_r = right[i] as f64 * in_gain;

            // Wow：0.6 Hz 的正弦加一点随机游走，慢慢晃。
            self.walk = (self.walk + (self.rand01() * 2.0 - 1.0) * walk_step).clamp(-WALK_LIMIT, WALK_LIMIT);
            self.phase += phase_step;
            if self.phase >= 1.0 {
                self.phase -= 1.0;
            }
            let lfo = (TAU * self.phase).sin();
            let jitter = (lfo + self.walk).clamp(-1.5, 1.5);
            let delay = (base + jitter * wobble).clamp(1.0, self.max_delay());

            let w = self.write;
            // 先读（写之前），读回的是上一圈写进去的干声 + 反馈。
            let wet_l = Self::read(&self.left, w, delay);
            let wet_r = Self::read(&self.right, w, delay);

            // 反馈回路：tanh 饱和 → 低通 → 乘反馈量。EQ 不在这条回路里。
            let fb_l = self.tone_l.process((wet_l * drive).tanh(), a);
            let fb_r = self.tone_r.process((wet_r * drive).tanh(), a);

            // 写进缓冲：这一声的干声 + 上一圈回来的反馈。
            self.left[w] = dry_l + fb_l * feedback;
            self.right[w] = dry_r + fb_r * feedback;
            self.write = if w + 1 >= len { 0 } else { w + 1 };

            // Bass / Treble 架式 EQ：低频走一阶低通，剩下的就是高频。
            let low_l = self.shelf_l.process(wet_l, a_shelf);
            let low_r = self.shelf_r.process(wet_r, a_shelf);
            let eq_l = low_l * bass_gain + (wet_l - low_l) * treble_gain;
            let eq_r = low_r * bass_gain + (wet_r - low_r) * treble_gain;

            // 立体声宽度：M/S 里把 side 乘上 0..2 的系数。
            let mid = (eq_l + eq_r) * 0.5;
            let side = (eq_l - eq_r) * 0.5 * width;

            // 干湿混合：Mix = 0、Dry = 开时完全是干声。
            left[i] = (dry_l * dry_gain + (mid + side) * wet_gain) as f32;
            right[i] = (dry_r * dry_gain + (mid - side) * wet_gain) as f32;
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

    /// 一组左右不同相的立体声正弦（用来测宽度）。
    fn stereo_sine(n: usize) -> (Vec<f32>, Vec<f32>) {
        let l: Vec<f32> = (0..n).map(|i| (i as f32 * 0.02).sin() * 0.4).collect();
        let r: Vec<f32> = (0..n).map(|i| (i as f32 * 0.013 + 1.2).sin() * 0.3).collect();
        (l, r)
    }

    /// 绝对值超过一半的样点下标（测试里用，实时路径不碰）。
    fn hits(x: &[f32]) -> Vec<usize> {
        let mut out = Vec::new();
        for (i, &s) in x.iter().enumerate() {
            if s.abs() > 0.5 {
                out.push(i);
            }
        }
        out
    }

    /// 默认参数，按需改几项。
    fn set(input_db: f64, time_ms: f64, feedback: f64, wow: f64, saturate: f64, tone: f64, mix: f64) -> Settings {
        Settings { input_db, time_ms, feedback, wow, saturate, tone, mix, ..Settings::default() }
    }

    #[test]
    fn mix_at_zero_with_dry_on_passes_the_dry_signal() {
        let mut t = TapeEcho::new(RATE);
        let n = 4_800;
        // 一段左声道正弦、右声道斜坡：直通必须逐样点一模一样，不只是「大概像」。
        let l: Vec<f32> = (0..n).map(|i| (i as f32 * 0.01).sin() * 0.5).collect();
        let r: Vec<f32> = (0..n).map(|i| i as f32 / n as f32 - 0.5).collect();
        let (mut out_l, mut out_r) = (l.clone(), r.clone());
        // Input 0 dB、Dry 开、Mix 0：输出就是输入，别的参数都不重要。
        t.process(&mut out_l, &mut out_r, &set(0.0, 125.0, 35.0, 25.0, 30.0, 55.0, 0.0));
        assert_eq!(out_l, l);
        assert_eq!(out_r, r);
    }

    #[test]
    fn dry_off_leaves_only_the_wet_signal() {
        let mut t = TapeEcho::new(RATE);
        let n = 2_000;
        let (mut l, mut r) = impulse(n);
        // Dry 关、Mix 0：干声一点不留，缓冲里也没有东西可读，输出应当是静音。
        let s = Settings { dry: false, mix: 0.0, wow: 0.0, ..Settings::default() };
        t.process(&mut l, &mut r, &s);
        assert!(l.iter().all(|x| *x == 0.0), "Dry 关掉后干声不该漏出来");
        assert!(r.iter().all(|x| *x == 0.0));
    }

    #[test]
    fn the_echo_comes_back_through_the_selected_head_and_every_repeat_is_quieter() {
        let mut t = TapeEcho::new(RATE);
        let n = 30_000;
        let (mut l, mut r) = impulse(n);
        // 100 ms = 4800 个样点；2 号头 = 200 ms = 9600 个样点。反馈 50 %、Wow 0、饱和 0、Tone 全开。
        let s = Settings { head: 2, ..set(0.0, 100.0, 50.0, 0.0, 0.0, 100.0, 100.0) };
        t.process(&mut l, &mut r, &s);
        let (a, b, c) = (l[9_600].abs(), l[19_200].abs(), l[28_800].abs());
        assert!(a > 0.1, "第一次回声 {a} 太弱");
        assert!(b > 0.0 && b < a, "第二次回声 {b} 应比第一次 {a} 小");
        assert!(c > 0.0 && c < b, "第三次回声 {c} 应比第二次 {b} 小");
        // 全湿时干声不该留在原处。
        assert!(l[0].abs() < 1e-6 && r[0].abs() < 1e-6);
    }

    #[test]
    fn head_spacing_multiplies_the_delay() {
        for head in 1..=3 {
            let mut t = TapeEcho::new(RATE);
            let n = 8_000;
            let (mut l, mut r) = impulse(n);
            // Time 20 ms 夹到下限 50 ms = 2400 个样点；1/2/3 号头分别是 2400 / 4800 / 7200。
            let s = Settings { head, ..set(0.0, 50.0, 0.0, 0.0, 0.0, 100.0, 100.0) };
            t.process(&mut l, &mut r, &s);
            let want = 2_400 * head as usize;
            assert_eq!(hits(&l), vec![want], "{head} 号头的回声位置不对");
        }
    }

    #[test]
    fn wow_at_zero_keeps_the_delay_exactly_on_time() {
        let mut t = TapeEcho::new(RATE);
        let n = 5_000;
        // 两个冲激，隔着 2000 个样点；Time 50 ms 是 DSP 的下限 = 2400 个样点，1 号头、反馈 0。
        let mut l = vec![0.0; n];
        let mut r = vec![0.0; n];
        l[0] = 1.0;
        l[2_000] = 1.0;
        r[0] = 1.0;
        r[2_000] = 1.0;
        let s = Settings { head: 1, ..set(0.0, 50.0, 0.0, 0.0, 0.0, 100.0, 100.0) };
        t.process(&mut l, &mut r, &s);
        // 没有任何抖动：回声只出现在「冲激 + 2400」这两个样点上，一次不多一次不少。
        assert_eq!(hits(&l), vec![2_400, 4_400], "Wow = 0 时回声应正好晚 2400 个样点");
        assert_eq!(hits(&r), vec![2_400, 4_400], "右声道应与左声道一致");
        assert!((l[2_400] - 1.0).abs() < 1e-6, "回声幅度不该被改变");
    }

    #[test]
    fn width_at_zero_makes_the_wet_signal_mono() {
        let mut t = TapeEcho::new(RATE);
        let n = 4_800;
        let (l, r) = stereo_sine(n);
        let (mut out_l, mut out_r) = (l.clone(), r.clone());
        // Mix 全湿、宽度 0：左右应该完全相同（单声道）。
        let s = Settings { width: 0.0, head: 1, ..set(0.0, 50.0, 0.0, 0.0, 0.0, 100.0, 100.0) };
        t.process(&mut out_l, &mut out_r, &s);
        assert!(out_l.iter().any(|x| x.abs() > 1e-4), "宽度测试的信号不该是空的");
        for i in 0..n {
            assert!((out_l[i] - out_r[i]).abs() < 1e-6, "宽度 0 时第 {i} 个样点还不是单声道");
        }
    }

    #[test]
    fn input_gain_drives_the_dry_signal() {
        let mut t = TapeEcho::new(RATE);
        let n = 512;
        let (l, r) = stereo_sine(n);
        let (mut out_l, mut out_r) = (l.clone(), r.clone());
        // Mix 0、Dry 开、Input +6 dB ≈ ×1.995。
        let s = set(6.0, 125.0, 0.0, 0.0, 0.0, 55.0, 0.0);
        t.process(&mut out_l, &mut out_r, &s);
        for i in 0..n {
            let want = l[i] * 10f32.powf(6.0 / 20.0);
            assert!((out_l[i] - want).abs() < 1e-5, "第 {i} 个样点的输入增益不对");
        }
    }

    #[test]
    fn eq_at_zero_db_leaves_the_wet_signal_alone() {
        let mut t = TapeEcho::new(RATE);
        let n = 4_800;
        let (l, r) = stereo_sine(n);
        let (mut out_l, mut out_r) = (l.clone(), r.clone());
        // 架式 EQ 两只都在 0 dB 时，湿声应当原样通过（没有增益、没有相位差）。
        let s = Settings { bass_db: 0.0, treble_db: 0.0, head: 1, ..set(0.0, 50.0, 0.0, 0.0, 100.0, 100.0, 100.0) };
        t.process(&mut out_l, &mut out_r, &s);
        // Time 50 ms、1 号头 = 2400 个样点；全湿时第 i 个输出就是第 i - 2400 个输入。
        for i in 0..n {
            let want = if i >= 2_400 { l[i - 2_400] } else { 0.0 };
            let want_r = if i >= 2_400 { r[i - 2_400] } else { 0.0 };
            assert!((out_l[i] - want).abs() < 1e-5, "0 dB 时左声道第 {i} 个样点被改了");
            assert!((out_r[i] - want_r).abs() < 1e-5, "0 dB 时右声道第 {i} 个样点被改了");
        }
    }

    #[test]
    fn the_delay_line_survives_a_sample_rate_change() {
        let mut t = TapeEcho::new(44_100.0);
        t.set_sample_rate(96_000.0);
        let n = 5_000;
        let (mut l, mut r) = impulse(n);
        // Time 50 ms、1 号头：96 kHz 下是 4800 个样点。
        let s = Settings { head: 1, ..set(0.0, 50.0, 0.0, 0.0, 0.0, 100.0, 100.0) };
        t.process(&mut l, &mut r, &s);
        assert!(l[4_800].abs() > 0.1, "换采样率后回声位置不对");
    }
}
