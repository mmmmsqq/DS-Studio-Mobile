//! DS Ozone 10 的 DSP：母带链（8 段 EQ → 多段动态 → 声场 → 限幅 → 抖动）。
//!
//! 信号链，每个采样一遍：
//!
//! 1. 输入增益（master gain，标题带左边那颗旋钮）；
//! 2. **8 段 EQ**：B1 是 60 Hz 的低架 + 24 dB/oct 的高通（高通频点来自 `hp`），B2..B7 是固定频点的峰值或架式滤波
//!    （`type` 切 Bell / Shelf，`q` 是共用的 Q），B8 是 12 kHz 的高架。`mode` 决定 EQ 作用在 L/R 还是 M/S：
//!    `Stereo` 两边都过，`Mid` 只过中置，`Side` 只过边声道。`phase` 打开「Analog」时再串三级全通（幅频不变，
//!    只改相位）；
//! 3. **三段动态**：LR4 分频（250 Hz / 3 kHz，低/中/高，两段加起来幅频平），每段各自联动立体声的峰值包络压
//!    缩（阈值 / 比率 / attack / release 共用，软拐点 6 dB），再把三段按各自的增益相加；
//! 4. **声场**：M/S 的边声道乘 `width`（0 = 单声道，100% = 原样，200% = 加宽）；
//! 5. **Maximizer**：按 `mthr` 推（阈值越低推得越多），2 ms 前视的峰值限幅把电平压在 `ceiling` 上（前视让增益
//!    在峰值到达输出之前就降下来，峰值不会被削掉，听感是「响而干净」），放开 120 ms；再乘 `makeup`；
//! 6. **干湿 / Δ 监听 / 旁路**：干声走同一段前视延迟，所以 50% 混合不会梳状滤波；`delta` 打开时输出「处理 −
//!    干声」（听处理到底加了什么）；`bypass` 是完全干声直通；
//! 7. **抖动**：`dither` 打开时加 ~-92 dBFS 的 TPDF 噪声；最后乘 `output`。
//!
//! 另外每块算一次仪表：输入 / 输出峰值、动态的增益衰减（总 + 三段）、以及 K 加权瞬时响度（Peak / LUFS 那两行
//! 读数）。响度借 `Meters::set_bands` 的第一、二格送回编辑器（见 [`crate::DsOzone10Sound::process`]）。

use ds_kit::SILENT;

/// 8 段 EQ 的固定频点（Hz）。B1 到 B8，与界面上的频段条一一对应。
pub const BAND_HZ: [f64; 8] = [60.0, 150.0, 400.0, 1000.0, 2500.0, 5000.0, 8000.0, 12000.0];

/// 多段动态的分频点：低/中 250 Hz，中/高 3 kHz。
const XO_LOW: f64 = 250.0;
const XO_HIGH: f64 = 3000.0;

/// maximizer 的前视与放开（毫秒）。参数表里没有单独的前视 / 放开旋钮，按 Ozone 的默认手感固定。
const LOOKAHEAD_MS: f64 = 2.0;
const LIMIT_RELEASE_MS: f64 = 120.0;

/// 抖动的幅度（dBFS）：约一个 16 bit LSB 的 TPDF。
const DITHER_DB: f64 = -92.0;

/// 「Analog」相位用的三级全通（Hz）。
const PHASE_AP: [f64; 3] = [160.0, 900.0, 4000.0];

/// 每个声道的 EQ 滤波器个数：两级高通 + B1 低架 + B2..B7 + B8 高架。
const EQN: usize = 10;

fn clampf(x: f64, lo: f64, hi: f64) -> f64 {
    if x.is_finite() { x.clamp(lo, hi) } else { lo }
}

fn lin(db: f64) -> f64 {
    10f64.powf(db / 20.0)
}

fn to_db(x: f64) -> f64 {
    if x > 1e-9 { 20.0 * x.log10() } else { -120.0 }
}

