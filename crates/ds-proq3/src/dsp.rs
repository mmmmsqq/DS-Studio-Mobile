//! DS Pro-Q 3 的 DSP：十二段参数均衡（九种形状、斜率级联、选中段编辑器、简化动态 EQ、M/S 位置）。
//!
//! 十二段的来源：
//! * 第 1..5 段挂在老参数上（`hp` 高通频点、`ls` 低架增益、`b1f/b1g/b1q` 与 `b2f/b2g/b2q` 两段 Bell、`hs` 高架增益），
//!   频率 / 形状固定（Low Cut、Low Shelf、Bell、Bell、High Shelf）；
//! * 第 6..12 段是新增的七段 Bell，各有自己的增益 `g6..g12`，中心频率固定（照截图的频段条：12k / 1.8k / 2.8k /
//!   5k / 8k / 12k / 18k）；
//! * **选中段**（`band`，1..12）由共享的 `freq / gain / q / shape / on / slope` 完全接管：在面板上选哪一段，下面
//!   SHAPE / PLACE / DYN / SLOPE / FREQ / GAIN / Q 改的就是哪一段（同一套参数，一次编一段）；
//! * 其余段永远用自己的基准值——所以 12 段同时发声，选中段是「可自由编形状/Q/频率」的那一格。
//!
//! 动态 EQ（`dyn_*`）只作用在选中段上：形状是 Bell / 架 / Tilt 时，按输入包络把该段增益在 `Range` 内往下压
//! （Compress / Auto Thr / Ext SC）或往上推（Expand）；`dyn_bypass` 关掉它；Dyn Off 也关掉它。
//! 这块是简化的：检测器用整块输入（或 side 信号近似外部侧链）的峰值包络，不是按频段选通的检测。
//!
//! 其它：`slope` 只对 Low Cut / High Cut 生效（6 dB/oct 一阶、12/24/48/96 dB/oct 与 Brickwall 用 Butterworth
//! 级联，阶数 2/4/8/16/32）；`place` 决定选中段在 Stereo / Mid / Side / Left / Right 上处理（整条链在 M/S 域跑）；
//! `phase` 反相；`out` 输出增益。

use std::sync::Arc;

use ds_kit::{Meters, SILENT};

/// 频段数。
pub const BANDS: usize = 12;
/// 形状数。
pub const SHAPES: usize = 9;
/// 斜率档数。
pub const SLOPES: usize = 6;
/// 动态模式的档数。
pub const DYN_MODES: usize = 5;
/// 位置档数。
pub const PLACES: usize = 5;
/// 参数总数（= 32，上限）。
pub const PARAMS: usize = 32;

// ---------------------------------------------------------------------------------------------------------------
// 参数下标：前 10 个是老参数的 id / 顺序 / 意义；新参数都排在后面。

pub const HP: usize = 0;
pub const LS: usize = 1;
pub const B1F: usize = 2;
pub const B1G: usize = 3;
pub const B1Q: usize = 4;
pub const B2F: usize = 5;
pub const B2G: usize = 6;
pub const B2Q: usize = 7;
pub const HS: usize = 8;
pub const OUT: usize = 9;
/// 选中段（1..12）。
pub const BAND: usize = 10;
/// 选中段频率（Hz）。
pub const FREQ: usize = 11;
/// 选中段增益（0.1 dB）。
pub const GAIN: usize = 12;
/// 选中段 Q（0.01）。
pub const Q: usize = 13;
/// 选中段形状（0..8）。
pub const SHAPE: usize = 14;
/// 选中段开关（0/1）。
pub const ON: usize = 15;
/// 斜率（0..5）。
pub const SLOPE: usize = 16;
/// 动态 EQ 模式（0..4）。
pub const DYN_MODE: usize = 17;
/// 动态 EQ 阈值（0.1 dB）。
pub const DYN_THRESH: usize = 18;
/// 动态 EQ 量程（0.1 dB）。
pub const DYN_RANGE: usize = 19;
/// 动态 EQ 起音（0.1 ms）。
pub const DYN_ATTACK: usize = 20;
/// 动态 EQ 释放（0.1 ms）。
pub const DYN_RELEASE: usize = 21;
/// 动态 EQ 旁路（0/1）。
pub const DYN_BYPASS: usize = 22;
/// 相位反转（0/1）。
pub const PHASE: usize = 23;
/// 选中段在声场里的位置（0..4）。
pub const PLACE: usize = 24;
/// 第 6..12 段的增益（0.1 dB），下标 25..31。
pub const G6: usize = 25;
/// 第 12 段增益（`G6..=G12` 就是第 6..12 段）。
pub const G12: usize = 31;

/// 形状名（顺序同编号）。
pub const SHAPE_NAMES: [&str; SHAPES] = ["Bell", "Low Shelf", "High Shelf", "Low Cut", "High Cut", "Notch", "Band Pass", "Tilt", "Tilt Shelf"];
/// 斜率名（顺序同编号）。
pub const SLOPE_NAMES: [&str; SLOPES] = ["6 dB/oct", "12 dB/oct", "24 dB/oct", "48 dB/oct", "96 dB/oct", "Brickwall"];
/// 动态模式名（顺序同编号）。
pub const DYN_MODE_NAMES: [&str; DYN_MODES] = ["Compress", "Expand", "Dyn Off", "Auto Thr", "Ext SC"];
/// 位置名（顺序同编号）。
pub const PLACE_NAMES: [&str; PLACES] = ["Stereo", "Mid", "Side", "Left", "Right"];

// 形状编号
pub const BELL: i32 = 0;
pub const LOW_SHELF: i32 = 1;
pub const HIGH_SHELF: i32 = 2;
pub const LOW_CUT: i32 = 3;
pub const HIGH_CUT: i32 = 4;
pub const NOTCH: i32 = 5;
pub const BAND_PASS: i32 = 6;
pub const TILT: i32 = 7;
pub const TILT_SHELF: i32 = 8;

// 动态模式编号
pub const DYN_COMPRESS: i32 = 0;
pub const DYN_EXPAND: i32 = 1;
pub const DYN_OFF: i32 = 2;
pub const DYN_AUTO: i32 = 3;
pub const DYN_EXT: i32 = 4;

// 位置编号（0 = Stereo，其余同 `PLACE_NAMES`）
pub const MID: i32 = 1;
pub const SIDE: i32 = 2;
pub const LEFT: i32 = 3;
pub const RIGHT: i32 = 4;

/// 第 2 段（Low Shelf）的固定频率（照截图的 200 Hz）。
pub const LOW_SHELF_HZ: f64 = 200.0;
/// 第 5 段（High Shelf）的固定频率（照截图的 5.5 kHz）。
pub const HIGH_SHELF_HZ: f64 = 5_500.0;
/// 第 6..12 段的固定中心频率（照截图的频段条）。
pub const EXTRA_CENTERS: [f64; 7] = [12_000.0, 1_800.0, 2_800.0, 5_000.0, 8_000.0, 12_000.0, 18_000.0];

/// 新实例的取值 = 预设 "Vocal Presence"：一打开面板就是截图那条曲线。
///
/// 顺序同 [`PARAMS`]：`hp ls b1f b1g b1q b2f b2g b2q hs out | band freq gain q shape on slope |
/// dyn_mode thresh range attack release bypass | phase place | g6..g12`。
pub const DEFAULTS: [i32; PARAMS] = [
    80, -13, 400, -18, 10, 2500, 34, 14, 40, 0, // 老参数
    1, 80, 0, 70, 3, 1, 1, // 选中段：Band 1，Low Cut 80 Hz，Q 0.70，12 dB/oct
    2, -300, 120, 11, 630, 0, // 动态 EQ：Dyn Off，-30 dB / 12 dB / 1.1 ms / 63 ms
    0, 0, // 相位正、Stereo
    16, 0, 0, 0, 0, 0, 0, // 第 6..12 段增益：Band 6（12 kHz）+1.6 dB，其余 0
];

// ---------------------------------------------------------------------------------------------------------------
// 频段配置

/// 一段实际生效的配置（基准或选中段编辑器算出来的）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BandCfg {
    pub shape: i32,
    pub freq: f64,
    pub gain_db: f64,
    pub q: f64,
    pub on: bool,
    pub place: i32,
}

impl Default for BandCfg {
    fn default() -> Self {
        Self { shape: BELL, freq: 1_000.0, gain_db: 0.0, q: 1.0, on: false, place: 0 }
    }
}

fn at(v: &[i32], k: usize, fallback: i32) -> i32 {
    v.get(k).copied().unwrap_or(fallback)
}

/// 当前选中段的下标（0..11）。
pub fn selected_band(v: &[i32]) -> usize {
    (at(v, BAND, DEFAULTS[BAND]).clamp(1, BANDS as i32) - 1) as usize
}

/// 第 `i` 段当前生效的配置：选中段由共享的 `freq / gain / q / shape / on / place` 接管，其余段用各自基准值。
pub fn band_config(v: &[i32], i: usize) -> BandCfg {
    let sel = selected_band(v);
    if i == sel {
        return BandCfg {
            shape: at(v, SHAPE, DEFAULTS[SHAPE]).clamp(0, SHAPES as i32 - 1),
            freq: at(v, FREQ, DEFAULTS[FREQ]).clamp(20, 20_000) as f64,
            gain_db: at(v, GAIN, DEFAULTS[GAIN]) as f64 / 10.0,
            q: (at(v, Q, DEFAULTS[Q]) as f64 / 100.0).clamp(0.05, 30.0),
            on: at(v, ON, DEFAULTS[ON]) != 0,
            place: at(v, PLACE, DEFAULTS[PLACE]).clamp(0, PLACES as i32 - 1),
        };
    }
    match i {
        // 第 1 段：高通（Low Cut），频点 = hp
        0 => BandCfg {
            shape: LOW_CUT,
            freq: at(v, HP, DEFAULTS[HP]).clamp(20, 2_000) as f64,
            gain_db: 0.0,
            q: 0.707,
            on: true,
            place: 0,
        },
        // 第 2 段：低架（Low Shelf），200 Hz，增益 = ls
        1 => BandCfg {
            shape: LOW_SHELF,
            freq: LOW_SHELF_HZ,
            gain_db: at(v, LS, DEFAULTS[LS]) as f64 / 10.0,
            q: 0.707,
            on: true,
            place: 0,
        },
        // 第 3 段：Bell，b1f / b1g / b1q
        2 => BandCfg {
            shape: BELL,
            freq: at(v, B1F, DEFAULTS[B1F]).clamp(60, 1_000) as f64,
            gain_db: at(v, B1G, DEFAULTS[B1G]) as f64 / 10.0,
            q: (at(v, B1Q, DEFAULTS[B1Q]) as f64 / 10.0).clamp(0.05, 30.0),
            on: true,
            place: 0,
        },
        // 第 4 段：Bell，b2f / b2g / b2q
        3 => BandCfg {
            shape: BELL,
            freq: at(v, B2F, DEFAULTS[B2F]).clamp(500, 6_000) as f64,
            gain_db: at(v, B2G, DEFAULTS[B2G]) as f64 / 10.0,
            q: (at(v, B2Q, DEFAULTS[B2Q]) as f64 / 10.0).clamp(0.05, 30.0),
            on: true,
            place: 0,
        },
        // 第 5 段：高架（High Shelf），5.5 kHz，增益 = hs
        4 => BandCfg {
            shape: HIGH_SHELF,
            freq: HIGH_SHELF_HZ,
            gain_db: at(v, HS, DEFAULTS[HS]) as f64 / 10.0,
            q: 0.707,
            on: true,
            place: 0,
        },
        // 第 6..12 段：Bell，固定中心频率 + 自己的增益
        _ => BandCfg {
            shape: BELL,
            freq: EXTRA_CENTERS[i - 5],
            gain_db: at(v, G6 + (i - 5), DEFAULTS[G6 + (i - 5)]) as f64 / 10.0,
            q: 1.0,
            on: true,
            place: 0,
        },
    }
}

/// 这一段现在有没有作用：关掉的不算；Bell / 架 / Tilt 增益为 0 不算；切类（Low/High Cut、Notch、Band Pass）算。
pub fn band_active(cfg: &BandCfg) -> bool {
    cfg.on
        && (matches!(cfg.shape, LOW_CUT | HIGH_CUT | NOTCH | BAND_PASS) || cfg.gain_db.abs() > 0.05)
}