/// RBJ cookbook 的双二阶（Direct Form II transposed）。
#[derive(Clone, Copy, Debug, Default)]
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
    fn norm(b0: f64, b1: f64, b2: f64, a0: f64, a1: f64, a2: f64) -> Self {
        Self { b0: b0 / a0, b1: b1 / a0, b2: b2 / a0, a1: a1 / a0, a2: a2 / a0, z1: 0.0, z2: 0.0 }
    }
    fn lowpass(sr: f64, f: f64, q: f64) -> Self {
        let w = std::f64::consts::TAU * clampf(f, 10.0, sr * 0.49) / sr;
        let (co, si) = (w.cos(), w.sin());
        let al = si / (2.0 * q.max(0.001));
        Self::norm((1.0 - co) / 2.0, 1.0 - co, (1.0 - co) / 2.0, 1.0 + al, -2.0 * co, 1.0 - al)
    }
    fn highpass(sr: f64, f: f64, q: f64) -> Self {
        let w = std::f64::consts::TAU * clampf(f, 10.0, sr * 0.49) / sr;
        let (co, si) = (w.cos(), w.sin());
        let al = si / (2.0 * q.max(0.001));
        Self::norm((1.0 + co) / 2.0, -(1.0 + co), (1.0 + co) / 2.0, 1.0 + al, -2.0 * co, 1.0 - al)
    }
    fn peaking(sr: f64, f: f64, q: f64, gain_db: f64) -> Self {
        let w = std::f64::consts::TAU * clampf(f, 10.0, sr * 0.49) / sr;
        let (co, si) = (w.cos(), w.sin());
        let al = si / (2.0 * q.max(0.001));
        let a = 10f64.powf(gain_db / 40.0);
        Self::norm(1.0 + al * a, -2.0 * co, 1.0 - al * a, 1.0 + al / a, -2.0 * co, 1.0 - al / a)
    }
    fn lowshelf(sr: f64, f: f64, gain_db: f64) -> Self {
        let w = std::f64::consts::TAU * clampf(f, 10.0, sr * 0.49) / sr;
        let (co, si) = (w.cos(), w.sin());
        let a = 10f64.powf(gain_db / 40.0);
        let sa = 2.0 * a.sqrt() * si / 2.0 * 2.0f64.sqrt();
        Self::norm(
            a * ((a + 1.0) - (a - 1.0) * co + sa),
            2.0 * a * ((a - 1.0) - (a + 1.0) * co),
            a * ((a + 1.0) - (a - 1.0) * co - sa),
            (a + 1.0) + (a - 1.0) * co + sa,
            -2.0 * ((a - 1.0) + (a + 1.0) * co),
            (a + 1.0) + (a - 1.0) * co - sa,
        )
    }
    fn highshelf(sr: f64, f: f64, gain_db: f64) -> Self {
        let w = std::f64::consts::TAU * clampf(f, 10.0, sr * 0.49) / sr;
        let (co, si) = (w.cos(), w.sin());
        let a = 10f64.powf(gain_db / 40.0);
        let sa = 2.0 * a.sqrt() * si / 2.0 * 2.0f64.sqrt();
        Self::norm(
            a * ((a + 1.0) + (a - 1.0) * co + sa),
            -2.0 * a * ((a - 1.0) + (a + 1.0) * co),
            a * ((a + 1.0) + (a - 1.0) * co - sa),
            (a + 1.0) - (a - 1.0) * co + sa,
            2.0 * ((a - 1.0) - (a + 1.0) * co),
            (a + 1.0) - (a - 1.0) * co - sa,
        )
    }
    fn allpass(sr: f64, f: f64, q: f64) -> Self {
        let w = std::f64::consts::TAU * clampf(f, 10.0, sr * 0.49) / sr;
        let (co, si) = (w.cos(), w.sin());
        let al = si / (2.0 * q.max(0.001));
        Self::norm(1.0 - al, -2.0 * co, 1.0 + al, 1.0 + al, -2.0 * co, 1.0 - al)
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
    /// 只换系数、保留滤波状态（改参数时不会「咔」一下）。
    fn retune(&mut self, o: &Biquad) {
        self.b0 = o.b0;
        self.b1 = o.b1;
        self.b2 = o.b2;
        self.a1 = o.a1;
        self.a2 = o.a2;
    }
    fn mag(&self, sr: f64, f: f64) -> f64 {
        let w = std::f64::consts::TAU * clampf(f, 1.0, sr * 0.495) / sr;
        let (c1, s1) = (w.cos(), w.sin());
        let (c2, s2) = ((2.0 * w).cos(), (2.0 * w).sin());
        let nr = self.b0 + self.b1 * c1 + self.b2 * c2;
        let ni = -(self.b1 * s1 + self.b2 * s2);
        let dr = 1.0 + self.a1 * c1 + self.a2 * c2;
        let di = -(self.a1 * s1 + self.a2 * s2);
        ((nr * nr + ni * ni) / (dr * dr + di * di).max(1e-30)).sqrt()
    }
}

/// 峰值包络压缩器（软拐点 6 dB）。
#[derive(Clone, Copy, Debug)]
struct Comp {
    env: f64,
    atk: f64,
    rel: f64,
}

impl Comp {
    fn new() -> Self {
        Self { env: 0.0, atk: 0.0, rel: 0.0 }
    }
    fn times(&mut self, sr: f64, atk_ms: f64, rel_ms: f64) {
        self.atk = (-1.0 / (atk_ms.max(0.1) * 0.001 * sr).max(1.0)).exp();
        self.rel = (-1.0 / (rel_ms.max(0.1) * 0.001 * sr).max(1.0)).exp();
    }
    /// 返回这一采样的线性增益。
    fn gain(&mut self, x: f64, thresh_db: f64, ratio: f64, knee: f64) -> f64 {
        let level = x.abs();
        let coef = if level > self.env { self.atk } else { self.rel };
        self.env = level + (self.env - level) * coef;
        let db = to_db(self.env);
        let over = db - thresh_db;
        let k = knee.max(0.0);
        let r = ratio.max(1.0);
        let gr = if k > 0.0 && over.abs() * 2.0 <= k {
            (1.0 / r - 1.0) * over * over / (2.0 * k)
        } else if over > k / 2.0 {
            (1.0 / r - 1.0) * over
        } else {
            0.0
        };
        10f64.powf(gr / 20.0)
    }
    fn reset(&mut self) {
        self.env = 0.0;
    }
}

/// 一套参数（整数设置换算好之后的样子），`Copy`：音频线程每块换一份。
#[derive(Clone, Copy, Debug)]
pub struct Params {
    pub hp_hz: f64,
    /// B1..B8 的增益（dB）。
    pub gains: [f64; 8],
    /// 共用 Q（B2..B7 用；峰值 / 架式都一样）。
    pub q: f64,
    /// TYPE：false = Bell，true = Shelf。
    pub shelf: bool,
    pub thresh_db: f64,
    pub ratio: f64,
    pub atk_ms: f64,
    pub rel_ms: f64,
    /// 声场宽度，0..2（0 = 单声道，1 = 原样，2 = 两倍）。
    pub width: f64,
    pub ceiling_db: f64,
    pub mthr_db: f64,
    pub dither: bool,
    pub mix: f64,
    pub out_db: f64,
    pub makeup_db: f64,
    pub gain_db: f64,
    /// PHASE：false = Minimum，true = Analog（三级全通）。
    pub analog: bool,
    /// MODE：0 = Stereo，1 = Mid，2 = Side。
    pub mode: u8,
    pub gmatch: bool,
    pub delta: bool,
    pub bypass: bool,
}

impl Default for Params {
    fn default() -> Self {
        Self {
            hp_hz: 60.0,
            gains: [0.0; 8],
            q: 1.0,
            shelf: false,
            thresh_db: -12.0,
            ratio: 3.0,
            atk_ms: 20.0,
            rel_ms: 200.0,
            width: 1.0,
            ceiling_db: -1.0,
            mthr_db: -3.0,
            dither: false,
            mix: 1.0,
            out_db: 0.0,
            makeup_db: 0.0,
            gain_db: 0.0,
            analog: false,
            mode: 0,
            gmatch: false,
            delta: false,
            bypass: false,
        }
    }
}

/// 8 段 EQ 的滤波器配方：两级高通、B1 低架、B2..B7（峰值或架式）、B8 高架。
fn eq_filters(p: &Params, sr: f64) -> [Biquad; EQN] {
    let q = clampf(p.q, 0.2, 20.0);
    let mut f = [Biquad::default(); EQN];
    // 0、1：两级高通，合起来 24 dB/oct（截图上 B1 是 High Pass）。
    f[0] = Biquad::highpass(sr, p.hp_hz, 0.7071);
    f[1] = Biquad::highpass(sr, p.hp_hz, 0.7071);
    // 2：B1 的低架，gain = B1 的增益（B1 的高通与它串起来就是截图那条低频爬升）。
    f[2] = Biquad::lowshelf(sr, BAND_HZ[0], p.gains[0]);
    // 3..8：B2..B7。
    for k in 1..7 {
        let hz = BAND_HZ[k];
        let g = p.gains[k];
        f[k + 2] = if p.shelf && (k == 1 || k == 2) {
            Biquad::lowshelf(sr, hz, g)
        } else if p.shelf && (k == 5 || k == 6) {
            Biquad::highshelf(sr, hz, g)
        } else {
            Biquad::peaking(sr, hz, q, g)
        };
    }
    // 9：B8 高架。
    f[9] = Biquad::highshelf(sr, BAND_HZ[7], p.gains[7]);
    f
}