// ---------------------------------------------------------------------------------------------------------------
// 双二阶滤波（RBJ cookbook）与滤波器组

fn clampf(x: f64, lo: f64, hi: f64) -> f64 {
    if x.is_finite() { x.clamp(lo, hi) } else { lo }
}

/// 一段滤波器链最多几节：Brickwall 是 32 阶 = 16 节。
pub const MAX_SECS: usize = 16;

/// 一个转置直接 II 型双二阶节。
#[derive(Clone, Copy, Debug, Default)]
pub struct Biquad {
    pub b0: f64,
    pub b1: f64,
    pub b2: f64,
    pub a1: f64,
    pub a2: f64,
    pub z1: f64,
    pub z2: f64,
}

impl Biquad {
    fn norm(b0: f64, b1: f64, b2: f64, a0: f64, a1: f64, a2: f64) -> Self {
        Self { b0: b0 / a0, b1: b1 / a0, b2: b2 / a0, a1: a1 / a0, a2: a2 / a0, z1: 0.0, z2: 0.0 }
    }
    /// 二阶低通（RBJ），`q` = 0.707 时是 12 dB/oct Butterworth。
    fn lowpass(sr: f64, f: f64, q: f64) -> Self {
        let w = std::f64::consts::TAU * clampf(f, 10.0, sr * 0.49) / sr;
        let (co, si) = (w.cos(), w.sin());
        let al = si / (2.0 * clampf(q, 0.001, 100.0));
        Self::norm((1.0 - co) / 2.0, 1.0 - co, (1.0 - co) / 2.0, 1.0 + al, -2.0 * co, 1.0 - al)
    }
    /// 二阶高通。
    fn highpass(sr: f64, f: f64, q: f64) -> Self {
        let w = std::f64::consts::TAU * clampf(f, 10.0, sr * 0.49) / sr;
        let (co, si) = (w.cos(), w.sin());
        let al = si / (2.0 * clampf(q, 0.001, 100.0));
        Self::norm((1.0 + co) / 2.0, -(1.0 + co), (1.0 + co) / 2.0, 1.0 + al, -2.0 * co, 1.0 - al)
    }
    /// 一阶高通（6 dB/oct）。
    fn onepole_highpass(sr: f64, f: f64) -> Self {
        let a = (-std::f64::consts::TAU * clampf(f, 10.0, sr * 0.49) / sr).exp();
        Self { b0: a, b1: -a, b2: 0.0, a1: -a, a2: 0.0, z1: 0.0, z2: 0.0 }
    }
    /// 一阶低通（6 dB/oct）。
    fn onepole_lowpass(sr: f64, f: f64) -> Self {
        let a = (-std::f64::consts::TAU * clampf(f, 10.0, sr * 0.49) / sr).exp();
        Self { b0: 1.0 - a, b1: 0.0, b2: 0.0, a1: -a, a2: 0.0, z1: 0.0, z2: 0.0 }
    }
    /// 峰值（Bell）。
    fn peaking(sr: f64, f: f64, q: f64, gain_db: f64) -> Self {
        let w = std::f64::consts::TAU * clampf(f, 10.0, sr * 0.49) / sr;
        let (co, si) = (w.cos(), w.sin());
        let al = si / (2.0 * clampf(q, 0.001, 100.0));
        let a = 10f64.powf(clampf(gain_db, -60.0, 60.0) / 40.0);
        Self::norm(1.0 + al * a, -2.0 * co, 1.0 - al * a, 1.0 + al / a, -2.0 * co, 1.0 - al / a)
    }
    /// 低架（RBJ，S = 1）。
    fn lowshelf(sr: f64, f: f64, gain_db: f64) -> Self {
        let w = std::f64::consts::TAU * clampf(f, 10.0, sr * 0.49) / sr;
        let (co, si) = (w.cos(), w.sin());
        let a = 10f64.powf(clampf(gain_db, -60.0, 60.0) / 40.0);
        let al = si / 2.0 * 2.0f64.sqrt();
        let two_sa = 2.0 * a.sqrt() * al;
        Self::norm(
            a * ((a + 1.0) - (a - 1.0) * co + two_sa),
            2.0 * a * ((a - 1.0) - (a + 1.0) * co),
            a * ((a + 1.0) - (a - 1.0) * co - two_sa),
            (a + 1.0) + (a - 1.0) * co + two_sa,
            -2.0 * ((a - 1.0) + (a + 1.0) * co),
            (a + 1.0) + (a - 1.0) * co - two_sa,
        )
    }
    /// 高架（RBJ，S = 1）。
    fn highshelf(sr: f64, f: f64, gain_db: f64) -> Self {
        let w = std::f64::consts::TAU * clampf(f, 10.0, sr * 0.49) / sr;
        let (co, si) = (w.cos(), w.sin());
        let a = 10f64.powf(clampf(gain_db, -60.0, 60.0) / 40.0);
        let al = si / 2.0 * 2.0f64.sqrt();
        let two_sa = 2.0 * a.sqrt() * al;
        Self::norm(
            a * ((a + 1.0) + (a - 1.0) * co + two_sa),
            -2.0 * a * ((a - 1.0) + (a + 1.0) * co),
            a * ((a + 1.0) + (a - 1.0) * co - two_sa),
            (a + 1.0) - (a - 1.0) * co + two_sa,
            2.0 * ((a - 1.0) - (a + 1.0) * co),
            (a + 1.0) - (a - 1.0) * co - two_sa,
        )
    }
    /// 陷波（Notch）。
    fn notch(sr: f64, f: f64, q: f64) -> Self {
        let w = std::f64::consts::TAU * clampf(f, 10.0, sr * 0.49) / sr;
        let (co, si) = (w.cos(), w.sin());
        let al = si / (2.0 * clampf(q, 0.001, 100.0));
        Self::norm(1.0, -2.0 * co, 1.0, 1.0 + al, -2.0 * co, 1.0 - al)
    }
    /// 带通（恒定 0 dB 峰值）。
    fn bandpass(sr: f64, f: f64, q: f64) -> Self {
        let w = std::f64::consts::TAU * clampf(f, 10.0, sr * 0.49) / sr;
        let (co, si) = (w.cos(), w.sin());
        let al = si / (2.0 * clampf(q, 0.001, 100.0));
        Self::norm(al, 0.0, -al, 1.0 + al, -2.0 * co, 1.0 - al)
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
    /// 在 `hz` 处的幅度响应。
    fn mag(&self, sr: f64, hz: f64) -> f64 {
        let w = std::f64::consts::TAU * hz / sr.max(1.0);
        let (c1, s1) = (w.cos(), w.sin());
        let (c2, s2) = ((2.0 * w).cos(), (2.0 * w).sin());
        let nr = self.b0 + self.b1 * c1 + self.b2 * c2;
        let ni = -(self.b1 * s1 + self.b2 * s2);
        let dr = 1.0 + self.a1 * c1 + self.a2 * c2;
        let di = -(self.a1 * s1 + self.a2 * s2);
        ((nr * nr + ni * ni) / (dr * dr + di * di).max(1e-30)).sqrt()
    }
}

/// 斜率档 → 阶数：6 dB/oct = 1 阶（一阶节），12/24/48/96/Brickwall = 2/4/8/16/32 阶。
pub fn slope_order(slope: i32) -> usize {
    match slope.clamp(0, SLOPES as i32 - 1) {
        0 => 1,
        1 => 2,
        2 => 4,
        3 => 8,
        4 => 16,
        _ => 32,
    }
}

/// 偶数阶 Butterworth 级联里第 `k` 节的 Q。
fn butter_q(k: usize, order: usize) -> f64 {
    let theta = (2 * k + 1) as f64 * std::f64::consts::PI / (2.0 * order as f64);
    1.0 / (2.0 * theta.sin())
}

/// 按配置搭一段滤波器链（不带走状态；给音频线程和画曲线共用）。
///
/// `gain_db` 是有效增益（静态 + 动态），形状是切类 / 陷波 / 带通时它不起作用。
fn build(cfg: &BandCfg, slope: i32, sr: f64, gain_db: f64) -> ([Biquad; MAX_SECS], usize) {
    let mut s = [Biquad::default(); MAX_SECS];
    let mut n = 0usize;
    let sr = sr.max(8_000.0);
    let f = clampf(cfg.freq, 10.0, sr * 0.49);
    let q = clampf(cfg.q, 0.05, 30.0);
    match cfg.shape {
        LOW_CUT | HIGH_CUT => {
            let order = slope_order(slope);
            if order == 1 {
                s[0] = if cfg.shape == LOW_CUT { Biquad::onepole_highpass(sr, f) } else { Biquad::onepole_lowpass(sr, f) };
                n = 1;
            } else {
                for k in 0..order / 2 {
                    s[n] = if cfg.shape == LOW_CUT {
                        Biquad::highpass(sr, f, butter_q(k, order))
                    } else {
                        Biquad::lowpass(sr, f, butter_q(k, order))
                    };
                    n += 1;
                }
            }
        }
        BELL => {
            s[0] = Biquad::peaking(sr, f, q, gain_db);
            n = 1;
        }
        LOW_SHELF => {
            s[0] = Biquad::lowshelf(sr, f, gain_db);
            n = 1;
        }
        HIGH_SHELF => {
            s[0] = Biquad::highshelf(sr, f, gain_db);
            n = 1;
        }
        NOTCH => {
            s[0] = Biquad::notch(sr, f, q);
            n = 1;
        }
        BAND_PASS => {
            s[0] = Biquad::bandpass(sr, f, q);
            n = 1;
        }
        TILT => {
            // 以频点为轴的倾斜：低频 -g、高频 +g（两只 S=1 的架叠起来）。
            s[0] = Biquad::lowshelf(sr, f, -gain_db);
            s[1] = Biquad::highshelf(sr, f, gain_db);
            n = 2;
        }
        _ => {
            // Tilt Shelf：过渡带更宽的倾斜（两架拉开到 f/2 与 2f）。
            s[0] = Biquad::lowshelf(sr, f * 0.5, -gain_db);
            s[1] = Biquad::highshelf(sr, f * 2.0, gain_db);
            n = 2;
        }
    }
    (s, n)
}

fn sections_mag(secs: &[Biquad], sr: f64, hz: f64) -> f64 {
    secs.iter().fold(1.0, |m, s| m * s.mag(sr, hz))
}

/// 第 `band` 段在 `hz` 处的静态幅度（dB）。
pub fn band_response_db(v: &[i32], band: usize, hz: f64) -> f64 {
    let cfg = band_config(v, band);
    if !cfg.on || band >= BANDS {
        return 0.0;
    }
    let (secs, n) = build(&cfg, at(v, SLOPE, DEFAULTS[SLOPE]), 48_000.0, cfg.gain_db);
    20.0 * sections_mag(&secs[..n], 48_000.0, hz).max(1e-12).log10()
}

/// 十二段合起来的静态频响（dB）：面板上的蓝色曲线。
pub fn response_db(v: &[i32], hz: f64) -> f64 {
    (0..BANDS).map(|i| band_response_db(v, i, hz)).sum()
}

// ---------------------------------------------------------------------------------------------------------------
// 音频线程

/// 一段的滤波器状态与上一次搭滤波器用的设置。
#[derive(Clone, Copy)]
struct BandFx {
    /// `[0]` = Mid / Left，`[1]` = Side / Right。两套都存：Stereo / Mid / Side 位置只跑其中一套。
    secs: [[Biquad; MAX_SECS]; 2],
    n: usize,
    /// 上一次搭滤波器用的有效增益（静态 + 动态增益）。
    gain_db: f64,
    key: Key,
    built: bool,
}

impl Default for BandFx {
    fn default() -> Self {
        Self {
            secs: [[Biquad::default(); MAX_SECS]; 2],
            n: 0,
            gain_db: 0.0,
            key: Key::default(),
            built: false,
        }
    }
}

/// 一段的「非增益」输入：形状、频率、Q、斜率、位置、开关（增益另有 `gain_db`，因为动态 EQ 会动它）。
#[derive(Clone, Copy, PartialEq, Eq, Default)]
struct Key {
    shape: i32,
    freq: u64,
    q: u64,
    slope: i32,
    place: i32,
    on: bool,
}

impl Key {
    fn new(cfg: &BandCfg, slope: i32) -> Self {
        Self { shape: cfg.shape, freq: cfg.freq.to_bits(), q: cfg.q.to_bits(), slope, place: cfg.place, on: cfg.on }
    }
}

/// 包络（线性）→ dB。
fn lin_db(x: f64) -> f64 {
    if x > 1e-9 { 20.0 * x.log10() } else { -120.0 }
}

/// 跑一节链。
fn run(secs: &mut [Biquad; MAX_SECS], n: usize, x: f64) -> f64 {
    let mut y = x;
    for s in secs.iter_mut().take(n) {
        y = s.process(y);
    }
    y
}

/// 十二段动态参数均衡。
pub struct ProQ3 {
    sr: f64,
    v: [i32; PARAMS],
    cfg: [BandCfg; BANDS],
    fx: [BandFx; BANDS],
    /// 动态 EQ：快 / 慢检测包络（线性，取输入峰值），以及平滑后的动态增益（dB）。
    env: f64,
    slow: f64,
    dyn_db: f64,
    /// 每 16 个样本才重新算一次动态增益、看要不要重建选中段的滤波器。
    tick: usize,
    meters: Option<Arc<Meters>>,
}

impl ProQ3 {
    pub fn new(sr: f64) -> Self {
        let mut p = Self {
            sr: sr.max(8_000.0),
            v: DEFAULTS,
            cfg: [BandCfg::default(); BANDS],
            fx: [BandFx::default(); BANDS],
            env: 0.0,
            slow: 0.0,
            dyn_db: 0.0,
            tick: 0,
            meters: None,
        };
        p.sync();
        p
    }