/// 画曲线用：8 段 EQ（含高通与「Analog」全通）在 `f` 处的幅度（dB），按 48 kHz 算，只用来画图。
pub fn curve_db(p: &Params, f: f64) -> f64 {
    let sr = 48000.0;
    let filters = eq_filters(p, sr);
    let mut m = 1.0;
    for flt in filters {
        m *= flt.mag(sr, f);
    }
    if p.analog {
        for hz in PHASE_AP {
            m *= Biquad::allpass(sr, hz, 0.6).mag(sr, f);
        }
    }
    20.0 * m.max(1e-12).log10()
}

/// 一块处理完的仪表读数（音频线程算好，交编辑器）。
#[derive(Clone, Copy, Debug, Default)]
pub struct Report {
    /// 动态的总增益衰减（dB，正数）。
    pub gr: f64,
    /// 输入峰值（dBFS）。
    pub peak_in: f64,
    /// 输出峰值（dBFS）。
    pub peak_out: f64,
    /// 三段的增益衰减（dB，正数）。
    pub band_gr: [f64; 3],
    /// 输入 / 输出的 K 加权瞬时响度（LUFS）。
    pub lufs_in: f64,
    pub lufs_out: f64,
}

/// 整条母带链。
pub struct Ozone {
    sr: f64,
    p: Params,
    eq: [[Biquad; EQN]; 2],
    xo_low: [[Biquad; 2]; 2],
    xo_mid_hp: [[Biquad; 2]; 2],
    xo_mid_lp: [[Biquad; 2]; 2],
    xo_high: [[Biquad; 2]; 2],
    comp: [Comp; 3],
    ap: [[Biquad; 3]; 2],
    /// K 加权（高架 + 高通），输入、输出各一套，两个声道。
    k_in: [[Biquad; 2]; 2],
    k_out: [[Biquad; 2]; 2],
    /// 前视的采样数（>= 1）。
    la: usize,
    /// 前视延迟：处理过的（推过之后）左右声道。
    wet_l: Vec<f64>,
    wet_r: Vec<f64>,
    /// 与前视同样长度的干声延迟（干湿 / Δ 对齐用）。
    dry_l: Vec<f64>,
    dry_r: Vec<f64>,
    /// 增益的历史（与前视同样长度），读到的是 `la` 个采样之前的限幅增益。
    gain_hist: Vec<f64>,
    wa: usize,
    peak_env: f64,
    lim_gain: f64,
    rel_a: f64,
    peak_rel: f64,
    rng: u64,
    /// 响度的均方平滑（400 ms 瞬时）。
    ms_in: f64,
    ms_out: f64,
    ms_a: f64,
    gmatch: f64,
}

impl Ozone {
    pub fn new(sr: f64) -> Self {
        let mut s = Self {
            sr,
            p: Params::default(),
            eq: [[Biquad::default(); EQN]; 2],
            xo_low: [[Biquad::default(); 2]; 2],
            xo_mid_hp: [[Biquad::default(); 2]; 2],
            xo_mid_lp: [[Biquad::default(); 2]; 2],
            xo_high: [[Biquad::default(); 2]; 2],
            comp: [Comp::new(), Comp::new(), Comp::new()],
            ap: [[Biquad::default(); 3]; 2],
            k_in: [[Biquad::default(); 2]; 2],
            k_out: [[Biquad::default(); 2]; 2],
            la: 1,
            wet_l: Vec::new(),
            wet_r: Vec::new(),
            dry_l: Vec::new(),
            dry_r: Vec::new(),
            gain_hist: Vec::new(),
            wa: 0,
            peak_env: 0.0,
            lim_gain: 1.0,
            rel_a: 0.5,
            peak_rel: 0.0,
            rng: 0x2545_F491_4F6C_DD1D,
            ms_in: 0.0,
            ms_out: 0.0,
            ms_a: 0.5,
            gmatch: 1.0,
        };
        s.alloc();
        s.configure();
        s
    }