    /// 音频线程写电平的通道（`SmallFx::initialize` 交进来）。
    pub fn set_meters(&mut self, meters: Arc<Meters>) {
        self.meters = Some(meters);
    }

    #[cfg(test)]
    pub fn sample_rate(&self) -> f64 {
        self.sr
    }

    pub fn set_sample_rate(&mut self, sr: f64) {
        self.sr = sr.max(8_000.0);
        self.fx = [BandFx::default(); BANDS];
        self.reset();
        self.sync();
    }

    /// 忘掉滤波器状态与动态包络（歌曲开头 / 重建时）。
    pub fn reset(&mut self) {
        for b in &mut self.fx {
            for ch in &mut b.secs {
                for s in ch.iter_mut() {
                    s.reset();
                }
            }
        }
        self.env = 0.0;
        self.slow = 0.0;
        self.dyn_db = 0.0;
        self.tick = 0;
    }

    /// 新参数：变了的段重建滤波器（只改增益 / 频率 / Q 时保留状态，拖旋钮不咔哒）。
    pub fn set_params(&mut self, v: &[i32]) {
        for (i, slot) in self.v.iter_mut().enumerate() {
            if let Some(x) = v.get(i) {
                *slot = *x;
            }
        }
        self.sync();
    }

    /// 动态 EQ 现在算不算在跑：模式不是 Dyn Off、没旁路、选中段开着、形状吃增益。
    fn dyn_on(&self) -> bool {
        if at(&self.v, DYN_MODE, DEFAULTS[DYN_MODE]).clamp(0, DYN_MODES as i32 - 1) == DYN_OFF {
            return false;
        }
        if at(&self.v, DYN_BYPASS, DEFAULTS[DYN_BYPASS]) != 0 {
            return false;
        }
        let cfg = band_config(&self.v, selected_band(&self.v));
        cfg.on && matches!(cfg.shape, BELL | LOW_SHELF | HIGH_SHELF | TILT | TILT_SHELF)
    }

    /// 重算各段配置，重建变了的滤波器。
    fn sync(&mut self) {
        let sel = selected_band(&self.v);
        let slope = at(&self.v, SLOPE, DEFAULTS[SLOPE]).clamp(0, SLOPES as i32 - 1);
        if !self.dyn_on() {
            self.dyn_db = 0.0;
        }
        for i in 0..BANDS {
            self.cfg[i] = band_config(&self.v, i);
        }
        for i in 0..BANDS {
            let cfg = self.cfg[i];
            let gain_eff = if i == sel { cfg.gain_db + self.dyn_db } else { cfg.gain_db };
            let key = Key::new(&cfg, slope);
            let moved = (self.fx[i].gain_db - gain_eff).abs() > 1e-9;
            if !self.fx[i].built || self.fx[i].key != key || moved {
                let preserve = self.fx[i].built && self.fx[i].key == key;
                self.build_band(i, gain_eff, preserve);
                self.fx[i].key = key;
                self.fx[i].gain_db = gain_eff;
                self.fx[i].built = true;
            }
        }
    }

    /// 给第 `i` 段搭滤波器；`preserve` 且节数不变时保留各节的延迟状态。
    fn build_band(&mut self, i: usize, gain_db: f64, preserve: bool) {
        let cfg = self.cfg[i];
        let slope = at(&self.v, SLOPE, DEFAULTS[SLOPE]);
        let (secs, n) = build(&cfg, slope, self.sr, gain_db);
        let keep = preserve && self.fx[i].n == n && cfg.on;
        for ch in 0..2 {
            let old = self.fx[i].secs[ch];
            for k in 0..n {
                self.fx[i].secs[ch][k] = secs[k];
            }
            if keep {
                for k in 0..n {
                    self.fx[i].secs[ch][k].z1 = old[k].z1;
                    self.fx[i].secs[ch][k].z2 = old[k].z2;
                }
            }
        }
        self.fx[i].n = if cfg.on { n } else { 0 };
    }