    /// 前视缓冲。采样率变了要重来。
    fn alloc(&mut self) {
        let la = ((LOOKAHEAD_MS * 0.001 * self.sr).round() as usize).max(1);
        self.la = la;
        self.wet_l = vec![0.0; la];
        self.wet_r = vec![0.0; la];
        self.dry_l = vec![0.0; la];
        self.dry_r = vec![0.0; la];
        self.gain_hist = vec![1.0; la];
        self.wa = 0;
        self.rel_a = 1.0 - (-1.0 / (LIMIT_RELEASE_MS * 0.001 * self.sr).max(1.0)).exp();
        self.peak_rel = (-1.0 / (10.0 * 0.001 * self.sr).max(1.0)).exp();
        self.ms_a = 1.0 - (-1.0 / (0.4 * self.sr).max(1.0)).exp();
    }

    pub fn set_sample_rate(&mut self, sr: f64) {
        self.sr = sr.max(8000.0);
        self.alloc();
        self.configure();
        self.reset();
    }

    /// 换参数：重建系数（不重置状态，改旋钮不「咔」）。
    pub fn set(&mut self, p: Params) {
        self.p = p;
        self.configure();
    }

    fn configure(&mut self) {
        let p = self.p;
        let sr = self.sr;
        // EQ：只换系数，状态留着。
        let fresh = eq_filters(&p, sr);
        for ch in 0..2 {
            for k in 0..EQN {
                self.eq[ch][k].retune(&fresh[k]);
            }
        }
        // 分频（LR4：两级 Butterworth 叠起来）。
        for ch in 0..2 {
            self.xo_low[ch][0] = Biquad::lowpass(sr, XO_LOW, 0.7071);
            self.xo_low[ch][1] = Biquad::lowpass(sr, XO_LOW, 0.7071);
            self.xo_mid_hp[ch][0] = Biquad::highpass(sr, XO_LOW, 0.7071);
            self.xo_mid_hp[ch][1] = Biquad::highpass(sr, XO_LOW, 0.7071);
            self.xo_mid_lp[ch][0] = Biquad::lowpass(sr, XO_HIGH, 0.7071);
            self.xo_mid_lp[ch][1] = Biquad::lowpass(sr, XO_HIGH, 0.7071);
            self.xo_high[ch][0] = Biquad::highpass(sr, XO_HIGH, 0.7071);
            self.xo_high[ch][1] = Biquad::highpass(sr, XO_HIGH, 0.7071);
        }
        for c in self.comp.iter_mut() {
            c.times(sr, p.atk_ms, p.rel_ms);
        }
        for ch in 0..2 {
            for (i, hz) in PHASE_AP.iter().enumerate() {
                self.ap[ch][i] = Biquad::allpass(sr, *hz, 0.6);
            }
            // K 加权：+4 dB 高架 1681 Hz，38 Hz 高通（ITU-R BS.1770 的近似）。
            self.k_in[ch][0] = Biquad::highshelf(sr, 1681.0, 4.0);
            self.k_in[ch][1] = Biquad::highpass(sr, 38.0, 0.5);
            self.k_out[ch][0] = Biquad::highshelf(sr, 1681.0, 4.0);
            self.k_out[ch][1] = Biquad::highpass(sr, 38.0, 0.5);
        }
    }

    pub fn reset(&mut self) {
        for ch in 0..2 {
            for k in 0..EQN {
                self.eq[ch][k].reset();
            }
            for k in 0..2 {
                self.xo_low[ch][k].reset();
                self.xo_mid_hp[ch][k].reset();
                self.xo_mid_lp[ch][k].reset();
                self.xo_high[ch][k].reset();
                self.k_in[ch][k].reset();
                self.k_out[ch][k].reset();
            }
            for k in 0..3 {
                self.ap[ch][k].reset();
            }
        }
        for c in self.comp.iter_mut() {
            c.reset();
        }
        self.wet_l.iter_mut().for_each(|x| *x = 0.0);
        self.wet_r.iter_mut().for_each(|x| *x = 0.0);
        self.dry_l.iter_mut().for_each(|x| *x = 0.0);
        self.dry_r.iter_mut().for_each(|x| *x = 0.0);
        self.gain_hist.iter_mut().for_each(|x| *x = 1.0);
        self.wa = 0;
        self.peak_env = 0.0;
        self.lim_gain = 1.0;
        self.ms_in = 0.0;
        self.ms_out = 0.0;
        self.gmatch = 1.0;
    }