    pub fn process(&mut self, left: &mut [f32], right: &mut [f32]) {
        let n = left.len().min(right.len());
        let sr = self.sr;
        let sel = selected_band(&self.v);
        let dyn_on = self.dyn_on();
        let mode = at(&self.v, DYN_MODE, DEFAULTS[DYN_MODE]).clamp(0, DYN_MODES as i32 - 1);
        let thresh = at(&self.v, DYN_THRESH, DEFAULTS[DYN_THRESH]) as f64 / 10.0;
        let range = (at(&self.v, DYN_RANGE, DEFAULTS[DYN_RANGE]) as f64 / 10.0).max(0.0);
        let atk_ms = (at(&self.v, DYN_ATTACK, DEFAULTS[DYN_ATTACK]) as f64 / 10.0).max(0.05);
        let rel_ms = (at(&self.v, DYN_RELEASE, DEFAULTS[DYN_RELEASE]) as f64 / 10.0).max(0.1);
        let atk = 1.0 - (-1.0 / (atk_ms * 0.001 * sr)).exp();
        let rel = 1.0 - (-1.0 / (rel_ms * 0.001 * sr)).exp();
        let slow_c = 1.0 - (-1.0 / (0.300 * sr)).exp();
        let out_gain = 10f64.powf(at(&self.v, OUT, DEFAULTS[OUT]) as f64 / 200.0);
        let phase = at(&self.v, PHASE, DEFAULTS[PHASE]) != 0;
        let sel_static = self.cfg[sel].gain_db;
        let mut in_peak = 0f32;
        let mut out_peak = 0f32;

        for i in 0..n {
            let (l, r) = (left[i] as f64, right[i] as f64);
            in_peak = in_peak.max(l.abs() as f32).max(r.abs() as f32);

            // ---- 动态 EQ：检测包络 → 动态增益（只作用在选中段）----
            if dyn_on {
                // 普通模式检测整块输入峰值；Ext SC 没有外部侧链输入，用 side 信号近似。
                let key_in = if mode == DYN_EXT { (0.5 * (l - r)).abs() } else { l.abs().max(r.abs()) };
                let coef = if key_in > self.env { atk } else { rel };
                self.env += (key_in - self.env) * coef;
                self.slow += (key_in - self.slow) * slow_c;
                self.tick += 1;
                if self.tick >= 16 {
                    self.tick = 0;
                    let (env_db, slow_db) = (lin_db(self.env), lin_db(self.slow));
                    let over = if mode == DYN_AUTO { env_db - slow_db } else { env_db - thresh };
                    let amount = (over / 12.0).clamp(0.0, 1.0);
                    let target = match mode {
                        DYN_COMPRESS | DYN_EXT | DYN_AUTO => -range * amount,
                        DYN_EXPAND => range * amount,
                        _ => 0.0,
                    };
                    let gcoef = if target < self.dyn_db { atk } else { rel };
                    self.dyn_db += (target - self.dyn_db) * gcoef;
                    let want = (sel_static + self.dyn_db).clamp(-48.0, 36.0);
                    if (want - self.fx[sel].gain_db).abs() > 0.08 {
                        self.build_band(sel, want, true);
                        self.fx[sel].gain_db = want;
                    }
                }
            }

            // ---- 十二段：在 M/S 域里逐段处理 ----
            let mut m = 0.5 * (l + r);
            let mut s = 0.5 * (l - r);
            for b in 0..BANDS {
                let place = self.cfg[b].place;
                let fx = &mut self.fx[b];
                if fx.n == 0 {
                    continue;
                }
                match place {
                    MID => m = run(&mut fx.secs[0], fx.n, m),
                    SIDE => s = run(&mut fx.secs[1], fx.n, s),
                    LEFT => {
                        // 只滤左声道：l = m + s，r = m - s。
                        let rr = m - s;
                        let ll = run(&mut fx.secs[0], fx.n, m + s);
                        m = 0.5 * (ll + rr);
                        s = 0.5 * (ll - rr);
                    }
                    RIGHT => {
                        let ll = m + s;
                        let rr = run(&mut fx.secs[1], fx.n, m - s);
                        m = 0.5 * (ll + rr);
                        s = 0.5 * (ll - rr);
                    }
                    _ => {
                        // Stereo：Mid 与 Side 都滤（等于左右声道各滤一遍）。
                        m = run(&mut fx.secs[0], fx.n, m);
                        s = run(&mut fx.secs[1], fx.n, s);
                    }
                }
            }

            let (mut ol, mut or) = ((m + s) * out_gain, (m - s) * out_gain);
            if phase {
                ol = -ol;
                or = -or;
            }
            left[i] = ol as f32;
            right[i] = or as f32;
            out_peak = out_peak.max(ol.abs() as f32).max(or.abs() as f32);
        }

        if let Some(meters) = &self.meters {
            let db = |x: f32| if x > 0.0 { (20.0 * x.log10()).max(SILENT) } else { SILENT };
            meters.set(0.0, db(in_peak), db(out_peak));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn level_db(hz: f64) -> f64 {
        response_db(&DEFAULTS, hz)
    }

    /// 默认状态（Vocal Presence）：低切的 80 Hz 以下衰减、高频端被架抬起来。
    #[test]
    fn the_default_curve_cuts_lows_and_lifts_highs() {
        assert!(level_db(25.0) < -18.0, "25 Hz 应被低切压下去：{}", level_db(25.0));
        assert!(level_db(1_000.0) > -6.0 && level_db(1_000.0) < 6.0, "1 kHz 附近：{}", level_db(1_000.0));
        assert!(level_db(16_000.0) > 2.0, "16 kHz 应被抬起来：{}", level_db(16_000.0));
    }

    /// 十二段都在：改基准段的参数会改总响应；选中段由共享参数接管。
    #[test]
    fn twelve_bands_and_the_selected_editor() {
        let mut v = DEFAULTS;
        for i in 0..BANDS {
            let c = band_config(&v, i);
            assert!(c.freq >= 20.0 && c.freq <= 20_000.0, "band {i}");
        }
        // 第 1 段（选中）是 Low Cut 80 Hz；第 6..12 段是 Bell，各自带自己的增益。
        assert_eq!(band_config(&v, 0).shape, LOW_CUT);
        assert_eq!(band_config(&v, 5).gain_db, 1.6);
        assert_eq!(band_config(&v, 11).freq, 18_000.0);
        // 选中第 7 段：它改用共享的 freq / gain / shape，其余段不变。
        v[BAND] = 7;
        v[FREQ] = 3_000;
        v[GAIN] = 60;
        v[SHAPE] = BELL as i32;
        v[ON] = 1;
        let c = band_config(&v, 6);
        assert_eq!((c.freq, c.gain_db, c.shape), (3_000.0, 6.0, BELL));
        // 第 1 段回到基准（hp = 80 Hz 的 Low Cut），不再是编辑器里的 80 Hz / 0 dB 以外的东西。
        let first = band_config(&v, 0);
        assert_eq!(first.shape, LOW_CUT);
        assert_eq!(first.freq, 80.0);
        // 第 6 段原来的 1.6 dB 在没被选中时照旧。
        assert_eq!(band_config(&v, 5).gain_db, 1.6);
        // 形状 / 开关都跟着选中段走。
        v[SHAPE] = HIGH_CUT as i32;
        v[SLOPE] = 5;
        let (secs, n) = build(&band_config(&v, 6), v[SLOPE], 48_000.0, 6.0);
        assert_eq!(n, 16, "Brickwall 是 32 阶 = 16 节");
        assert!(sections_mag(&secs[..n], 48_000.0, 6_000.0) < 0.05, "High Cut 3 kHz 砖墙上方应压掉");
        v[ON] = 0;
        assert!(!band_config(&v, 6).on);
    }

        // 每种形状的幅度响应都合常理；斜率越高切得越陡。
    #[test]
    fn every_shape_does_what_it_says() {
        fn at(v: &mut [i32; PARAMS], shape: i32, hz: f64) -> f64 {
            v[SHAPE] = shape;
            band_response_db(v, 2, hz)
        }
        let mut v = DEFAULTS;
        v[BAND] = 3; // 选中第 3 段，随便改
        v[FREQ] = 1_000;
        v[GAIN] = 120; // +12 dB
        v[Q] = 100; // Q 1.00
        v[ON] = 1;
        assert!((at(&mut v, BELL, 1_000.0) - 12.0).abs() < 0.2, "Bell 中心增益：{}", at(&mut v, BELL, 1_000.0));
        assert!(at(&mut v, BELL, 100.0).abs() < 2.0);
        assert!((at(&mut v, LOW_SHELF, 30.0) - 12.0).abs() < 1.0, "Low Shelf 低频：{}", at(&mut v, LOW_SHELF, 30.0));
        assert!((at(&mut v, HIGH_SHELF, 16_000.0) - 12.0).abs() < 1.0, "High Shelf 高频：{}", at(&mut v, HIGH_SHELF, 16_000.0));
        assert!(at(&mut v, LOW_CUT, 30.0) < -20.0, "Low Cut 30 Hz：{}", at(&mut v, LOW_CUT, 30.0));
        assert!(at(&mut v, LOW_CUT, 10_000.0).abs() < 0.1);
        assert!(at(&mut v, HIGH_CUT, 16_000.0) < -20.0, "High Cut 16 kHz：{}", at(&mut v, HIGH_CUT, 16_000.0));
        assert!(at(&mut v, NOTCH, 1_000.0) < -40.0, "Notch 中心：{}", at(&mut v, NOTCH, 1_000.0));
        assert!(at(&mut v, BAND_PASS, 1_000.0).abs() < 0.2, "Band Pass 中心 0 dB：{}", at(&mut v, BAND_PASS, 1_000.0));
        assert!(at(&mut v, BAND_PASS, 100.0) < -15.0);
        // Tilt：以 1 kHz 为轴，低频 -12 dB、高频 +12 dB。
        let tilt_lo = at(&mut v, TILT, 60.0);
        let tilt_hi = at(&mut v, TILT, 15_000.0);
        assert!(tilt_lo < -6.0 && tilt_hi > 6.0, "Tilt：{tilt_lo} / {tilt_hi}");
        let ts_lo = at(&mut v, TILT_SHELF, 60.0);
        let ts_hi = at(&mut v, TILT_SHELF, 15_000.0);
        assert!(ts_lo < -6.0 && ts_hi > 6.0, "Tilt Shelf：{ts_lo} / {ts_hi}");
        // 斜率：同一频点、同一 dB，阶数越高切得越陡（取 400 Hz 处的幅度比较 6 / 12 / 24 / 48 / 96 dB/oct）。
        v[FREQ] = 1_000;
        v[GAIN] = 0;
        v[SHAPE] = LOW_CUT;
        let mut prev = 0.0;
        for slope in 0..5 {
            v[SLOPE] = slope;
            let m = band_response_db(&v, 2, 400.0);
            assert!(m < prev - 1.0, "斜率 {slope} 应比上一档更陡：{m} vs {prev}");
            prev = m;
        }
    }

    /// 输出增益、相位反转、旁路（on=0）真的改了信号。
    #[test]
    fn output_phase_and_on_switch_the_signal() {
        let mut p = ProQ3::new(48_000.0);
        // 干净直通：其它段都压平，选中段关掉（Low Cut 20 Hz 本来也接近直通）。
        let mut v: [i32; PARAMS] = [20, 0, 200, 0, 10, 1200, 0, 10, 0, 0, 1, 80, 0, 70, 3, 0, 1, 2, -300, 120, 11, 630, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        p.set_params(&v);
        p.reset();
        let n = 4096usize;
        let sine = |i: usize| (std::f64::consts::TAU * 1_000.0 * i as f64 / 48_000.0).sin() * 0.25;
        let mut l: Vec<f32> = (0..n).map(|i| sine(i) as f32).collect();
        let mut r = l.clone();
        p.reset();
        p.process(&mut l, &mut r);
        let gain = (l[n - 1].abs() as f64 / sine(n - 1).abs()).max(l[n - 2].abs() as f64 / sine(n - 2).abs());
        assert!((gain - 1.0).abs() < 0.03, "直通增益应约 1：{gain}");
        // +6 dB 输出。
        v[OUT] = 60;
        p.set_params(&v);
        p.reset();
        let mut l: Vec<f32> = (0..n).map(|i| sine(i) as f32).collect();
        let mut r = l.clone();
        p.process(&mut l, &mut r);
        let gain = l[n - 1].abs() as f64 / sine(n - 1).abs();
        assert!((gain - 2.0).abs() < 0.06, "+6 dB 输出：{gain}");
        // 相位反转。
        v[OUT] = 0;
        v[PHASE] = 1;
        p.set_params(&v);
        p.reset();
        let mut l: Vec<f32> = (0..n).map(|i| sine(i) as f32).collect();
        let mut r = l.clone();
        p.process(&mut l, &mut r);
        assert!((l[n - 1] + sine(n - 1) as f32).abs() < 0.01, "相位反转后应取负");
        assert!((r[n - 1] + sine(n - 1) as f32).abs() < 0.01);
    }

    /// 选中段开 Bell +6 dB @ 1 kHz：1 kHz 正弦被抬高约 6 dB；关掉 BAND ON 后回到直通。
    #[test]
    fn the_selected_band_really_boosts() {
        let mut p = ProQ3::new(48_000.0);
        let mut v: [i32; PARAMS] = [20, 0, 200, 0, 10, 1200, 0, 10, 0, 0, 3, 1_000, 60, 100, 0, 1, 1, 2, -300, 120, 11, 630, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        // 选中第 3 段（band 3），低频段都压平：顺手把 b1 段也拉平免得重复。
        v[BAND] = 3;
        p.set_params(&v);
        let n = 4096usize;
        let sine = |i: usize| (std::f64::consts::TAU * 1_000.0 * i as f64 / 48_000.0).sin() * 0.25;
        let mut l: Vec<f32> = (0..n).map(|i| sine(i) as f32).collect();
        let mut r = l.clone();
        p.reset();
        p.process(&mut l, &mut r);
        let gain = l[n - 1].abs() as f64 / sine(n - 1).abs();
        assert!((gain - 2.0).abs() < 0.12, "Bell +6 dB @ 1 kHz 应约 2 倍：{gain}");
        // BAND ON 关掉：第 3 段不再滤（它变成 0 dB 平线）→ 约直通。
        v[ON] = 0;
        p.set_params(&v);
        let mut l: Vec<f32> = (0..n).map(|i| sine(i) as f32).collect();
        let mut r = l.clone();
        p.reset();
        p.process(&mut l, &mut r);
        let gain = l[n - 1].abs() as f64 / sine(n - 1).abs();
        assert!((gain - 1.0).abs() < 0.06, "关掉选中段后应回到直通：{gain}");
    }

    /// 动态 EQ（Compress）：大信号把选中段增益往下压，小信号不压；dyn_bypass 关掉它。
    #[test]
    fn dynamic_eq_compresses_the_selected_band() {
        let mut p = ProQ3::new(48_000.0);
        // 选中第 3 段，Bell +6 dB @ 1 kHz，Q 高一点；动态：Compress，阈值 -30 dB，量程 12 dB，快起音 / 快释放。
        let mut v: [i32; PARAMS] = [20, 0, 200, 0, 10, 1200, 0, 10, 0, 0, 3, 1_000, 60, 400, 0, 1, 1, 0, -300, 120, 1, 20, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        let sine_at = |amp: f64, i: usize| (std::f64::consts::TAU * 1_000.0 * i as f64 / 48_000.0).sin() * amp;
        let run = |p: &mut ProQ3, amp: f64, n: usize| -> f64 {
            let mut l: Vec<f32> = (0..n).map(|i| sine_at(amp, i) as f32).collect();
            let mut r = l.clone();
            p.process(&mut l, &mut r);
            l[n - 1].abs() as f64 / sine_at(amp, n - 1).abs()
        };
        // 小信号（-40 dBFS 峰值）：低于阈值，不动。
        p.set_params(&v);
        p.reset();
        let _ = run(&mut p, 0.01, 2048);
        let small = run(&mut p, 0.01, 2048);
        assert!((small - 2.0).abs() < 0.15, "小信号不该被压：{small}");
        // 大信号（-6 dBFS 峰值）：压下去，增益明显小于静态的 2 倍。
        p.reset();
        let _ = run(&mut p, 0.5, 4096);
        let big = run(&mut p, 0.5, 4096);
        assert!(big < 1.4, "大信号应被动态压下来：{big}");
        // 旁路：又回到静态的 2 倍。
        v[DYN_BYPASS] = 1;
        p.set_params(&v);
        p.reset();
        let _ = run(&mut p, 0.5, 4096);
        let byp = run(&mut p, 0.5, 4096);
        assert!((byp - 2.0).abs() < 0.15, "旁路后应回到静态增益：{byp}");
        // Dyn Off 也一样。
        v[DYN_BYPASS] = 0;
        v[DYN_MODE] = DYN_OFF;
        p.set_params(&v);
        p.reset();
        let _ = run(&mut p, 0.5, 4096);
        let off = run(&mut p, 0.5, 4096);
        assert!((off - 2.0).abs() < 0.15, "Dyn Off 后应回到静态增益：{off}");
    }

    /// 样本率改了以后滤波器还稳（不出现 NaN / 爆音）；M/S 位置只动该动的声道。
    #[test]
    fn sample_rate_and_placement_stay_sane() {
        let mut p = ProQ3::new(44_100.0);
        // 选中段改成 Bell +6 dB @ 1 kHz，放在 Left；其余段压平。
        let mut v: [i32; PARAMS] = [20, 0, 200, 0, 10, 1200, 0, 10, 0, 0, 3, 1_000, 60, 200, 0, 1, 1, 2, -300, 120, 11, 630, 0, 0, LEFT, 0, 0, 0, 0, 0, 0, 0];
        p.set_params(&v);
        p.set_sample_rate(96_000.0);
        assert_eq!(p.sample_rate(), 96_000.0);
        let n = 2048;
        let sine = |i: usize| (std::f64::consts::TAU * 1_000.0 * i as f64 / 96_000.0).sin() * 0.25;
        let mut l: Vec<f32> = (0..n).map(|i| sine(i) as f32).collect();
        let mut r: Vec<f32> = (0..n).map(|i| sine(i) as f32).collect();
        p.reset();
        p.process(&mut l, &mut r);
        assert!(l.iter().all(|x| x.is_finite()) && r.iter().all(|x| x.is_finite()));
        let gl = l[n - 1].abs() as f64 / sine(n - 1).abs();
        let gr = r[n - 1].abs() as f64 / sine(n - 1).abs();
        assert!(gl > 1.5, "Left 上的 Bell 应抬左声道：{gl}");
        assert!((gr - 1.0).abs() < 0.02, "右声道不该动：{gr}");
        // Mid：只动 Mid（左右同相时等于左右都抬），Side 不动；这里输入左右反相（纯 Side）→ 不应被抬。
        v[PLACE] = MID;
        p.set_params(&v);
        let mut l: Vec<f32> = (0..n).map(|i| sine(i) as f32).collect();
        let mut r: Vec<f32> = (0..n).map(|i| -sine(i) as f32).collect();
        p.reset();
        p.process(&mut l, &mut r);
        let gr = r[n - 1].abs() as f64 / sine(n - 1).abs();
        assert!((gr - 1.0).abs() < 0.02, "纯 Side 输入在 Mid 位置下不该被抬：{gr}");
    }
}