    /// 一个声道的 8 段 EQ（含可选的全通）。
    fn eq_channel(&mut self, ch: usize, x: f64) -> f64 {
        let mut y = x;
        for k in 0..EQN {
            y = self.eq[ch][k].process(y);
        }
        if self.p.analog {
            for k in 0..3 {
                y = self.ap[ch][k].process(y);
            }
        }
        y
    }

    /// 一个声道的 LR4 三分频，返回（低, 中, 高）。
    fn split(&mut self, ch: usize, x: f64) -> (f64, f64, f64) {
        let mut lo = x;
        for k in 0..2 {
            lo = self.xo_low[ch][k].process(lo);
        }
        let mut mid = x;
        for k in 0..2 {
            mid = self.xo_mid_hp[ch][k].process(mid);
        }
        for k in 0..2 {
            mid = self.xo_mid_lp[ch][k].process(mid);
        }
        let mut hi = x;
        for k in 0..2 {
            hi = self.xo_high[ch][k].process(hi);
        }
        (lo, mid, hi)
    }

    /// 处理一块。返回仪表读数。
    pub fn process(&mut self, left: &mut [f32], right: &mut [f32]) -> Report {
        let n = left.len().min(right.len());
        let p = self.p;
        let sr = self.sr;
        let gain = lin(p.gain_db);
        let out_db = lin(p.out_db);
        let makeup = lin(p.makeup_db);
        let drive = lin(-p.mthr_db);
        let ceil_lin = lin(p.ceiling_db).max(1e-3);
        let width = clampf(p.width, 0.0, 2.0);
        let mix = clampf(p.mix, 0.0, 1.0);
        let gm = if p.gmatch { clampf(self.gmatch, 0.25, 4.0) } else { 1.0 };
        let dith = if p.dither { lin(DITHER_DB) } else { 0.0 };
        let _ = sr;
        let _ = &self.p;
        let mut peak_in = 0.0f64;
        let mut peak_out = 0.0f64;
        let mut gr_min = 1.0f64;
        let mut band_g = [1.0f64; 3];
        let mut in_sq = 0.0f64;
        let mut out_sq = 0.0f64;
        let la = self.la;

        for i in 0..n {
            let dry_l = left[i] as f64;
            let dry_r = right[i] as f64;
            peak_in = peak_in.max(dry_l.abs()).max(dry_r.abs());
            in_sq += dry_l * dry_l + dry_r * dry_r;
            // 输入的 K 加权响度。
            let kin_l = self.k_in[0][0].process(dry_l);
            let kl = self.k_in[0][1].process(kin_l);
            let kin_r = self.k_in[1][0].process(dry_r);
            let kr = self.k_in[1][1].process(kin_r);
            self.ms_in += (kl * kl + kr * kr - self.ms_in) * self.ms_a;

            let mut l = dry_l * gain;
            let mut r = dry_r * gain;

            // ---- 8 段 EQ（Stereo / Mid / Side）----
            match p.mode {
                1 => {
                    // 只处理中置。
                    let m = 0.5 * (l + r);
                    let s = 0.5 * (l - r);
                    let m = self.eq_channel(0, m);
                    l = m + s;
                    r = m - s;
                }
                2 => {
                    // 只处理边声道。
                    let m = 0.5 * (l + r);
                    let s = 0.5 * (l - r);
                    let s = self.eq_channel(1, s);
                    l = m + s;
                    r = m - s;
                }
                _ => {
                    l = self.eq_channel(0, l);
                    r = self.eq_channel(1, r);
                }
            }

            // ---- 三段动态（联动立体声）----
            let (lo_l, md_l, hi_l) = self.split(0, l);
            let (lo_r, md_r, hi_r) = self.split(1, r);
            let g0 = self.comp[0].gain(lo_l.abs().max(lo_r.abs()), p.thresh_db, p.ratio, 6.0);
            let g1 = self.comp[1].gain(md_l.abs().max(md_r.abs()), p.thresh_db, p.ratio, 6.0);
            let g2 = self.comp[2].gain(hi_l.abs().max(hi_r.abs()), p.thresh_db, p.ratio, 6.0);
            band_g[0] = band_g[0].min(g0);
            band_g[1] = band_g[1].min(g1);
            band_g[2] = band_g[2].min(g2);
            gr_min = gr_min.min(g0).min(g1).min(g2);
            l = lo_l * g0 + md_l * g1 + hi_l * g2;
            r = lo_r * g0 + md_r * g1 + hi_r * g2;

            // ---- 声场宽度 ----
            let m = 0.5 * (l + r);
            let s = 0.5 * (l - r) * width;
            l = m + s;
            r = m - s;

            // ---- Maximizer：前视限幅 ----
            l *= drive;
            r *= drive;
            let peak = l.abs().max(r.abs());
            self.peak_env = peak.max(self.peak_env * self.peak_rel);
            let target = (ceil_lin / self.peak_env.max(1e-9)).min(1.0);
            if target < self.lim_gain {
                self.lim_gain = target;
            } else {
                self.lim_gain += (target - self.lim_gain) * self.rel_a;
            }
            let idx = self.wa;
            let wl = self.wet_l[idx];
            let wr = self.wet_r[idx];
            let g_old = self.gain_hist[idx];
            // 干声走同一段延迟：干湿 / Δ 都对得齐。
            let ad_l = self.dry_l[idx];
            let ad_r = self.dry_r[idx];
            self.wet_l[idx] = l;
            self.wet_r[idx] = r;
            self.dry_l[idx] = dry_l;
            self.dry_r[idx] = dry_r;
            self.gain_hist[idx] = self.lim_gain;
            self.wa = if idx + 1 >= la { 0 } else { idx + 1 };
            l = (wl * g_old).clamp(-ceil_lin, ceil_lin);
            r = (wr * g_old).clamp(-ceil_lin, ceil_lin);
            l *= makeup;
            r *= makeup;

            // ---- Δ 监听 / 干湿 / 旁路 ----
            if p.delta {
                l -= ad_l * makeup;
                r -= ad_r * makeup;
            }
            l = ad_l * (1.0 - mix) + l * mix;
            r = ad_r * (1.0 - mix) + r * mix;
            if p.bypass {
                l = dry_l;
                r = dry_r;
            }
            l *= out_db;
            r *= out_db;

            // ---- 增益匹配（输出响度贴回输入）----
            if p.gmatch {
                l *= gm;
                r *= gm;
            }

            // ---- 抖动 ----
            if dith > 0.0 {
                self.rng = self.rng.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                let a = ((self.rng >> 33) as f64 / (1u64 << 31) as f64) - 0.5;
                self.rng = self.rng.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                let b = ((self.rng >> 33) as f64 / (1u64 << 31) as f64) - 0.5;
                l += (a + b) * dith;
                self.rng = self.rng.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                let a = ((self.rng >> 33) as f64 / (1u64 << 31) as f64) - 0.5;
                self.rng = self.rng.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                let b = ((self.rng >> 33) as f64 / (1u64 << 31) as f64) - 0.5;
                r += (a + b) * dith;
            }

            peak_out = peak_out.max(l.abs()).max(r.abs());
            out_sq += l * l + r * r;
            left[i] = l as f32;
            right[i] = r as f32;

            // 输出的 K 加权响度。
            let kout_l = self.k_out[0][0].process(l);
            let kl = self.k_out[0][1].process(kout_l);
            let kout_r = self.k_out[1][0].process(r);
            let kr = self.k_out[1][1].process(kout_r);
            self.ms_out += (kl * kl + kr * kr - self.ms_out) * self.ms_a;
        }

        // 增益匹配：这一块结束后把比例平滑地追过去（上一块的值已经用在这块上了）。
        if p.gmatch && n > 0 {
            let nn = n as f64;
            let rin = (in_sq / nn).sqrt().max(1e-6);
            let rout = (out_sq / nn).sqrt().max(1e-6);
            let target = clampf(rin / rout, 0.25, 4.0);
            self.gmatch += (target - self.gmatch) * 0.25;
        }

        let lufs = |ms: f64| -> f64 {
            if ms > 1e-20 { (-0.691 + 10.0 * ms.log10()).max(SILENT as f64) } else { SILENT as f64 }
        };
        Report {
            gr: (-to_db(gr_min)).max(0.0),
            peak_in: if peak_in > 0.0 { to_db(peak_in) } else { SILENT as f64 },
            peak_out: if peak_out > 0.0 { to_db(peak_out) } else { SILENT as f64 },
            band_gr: [-to_db(band_g[0]), -to_db(band_g[1]), -to_db(band_g[2])].map(|x| x.max(0.0)),
            lufs_in: lufs(self.ms_in),
            lufs_out: lufs(self.ms_out),
        }
    }
}
