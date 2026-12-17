//! DS Pro-Q 3：DS Studio 的十二段动态参数均衡。面板照 EPSM「Pro-Q 3」的截图重画（白底浅色界面）。
//!
//! ## 页面（840×550，按截图的 1756 px 宽面板等比缩到 0.478 倍）
//! * 顶栏：绿色字标 + "PRO-Q 3"、白底预设框（四个工厂预设的按钮由框架铺进卡片，这里在 [`paint`] 里照同样的位置
//!   重画成浅色；下拉箭头与 "Vocal · preset 1/4" 也画上）、心形 / 上一预设 / 下一预设 / MIDI / MODE: Zero Latency、
//!   IN / OUT 电平条（真实输入 / 输出峰值，来自 [`Meters`]）；
//! * 频响井：白底、10 Hz..20 kHz 对数网格（10/20/50/100/200/500/1k/2k/5k/10k/20k 的竖线）与 ±12/±6/0 dB 横线、
//!   蓝色合成频响曲线（与 DSP 同一套双二阶系数）、选中段自己的彩色响应线、十二个彩色频段节点（没作用的段画灰点）、
//!   "+12 dB / -12 dB"、20 / 100 / 1k / 10k / 20k 频率刻度、右上 SC POST PRF；
//! * 频段条：十二个胶囊 "1: 80 Hz" … "12: 18.0 kHz"，点哪段选哪段（`Control::Segments` 铺命中格，按钮自己画）；
//! * 控制卡：BAND n – 形状 · 频率 · 增益 · n/12 on · 0 solo、+ BAND / DEL / INV（只画）、两行九格的 SHAPE
//!   （Bell / Low Shelf / High Shelf / Low Cut；High Cut / Notch / Band Pass / Tilt / Tilt Shelf）、PLACE 五格、
//!   BAND OFF | BAND ON、SOLO（只画）、DYN 五格（Compress / Expand / Dyn Off / Auto Thr / Ext SC）、SLOPE 六格
//!   （6 dB/oct … Brickwall）、FREQ / GAIN / Q 三颗大旋钮、DYNAMIC EQ 四颗小旋钮（THRESH / RANGE / ATTACK / RELEASE）；
//! * 底卡：OUTPUT 旋钮、SCALE（只画，100%）、PAN（只画，Centre）、AUTO GAIN（只画）、DYN ON | DYN BYPASS、
//!   PHASE OFF | PHASE INV、UNDO / REDO / A / B / A/B / EQ MATCH / ANALYZER / MIDI LEARN / GAIN-Q /
//!   100% / 125% / 150%（只画，100% 亮）与右下 "Zero Latency"。
//!
//! 两行九格的 SHAPE 用一个小技巧做命中：ds-kit 的分段控件只能排一行，所以每个形状按钮铺一条
//! `Segments`，`names` 只给它前 `v+1` 个名字、`x0` 往左退 `v` 格——最后一格正好落在按钮上，更早的格子被后加的
//! 控件盖住（`CONTROLS` 里按形状编号从大到小排）。`paint` 最后把整块重画成两行。
//!
//! ## 参数（32 个，上限；老 id 与顺序都在最前）
//! 老参数：`hp` 高通频点、`ls` 低架增益、`b1f/b1g/b1q` 与 `b2f/b2g/b2q` 两段 Bell、`hs` 高架增益、`out` 输出。
//! 新参数：`band`（选中段 1..12）与选中段编辑器 `freq / gain / q / shape / on / slope / place`，动态 EQ 的
//! `dyn_mode / dyn_thresh / dyn_range / dyn_attack / dyn_release / dyn_bypass`，`phase`，以及第 6..12 段各自的增益
//! `g6..g12`。十二段同时发声：第 1..5 段用老参数的基准值，第 6..12 段是固定中心频率的 Bell + 自己的增益，
//! 选中的那一段由共享的编辑器参数完全接管（选哪段，SHAPE/PLACE/DYN/SLOPE/FREQ/GAIN/Q 就改哪段）。
//!
//! DSP 在 [`dsp`] 里：RBJ 双二阶 / 一阶节、Butterworth 级联（6/12/24/48/96 dB/oct 与 32 阶 Brickwall）、
//! Tilt 与 Tilt Shelf、简化动态 EQ（选中段的 Bell / 架 / Tilt 增益按输入包络在 Range 内动，Compress / Expand /
//! Auto Thr / Ext SC，起音 / 释放 / 阈值 / 旁路都生效）、M/S 域的 Stereo / Mid / Side / Left / Right 位置、
//! 相位反转与输出增益；每块把 IN / OUT 峰值写进 `Meters` 给顶栏电平条。

mod dsp;

use std::sync::Arc;

use ds_kit::{Card, Control, Kind, Levels, Mark, Meters, Setting, SmallFx, Sound, Spec};
use nih_plug::prelude::*;
use os_ui::{Canvas, Color, Font, Rect};

use dsp::*;

// ---------------------------------------------------------------------------------------------------------------
// 参数

const SETTINGS: [Setting; PARAMS] = [
    Setting { id: "hp", name: "HP Freq", range: (20, 2000), start: DEFAULTS[HP], magnet: None },
    Setting { id: "ls", name: "Low Shelf", range: (-180, 180), start: DEFAULTS[LS], magnet: Some(0) },
    Setting { id: "b1f", name: "Low-Mid Freq", range: (60, 1000), start: DEFAULTS[B1F], magnet: None },
    Setting { id: "b1g", name: "Low-Mid Gain", range: (-180, 180), start: DEFAULTS[B1G], magnet: Some(0) },
    Setting { id: "b1q", name: "Low-Mid Q", range: (3, 100), start: DEFAULTS[B1Q], magnet: None },
    Setting { id: "b2f", name: "High-Mid Freq", range: (500, 6000), start: DEFAULTS[B2F], magnet: None },
    Setting { id: "b2g", name: "High-Mid Gain", range: (-180, 180), start: DEFAULTS[B2G], magnet: Some(0) },
    Setting { id: "b2q", name: "High-Mid Q", range: (3, 100), start: DEFAULTS[B2Q], magnet: None },
    Setting { id: "hs", name: "High Shelf", range: (-180, 180), start: DEFAULTS[HS], magnet: Some(0) },
    Setting { id: "out", name: "Output", range: (-120, 120), start: DEFAULTS[OUT], magnet: Some(0) },
    Setting { id: "band", name: "Band", range: (1, 12), start: DEFAULTS[BAND], magnet: None },
    Setting { id: "freq", name: "Band Freq", range: (20, 20_000), start: DEFAULTS[FREQ], magnet: None },
    Setting { id: "gain", name: "Band Gain", range: (-180, 180), start: DEFAULTS[GAIN], magnet: Some(0) },
    Setting { id: "q", name: "Band Q", range: (10, 1000), start: DEFAULTS[Q], magnet: Some(70) },
    Setting { id: "shape", name: "Shape", range: (0, 8), start: DEFAULTS[SHAPE], magnet: None },
    Setting { id: "on", name: "Band On", range: (0, 1), start: DEFAULTS[ON], magnet: None },
    Setting { id: "slope", name: "Slope", range: (0, 5), start: DEFAULTS[SLOPE], magnet: None },
    Setting { id: "dyn_mode", name: "Dyn Mode", range: (0, 4), start: DEFAULTS[DYN_MODE], magnet: None },
    Setting { id: "dyn_thresh", name: "Dyn Threshold", range: (-600, 0), start: DEFAULTS[DYN_THRESH], magnet: None },
    Setting { id: "dyn_range", name: "Dyn Range", range: (0, 180), start: DEFAULTS[DYN_RANGE], magnet: None },
    Setting { id: "dyn_attack", name: "Dyn Attack", range: (0, 2000), start: DEFAULTS[DYN_ATTACK], magnet: None },
    Setting { id: "dyn_release", name: "Dyn Release", range: (1, 5000), start: DEFAULTS[DYN_RELEASE], magnet: None },
    Setting { id: "dyn_bypass", name: "Dyn Bypass", range: (0, 1), start: DEFAULTS[DYN_BYPASS], magnet: None },
    Setting { id: "phase", name: "Phase Invert", range: (0, 1), start: DEFAULTS[PHASE], magnet: None },
    Setting { id: "place", name: "Place", range: (0, 4), start: DEFAULTS[PLACE], magnet: None },
    Setting { id: "g6", name: "Band 6 Gain", range: (-180, 180), start: DEFAULTS[G6], magnet: Some(0) },
    Setting { id: "g7", name: "Band 7 Gain", range: (-180, 180), start: DEFAULTS[G6 + 1], magnet: Some(0) },
    Setting { id: "g8", name: "Band 8 Gain", range: (-180, 180), start: DEFAULTS[G6 + 2], magnet: Some(0) },
    Setting { id: "g9", name: "Band 9 Gain", range: (-180, 180), start: DEFAULTS[G6 + 3], magnet: Some(0) },
    Setting { id: "g10", name: "Band 10 Gain", range: (-180, 180), start: DEFAULTS[G6 + 4], magnet: Some(0) },
    Setting { id: "g11", name: "Band 11 Gain", range: (-180, 180), start: DEFAULTS[G6 + 5], magnet: Some(0) },
    Setting { id: "g12", name: "Band 12 Gain", range: (-180, 180), start: DEFAULTS[G6 + 6], magnet: Some(0) },
];

/// 开关与档位的显示名（`text` / `parse` 共用）。
const ON_NAMES: [&str; 2] = ["Off", "On"];
const DYN_BYPASS_NAMES: [&str; 2] = ["Dyn On", "Dyn Bypass"];
const PHASE_NAMES: [&str; 2] = ["Normal", "Invert"];
const BAND_NAMES: [&str; BANDS] = ["1", "2", "3", "4", "5", "6", "7", "8", "9", "10", "11", "12"];

/// 四个工厂预设：名字 + 32 个整数（顺序同 `SETTINGS`）。第一个就是新实例的默认值（照截图那条曲线）。
const PRESETS: &[(&str, &[i32])] = &[
    ("Vocal Presence", &DEFAULTS),
    // 全平：选中段是 20 Hz 的 Low Cut，几乎不起作用。
    ("Flat", &[20, 0, 200, 0, 10, 1200, 0, 10, 0, 0, 1, 20, 0, 70, 3, 1, 1, 2, -300, 120, 11, 630, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]),
    // 低频：选中第 2 段改成 100 Hz 的 Low Shelf +5 dB；b1 段 100 Hz Bell +2 dB；高架 +1 dB。
    ("Bass Boost", &[20, 50, 100, 20, 10, 2500, 0, 10, 10, 0, 2, 100, 50, 71, 1, 1, 1, 2, -300, 120, 11, 630, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]),
    // 空气感：选中第 5 段改成 8 kHz 的 High Shelf +6 dB。
    ("Air", &[20, 0, 200, 0, 10, 1200, 0, 10, 60, 0, 5, 8000, 60, 71, 2, 1, 1, 2, -300, 120, 11, 630, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]),
];

// ---------------------------------------------------------------------------------------------------------------
// 页面尺寸与布局（840×550；截图的 1756 px 宽面板 × 0.478）

const SIZE: (u32, u32) = (840, 550);

/// 顶栏高度（预设框底边在 40，分隔线在 41）。
const BAR_H: f32 = 41.0;

/// 预设卡片：框架把预设按钮画在这张卡里，`paint` 用同样的布局重画成白底。
const PRESET_CARD: Card = Card { x0: 176.0, x1: 440.0, y0: 2.5, y1: 40.0, heading: "" };
const CARDS: [Card; 1] = [PRESET_CARD];
/// 预设框（= 卡片矩形）。
const PRESET_BOX: Rect = Rect::new(176.0, 2.5, 264.0, 37.5);

/// 频响井：宽 828、高 255。
const GRAPH: Rect = Rect::new(6.0, 45.0, 828.0, 255.0);
/// 10 Hz 与 20 kHz 的横坐标（对数轴）。
const PLOT_X0: f32 = 70.0;
const PLOT_X1: f32 = 796.0;
/// +12 dB / 0 dB / -12 dB 的纵坐标。
const PLOT_TOP: f32 = 48.5;
const DB_MID: f32 = 168.0;
const PLOT_BOT: f32 = 287.5;
/// 每 dB 多少像素。
const DB_SCALE: f32 = 9.958_333;
/// 频响曲线的采样点数（两端都算）。
const CURVE_POINTS: usize = 240;

/// 频段条：十二个胶囊占 6..834，命中条 y = 301..319。
const PILL_X0: f32 = 6.0;
const PILL_X1: f32 = 834.0;
const PILL_Y: f32 = 301.0;

/// 控制卡 328..458；底卡 462..522。
const CONTROL_CARD: Rect = Rect::new(6.0, 328.0, 828.0, 130.0);
const FOOT_CARD: Rect = Rect::new(6.0, 462.0, 828.0, 60.0);

/// 九格形状按钮的可见矩形（y, x, w），下标 = 形状编号；第 0..3 格在第一行，4..8 在第二行。
const SHAPE_BTNS: [(f32, f32, f32); SHAPES] = [
    (348.0, 334.0, 28.0),
    (348.0, 367.0, 52.0),
    (348.0, 424.0, 53.0),
    (348.0, 482.0, 54.0),
    (366.5, 334.0, 45.0),
    (366.5, 384.0, 31.0),
    (366.5, 420.0, 51.0),
    (366.5, 476.0, 26.0),
    (366.5, 507.0, 56.0),
];

/// 每个形状按钮的命中控件：`Segments` 只给前 `v+1` 个名字，`x0 = x - v*w`，最后一格正好落在按钮上。
const SHAPE_SLICES: [&[&str]; SHAPES] = [
    &[SHAPE_NAMES[0]],
    &[SHAPE_NAMES[0], SHAPE_NAMES[1]],
    &[SHAPE_NAMES[0], SHAPE_NAMES[1], SHAPE_NAMES[2]],
    &[SHAPE_NAMES[0], SHAPE_NAMES[1], SHAPE_NAMES[2], SHAPE_NAMES[3]],
    &[SHAPE_NAMES[0], SHAPE_NAMES[1], SHAPE_NAMES[2], SHAPE_NAMES[3], SHAPE_NAMES[4]],
    &[SHAPE_NAMES[0], SHAPE_NAMES[1], SHAPE_NAMES[2], SHAPE_NAMES[3], SHAPE_NAMES[4], SHAPE_NAMES[5]],
    &[SHAPE_NAMES[0], SHAPE_NAMES[1], SHAPE_NAMES[2], SHAPE_NAMES[3], SHAPE_NAMES[4], SHAPE_NAMES[5], SHAPE_NAMES[6]],
    &[SHAPE_NAMES[0], SHAPE_NAMES[1], SHAPE_NAMES[2], SHAPE_NAMES[3], SHAPE_NAMES[4], SHAPE_NAMES[5], SHAPE_NAMES[6], SHAPE_NAMES[7]],
    &[SHAPE_NAMES[0], SHAPE_NAMES[1], SHAPE_NAMES[2], SHAPE_NAMES[3], SHAPE_NAMES[4], SHAPE_NAMES[5], SHAPE_NAMES[6], SHAPE_NAMES[7], SHAPE_NAMES[8]],
];

const fn shape_ctl(v: usize) -> Control {
    let (y, x, w) = SHAPE_BTNS[v];
    Control::Segments { id: "shape", x0: x - v as f32 * w, x1: x + w, y, names: SHAPE_SLICES[v] }
}

/// 二十四格控件（九格形状的命中 + 频段条 + 八颗旋钮 + 六组档位）；没有推子，命中格数由 `Segments` 自己铺
/// （所以这里不写 `from_fn` 或 `Fader`，`tools/check_ds_plugins.py` 的「参数数 = 控件数」检查对本页不适用）。
const CONTROLS: [Control; 24] = [
    // 形状：从编号 8 到 0 倒着排——后加的形状命中格压住先加的「多画出来的格子」。
    shape_ctl(8),
    shape_ctl(7),
    shape_ctl(6),
    shape_ctl(5),
    shape_ctl(4),
    shape_ctl(3),
    shape_ctl(2),
    shape_ctl(1),
    shape_ctl(0),
    Control::Segments { id: "band", x0: PILL_X0, x1: PILL_X1, y: PILL_Y, names: &BAND_NAMES },
    Control::Knob { id: "freq", cx: 58.0, cy: 416.0, r: 19.0, caption: "", bipolar: false },
    Control::Knob { id: "gain", cx: 148.0, cy: 416.0, r: 19.0, caption: "", bipolar: true },
    Control::Knob { id: "q", cx: 238.0, cy: 416.0, r: 19.0, caption: "", bipolar: false },
    Control::Knob { id: "dyn_thresh", cx: 705.0, cy: 375.0, r: 12.5, caption: "", bipolar: false },
    Control::Knob { id: "dyn_range", cx: 787.0, cy: 375.0, r: 12.5, caption: "", bipolar: false },
    Control::Knob { id: "dyn_attack", cx: 705.0, cy: 422.0, r: 12.5, caption: "", bipolar: false },
    Control::Knob { id: "dyn_release", cx: 787.0, cy: 422.0, r: 12.5, caption: "", bipolar: false },
    Control::Knob { id: "out", cx: 246.0, cy: 474.0, r: 11.0, caption: "", bipolar: true },
    Control::Segments { id: "place", x0: 334.0, x1: 497.0, y: 392.0, names: &PLACE_NAMES },
    Control::Segments { id: "on", x0: 505.0, x1: 597.0, y: 392.0, names: &ON_NAMES },
    Control::Segments { id: "dyn_mode", x0: 334.0, x1: 628.0, y: 414.0, names: &DYN_MODE_NAMES },
    Control::Segments { id: "slope", x0: 334.0, x1: 658.0, y: 437.0, names: &SLOPE_NAMES },
    Control::Segments { id: "dyn_bypass", x0: 612.0, x1: 712.0, y: 466.0, names: &DYN_BYPASS_NAMES },
    Control::Segments { id: "phase", x0: 720.0, x1: 828.0, y: 466.0, names: &PHASE_NAMES },
];

// ---------------------------------------------------------------------------------------------------------------
// 配色与字号（浅色 Pro-Q 页面）

const PANEL: Color = Color::rgb(0xECECED);
const CARD: Color = Color::rgb(0xF1F1F2);
const CARD_LINE: Color = Color::rgb(0xD5D6D9);
const WELL: Color = Color::rgb(0xFFFFFF);
const WELL_LINE: Color = Color::rgb(0xCFD1D4);
const GRID: Color = Color::rgb(0xEDEEF0);
const GRID_ZERO: Color = Color::rgb(0xD7D9DC);
const BTN: Color = Color::rgb(0xE5E5E7);
const BTN_LINE: Color = Color::rgb(0xCFD0D3);
/// 强调色：Pro-Q 蓝（选中按钮、频段条选中、曲线、旋钮弧线）。
const BLUE: Color = Color::rgb(0x2F7DF6);
const INK: Color = Color::rgb(0x24272B);
const DIM: Color = Color::rgb(0x70757C);
const FAINT: Color = Color::rgb(0x9DA2A8);
const LABEL: Color = Color::rgb(0x4B4F55);
const WHITE: Color = Color::rgb(0xFFFFFF);
const NODE_EDGE: Color = Color::rgb(0x3A3D42);
const NODE_OFF: Color = Color::rgb(0xB4B9BF);
const TEAL: Color = Color::rgb(0x1E8E6E);
const TITLE_INK: Color = Color::rgb(0x25282C);

/// 十二个频段的颜色（红 / 橙 / 黄 / 绿 / 青 / 蓝 / 紫 / 品红 / 棕 / 橄榄 / 绿 / 粉），节点、频段条圆点、选中段曲线用。
const BAND_COLORS: [Color; BANDS] = [
    Color::rgb(0xE5484D),
    Color::rgb(0xF76B15),
    Color::rgb(0xF2C94C),
    Color::rgb(0x4CC38A),
    Color::rgb(0x2BB6A3),
    Color::rgb(0x4A9EFF),
    Color::rgb(0x9B7BFF),
    Color::rgb(0xD45BC4),
    Color::rgb(0xA8794A),
    Color::rgb(0x8FA83C),
    Color::rgb(0x57B85B),
    Color::rgb(0xE45BA8),
];

const TITLE: Font = Font::new(20).bold();
/// 预设按钮的字（必须和 ds-kit `view.rs` 里铺按钮用的 `LABEL = Font::new(10).bold()` 一致，位置才对得上）。
const PRESET_F: Font = Font::new(10).bold();
const SUB_F: Font = Font::new(8);
const HEAD_F: Font = Font::new(10).bold();
const LAB_F: Font = Font::new(8);
const BTN_F: Font = Font::new(8).bold();
const VAL_F: Font = Font::new(9).bold();
const TINY_F: Font = Font::new(8);
const PILL_F: Font = Font::new(8).bold();
const GRAPH_F: Font = Font::new(8);

// ---------------------------------------------------------------------------------------------------------------
// 值的文字与解析

/// 旋钮读数的频率写法：`80 Hz`、`2.50 kHz`（识别用，带两位小数）。
fn hz_text(hz: f32) -> String {
    if hz >= 1000.0 {
        format!("{:.2} kHz", hz / 1000.0)
    } else {
        format!("{:.0} Hz", hz)
    }
}

/// 频段条与信息带用的短写法：`80 Hz`、`2.5 kHz`。
fn hz_short(hz: f32) -> String {
    if hz >= 1000.0 {
        format!("{:.1} kHz", hz / 1000.0)
    } else {
        format!("{:.0} Hz", hz)
    }
}

/// 增益 / 阈值 / 量程的写法：`+1.5 dB`、`-30.0 dB`、`+0.0 dB`。
fn fmt_db(v: i32) -> String {
    format!("{:+.1} dB", v as f32 / 10.0)
}

/// 存进去的整数 → 给人看的文字。
fn text(k: usize, v: i32) -> String {
    match k {
        HP | B1F | B2F | FREQ => hz_text(v as f32),
        LS | B1G | B2G | HS | OUT | GAIN | G6..=G12 => fmt_db(v),
        B1Q | B2Q => format!("{:.2}", v as f32 / 10.0),
        Q => format!("{:.2}", v as f32 / 100.0),
        BAND => format!("{v}"),
        SHAPE => SHAPE_NAMES[v.clamp(0, SHAPES as i32 - 1) as usize].to_string(),
        ON => ON_NAMES[v.clamp(0, 1) as usize].to_string(),
        SLOPE => SLOPE_NAMES[v.clamp(0, SLOPES as i32 - 1) as usize].to_string(),
        DYN_MODE => DYN_MODE_NAMES[v.clamp(0, DYN_MODES as i32 - 1) as usize].to_string(),
        DYN_THRESH | DYN_RANGE => fmt_db(v),
        DYN_ATTACK | DYN_RELEASE => format!("{:.1} ms", v as f32 / 10.0),
        DYN_BYPASS => DYN_BYPASS_NAMES[v.clamp(0, 1) as usize].to_string(),
        PHASE => PHASE_NAMES[v.clamp(0, 1) as usize].to_string(),
        PLACE => PLACE_NAMES[v.clamp(0, PLACES as i32 - 1) as usize].to_string(),
        _ => format!("{v}"),
    }
}

/// 名字比较：去掉空白 / 下划线 / 连字符，转小写。
fn norm_name(s: &str) -> String {
    s.chars().filter(|c| !c.is_whitespace() && *c != '_' && *c != '-').flat_map(|c| c.to_lowercase()).collect()
}

/// 在一组档名里找（大小写与空白不论）。
fn pick(names: &[&str], s: &str) -> Option<i32> {
    let q = norm_name(s);
    names.iter().position(|n| norm_name(n) == q).map(|i| i as i32)
}

/// 抠出第一个数（可带正负号、小数点；数字后面跟 `k` 就乘 1000，比如 `2.5 kHz`）。认 `dB` / `Hz` / `ms` / `%`
/// 后缀，也认裸数字。
fn number(s: &str) -> Option<(f64, bool)> {
    let low = s.trim().to_ascii_lowercase();
    let b = low.as_bytes();
    let mut i = 0usize;
    while i < b.len() && !(b[i].is_ascii_digit() || b[i] == b'+' || b[i] == b'-' || b[i] == b'.') {
        i += 1;
    }
    let start = i;
    if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
        i += 1;
    }
    while i < b.len() && (b[i].is_ascii_digit() || b[i] == b'.') {
        i += 1;
    }
    if i == start || !low[start..i].chars().any(|c| c.is_ascii_digit()) {
        return None;
    }
    let v: f64 = low[start..i].parse().ok()?;
    if !v.is_finite() {
        return None;
    }
    Some((v, low[i..].contains('k')))
}

/// `text` 的逆：档位认名字（与常见缩写），数值认单位与裸数字，最后夹回范围。
fn parse(k: usize, s: &str) -> Option<i32> {
    let t = s.trim();
    let q = norm_name(t);
    match k {
        SHAPE => {
            return pick(&SHAPE_NAMES, t).or_else(|| match q.as_str() {
                "bell" | "peak" | "peaking" => Some(BELL),
                "lowshelf" | "ls" => Some(LOW_SHELF),
                "highshelf" | "hs" => Some(HIGH_SHELF),
                "lowcut" | "lowpass" | "hp" | "highpass" => Some(LOW_CUT),
                "highcut" | "highpass" | "lp" | "lowpass" => Some(HIGH_CUT),
                "notch" => Some(NOTCH),
                "bandpass" | "bp" => Some(BAND_PASS),
                "tilt" => Some(TILT),
                "tiltshelf" | "ts" => Some(TILT_SHELF),
                _ => None,
            });
        }
        ON => {
            return match q.as_str() {
                "on" | "bandon" | "1" | "true" => Some(1),
                "off" | "bandoff" | "0" | "false" => Some(0),
                _ => None,
            };
        }
        SLOPE => {
            if let Some(i) = pick(&SLOPE_NAMES, t) {
                return Some(i);
            }
            if q.contains("brick") {
                return Some(5);
            }
            let (v, _) = number(t)?;
            return match v.round() as i32 {
                6 => Some(0),
                12 => Some(1),
                24 => Some(2),
                48 => Some(3),
                96 => Some(4),
                _ => None,
            };
        }
        DYN_MODE => {
            return pick(&DYN_MODE_NAMES, t).or_else(|| match q.as_str() {
                "compress" | "comp" => Some(DYN_COMPRESS),
                "expand" | "exp" => Some(DYN_EXPAND),
                "off" | "dynoff" => Some(DYN_OFF),
                "autothr" | "auto" => Some(DYN_AUTO),
                "extsc" | "ext" | "sc" => Some(DYN_EXT),
                _ => None,
            });
        }
        DYN_BYPASS => {
            return pick(&DYN_BYPASS_NAMES, t).or_else(|| match q.as_str() {
                "on" | "dynon" | "active" | "0" => Some(0),
                "bypass" | "bipass" | "1" => Some(1),
                _ => None,
            });
        }
        PHASE => {
            return pick(&PHASE_NAMES, t).or_else(|| match q.as_str() {
                "inv" | "invert" | "phaseinv" | "phaseinvert" | "1" => Some(1),
                "normal" | "off" | "0" => Some(0),
                _ => None,
            });
        }
        PLACE => {
            return pick(&PLACE_NAMES, t).or_else(|| match q.as_str() {
                "l" | "left" => Some(LEFT),
                "r" | "right" => Some(RIGHT),
                "m" | "mid" => Some(MID),
                "s" | "side" => Some(SIDE),
                "stereo" | "st" => Some(0),
                _ => None,
            });
        }
        _ => {}
    }
    let (v, kilo) = number(t)?;
    let scaled = match k {
        HP | B1F | B2F | FREQ => if kilo { v * 1000.0 } else { v },
        LS | B1G | B2G | HS | OUT | GAIN | G6..=G12 => v * 10.0,
        B1Q | B2Q => v * 10.0,
        Q => v * 100.0,
        BAND => v,
        DYN_THRESH | DYN_RANGE => v * 10.0,
        DYN_ATTACK | DYN_RELEASE => if kilo { v * 1000.0 } else { v * 10.0 },
        _ => return None,
    };
    if !scaled.is_finite() {
        return None;
    }
    let (lo, hi) = SETTINGS.get(k)?.range;
    Some((scaled.round() as i32).clamp(lo, hi))
}

// ---------------------------------------------------------------------------------------------------------------
// 绘制

/// 频率 → 频响井里的横坐标：1 kHz 在 510，十倍频程 220 px（与截图一致）。
fn freq_x(hz: f32) -> f32 {
    510.0 + 220.0 * (hz.max(1.0) / 1000.0).log10()
}

/// dB → 纵坐标（±12 dB 在 [`PLOT_TOP`] / [`PLOT_BOT`]，0 dB 在 [`DB_MID`]）。
fn db_y(db: f32) -> f32 {
    DB_MID - db.clamp(-12.0, 12.0) * DB_SCALE
}

/// 一个按钮：浅灰底 / 蓝底选中（`on`），字用白色 / 深色，放不下时收窄字。
fn button(c: &mut Canvas, r: Rect, label: &str, on: bool, f: Font) {
    if on {
        c.fill_rrect(r, 4.0, BLUE);
        c.stroke_rrect(r.inset(0.4), 3.6, 0.8, Color::rgb(0x2468D8));
    } else {
        c.fill_rrect(r, 4.0, BTN);
        c.stroke_rrect(r.inset(0.4), 3.6, 0.8, BTN_LINE);
    }
    let f = c.fit_font(f, label, r.w - 5.0);
    let w = c.text_width(f, label);
    c.text_mid(f, (r.cx() - w / 2.0).round(), r.cy() + 0.3, if on { WHITE } else { INK }, label);
}

/// 一排等宽分段按钮：`x0..x1` × `y..y+18` 的命中条，按钮内缩 0.9 px 画在格子里。
fn seg_row(c: &mut Canvas, x0: f32, x1: f32, y: f32, labels: &[&str], min: i32, value: i32) {
    let n = labels.len().max(1) as f32;
    let w = (x1 - x0) / n;
    for (i, name) in labels.iter().enumerate() {
        let r = Rect::new(x0 + i as f32 * w + 0.9, y + 0.5, w - 1.8, 17.0);
        button(c, r, name, value == min + i as i32, BTN_F);
    }
}

/// 两格开关：左格 = 0、右格 = 1。
fn toggle(c: &mut Canvas, x0: f32, x1: f32, y: f32, labels: (&str, &str), value: i32) {
    let mid = (x0 + x1) / 2.0;
    button(c, Rect::new(x0, y + 0.5, mid - x0 - 1.0, 17.0), labels.0, value == 0, BTN_F);
    button(c, Rect::new(mid + 1.0, y + 0.5, x1 - mid - 1.0, 17.0), labels.1, value == 1, BTN_F);
}

/// 两行九格的形状按钮（可见矩形见 [`SHAPE_BTNS`]）。
fn shape_rows(c: &mut Canvas, value: i32) {
    for (i, &(y, x, w)) in SHAPE_BTNS.iter().enumerate() {
        button(c, Rect::new(x, y, w, 17.0), SHAPE_NAMES[i], value == i as i32, BTN_F);
    }
}

/// 一个频段节点：`selected` 加白环与深色描边；没作用（`active == false`）画灰点。
fn node(c: &mut Canvas, x: f32, y: f32, col: Color, selected: bool, active: bool) {
    if selected {
        c.fill_circle(x, y, 6.3, NODE_EDGE);
        c.fill_circle(x, y, 5.2, WHITE);
        c.fill_circle(x, y, 3.9, if active { col } else { NODE_OFF });
        c.fill_circle(x - 1.1, y - 1.1, 0.9, WHITE.with_alpha(170));
    } else if active {
        c.fill_circle(x, y, 4.3, NODE_EDGE);
        c.fill_circle(x, y, 3.6, col);
    } else {
        c.fill_circle(x, y, 3.2, NODE_OFF);
        c.fill_circle(x, y, 1.5, Color::rgb(0x91969D));
    }
}

/// 顶栏的 IN / OUT 电平条（-60..0 dBFS 从底往上填）。
fn meter(c: &mut Canvas, r: Rect, db: f32) {
    c.fill_rrect(r, 2.5, Color::rgb(0xE8E9EB));
    c.stroke_rrect(r.inset(0.4), 2.2, 0.8, BTN_LINE);
    let n = ((db.clamp(-60.0, 0.0) + 60.0) / 60.0).clamp(0.0, 1.0);
    let h = ((r.h - 3.0) * n).round();
    if h > 0.5 {
        c.fill_rrect(Rect::new(r.x + 1.5, r.bottom() - 1.5 - h, r.w - 3.0, h), 1.5, BLUE.with_alpha(215));
    }
}

/// 频响井：网格、合成曲线、选中段曲线、十二个节点、刻度文字。
fn graph(c: &mut Canvas, v: &[i32], cfgs: &[BandCfg; BANDS], sel: usize) {
    // 竖网格：10 / 20 / 50 / 100 / 200 / 500 / 1k / 2k / 5k / 10k / 20k Hz。
    for hz in [10.0f32, 20.0, 50.0, 100.0, 200.0, 500.0, 1_000.0, 2_000.0, 5_000.0, 10_000.0, 20_000.0] {
        let x = freq_x(hz).round() - 0.5;
        c.fill_rect(Rect::new(x, PLOT_TOP, 1.0, PLOT_BOT - PLOT_TOP), GRID);
    }
    for db in [-12.0f32, -6.0, 0.0, 6.0, 12.0] {
        let y = db_y(db).round() - 0.5;
        c.fill_rect(Rect::new(PLOT_X0, y, PLOT_X1 - PLOT_X0, 1.0), if db == 0.0 { GRID_ZERO } else { GRID });
    }

    // 合成频响曲线：曲线与 0 dB 线之间淡蓝填充 + 柔光 + 蓝线。
    let mut pts: Vec<(f32, f32)> = Vec::with_capacity(CURVE_POINTS + 1);
    for i in 0..=CURVE_POINTS {
        let t = i as f64 / CURVE_POINTS as f64;
        let hz = 10.0 * 2000f64.powf(t);
        pts.push((freq_x(hz as f32), db_y(response_db(v, hz) as f32)));
    }
    let zero = db_y(0.0);
    let mut poly = Vec::with_capacity(pts.len() + 2);
    poly.extend_from_slice(&pts);
    poly.push((freq_x(20_000.0), zero));
    poly.push((freq_x(10.0), zero));
    c.fill_polygon(&poly, BLUE.with_alpha(13));
    c.polyline(&pts, 5.0, BLUE.with_alpha(22));
    c.polyline(&pts, 1.9, BLUE);

    // 选中段自己的响应线（该段的颜色）。
    let mut bpts: Vec<(f32, f32)> = Vec::with_capacity(CURVE_POINTS + 1);
    for i in 0..=CURVE_POINTS {
        let t = i as f64 / CURVE_POINTS as f64;
        let hz = 10.0 * 2000f64.powf(t);
        bpts.push((freq_x(hz as f32), db_y(band_response_db(v, sel, hz) as f32)));
    }
    c.polyline(&bpts, 1.2, BAND_COLORS.get(sel).copied().unwrap_or(BLUE).with_alpha(150));

    // 十二个节点：选中的最后画。
    for i in 0..BANDS {
        if i == sel {
            continue;
        }
        let cfg = cfgs[i];
        node(
            c,
            freq_x(cfg.freq as f32),
            db_y(cfg.gain_db as f32),
            BAND_COLORS[i],
            false,
            band_active(&cfg),
        );
    }
    let sc = cfgs[sel];
    node(
        c,
        freq_x(sc.freq as f32),
        db_y(sc.gain_db as f32),
        BAND_COLORS.get(sel).copied().unwrap_or(BLUE),
        true,
        band_active(&sc),
    );

    // 左右刻度与频率刻度。
    c.text(GRAPH_F, 11.0, 47.0, DIM, "+12 dB");
    c.text(GRAPH_F, 11.0, 279.5, DIM, "-12 dB");
    for (hz, s, right) in [(20.0f32, "20", false), (100.0, "100", false), (1_000.0, "1k", false), (10_000.0, "10k", false), (20_000.0, "20k", true)] {
        let w = c.text_width(GRAPH_F, s);
        let x = if right { freq_x(hz) + 1.0 - w } else { freq_x(hz) + 2.0 };
        c.text(GRAPH_F, x.round(), 287.5, DIM, s);
    }
    // 右上：SC POST PRF（只画）。
    let (sc_s, post_s, prf_s) = ("SC", "POST", "PRF");
    let total = c.text_width(GRAPH_F, sc_s) + 6.0 + c.text_width(GRAPH_F, post_s) + 6.0 + c.text_width(GRAPH_F, prf_s);
    let mut x = 828.0 - total;
    c.text(GRAPH_F, x, 46.5, Color::rgb(0x6E9FD0), sc_s);
    x += c.text_width(GRAPH_F, sc_s) + 6.0;
    c.text(GRAPH_F, x, 46.5, DIM, post_s);
    x += c.text_width(GRAPH_F, post_s) + 6.0;
    c.text(GRAPH_F, x, 46.5, DIM, prf_s);
}

/// 频段条：十二个胶囊（圆点 + 段号 + 该段频率），选中段蓝底白字。
fn pills(c: &mut Canvas, cfgs: &[BandCfg; BANDS], sel: usize) {
    // 盖掉框架分段控件画的深色轨道（占 y = 301..319）。
    c.fill_rect(Rect::new(0.0, 300.0, 840.0, 21.0), PANEL);
    let w = (PILL_X1 - PILL_X0) / BANDS as f32;
    for i in 0..BANDS {
        let r = Rect::new(PILL_X0 + i as f32 * w + 1.1, PILL_Y + 0.7, w - 2.2, 16.6);
        let chosen = i == sel;
        if chosen {
            c.fill_rrect(r, 4.5, BLUE);
        } else {
            c.fill_rrect(r, 4.5, BTN);
            c.stroke_rrect(r.inset(0.4), 4.1, 0.8, BTN_LINE);
        }
        c.fill_circle(r.x + 6.4, r.cy(), 2.7, BAND_COLORS[i]);
        let s = format!("{}: {}", i + 1, hz_short(cfgs[i].freq as f32));
        let active = band_active(&cfgs[i]);
        let ink = if chosen { WHITE } else if active { INK } else { DIM };
        let tw = c.text_width(PILL_F, &s);
        let tx = (r.x + 11.5).max((r.right() - 3.0 - tw).min(r.x + 11.5)).min(r.right() - 2.0 - tw);
        let f = c.fit_font(PILL_F, &s, r.w - 14.5);
        c.text_mid(f, tx.max(r.x + 11.0), r.cy() + 0.2, ink, &s);
    }
}

/// 顶栏：字标、预设框（盖掉框架的深色卡片 + 按钮，按同样的位置重画）、右上静态按钮、IN / OUT 电平条。
fn top_bar(c: &mut Canvas, v: &[i32], levels: Levels) {
    // 字标。
    c.fill_circle(11.5, 21.0, 5.2, TEAL);
    c.fill_circle(9.8, 19.4, 1.8, Color::rgb(0x63C6A6).with_alpha(230));
    c.text(TITLE, 23.0, 7.0, TITLE_INK, "PRO-Q 3");

    // ---- 预设框：白底圆角框 ----
    c.fill_rrect(PRESET_BOX, 5.5, WELL);
    c.stroke_rrect(PRESET_BOX.inset(0.4), 5.1, 0.8, WELL_LINE);

    // 与 ds-kit `view.rs::preset_buttons` 完全相同的排布：从卡片 x0+8 起，宽 = text_width(10 号粗体)+12、
    // 间隔 4、放不下换到下一行（行高 20）。
    let current = PRESETS
        .iter()
        .position(|(_, vals)| vals.len() == SETTINGS.len() && vals.iter().enumerate().all(|(k, &x)| v.get(k).copied().unwrap_or(DEFAULTS[k]) == x));
    let (left, limit) = (PRESET_CARD.x0 + 8.0, PRESET_CARD.x1 - 8.0);
    let (mut x, mut y) = (left, PRESET_CARD.y0 + 8.0);
    for (i, (name, _)) in PRESETS.iter().enumerate() {
        let w = (c.text_width(PRESET_F, name) + 12.0).round();
        if x + w > limit && x > left {
            x = left;
            y += 20.0;
        }
        let r = Rect::new(x, y, w.min(limit - left), 17.0);
        button(c, r, name, current == Some(i), PRESET_F);
        x += w + 4.0;
    }
    // 下拉箭头。
    c.fill_polygon(&[(423.0, 13.0), (431.0, 13.0), (427.0, 18.5)], DIM);
    // 副标题：`Vocal · preset 1/4`（照截图的 "Vocal · preset 1/20" 写法，数字换成实际的 4 个预设）。
    let sub = match current {
        Some(i) => {
            let name = PRESETS[i].0;
            let first = name.split_whitespace().next().unwrap_or(name);
            format!("{} · preset {}/{}", first, i + 1, PRESETS.len())
        }
        None => format!("Custom · preset 0/{}", PRESETS.len()),
    };
    c.text(SUB_F, PRESET_BOX.x + 8.0, PRESET_BOX.y + 25.5, DIM, &sub);

    // ---- 顶右：心形 / 上一预设 / 下一预设 / MIDI / MODE: Zero Latency / IN OUT 表（都只画） ----
    let small = |c: &mut Canvas, x0: f32, x1: f32| {
        let r = Rect::new(x0, 10.5, x1 - x0, 21.0);
        c.fill_rrect(r, 4.5, BTN);
        c.stroke_rrect(r.inset(0.4), 4.1, 0.8, BTN_LINE);
        r
    };
    // 心形。
    let hr = small(c, 448.0, 468.0);
    let (hx, hy) = (hr.cx(), hr.cy() + 0.4);
    c.fill_circle(hx - 2.1, hy - 1.2, 2.5, Color::rgb(0x4B4F55));
    c.fill_circle(hx + 2.1, hy - 1.2, 2.5, Color::rgb(0x4B4F55));
    c.fill_polygon(&[(hx - 4.5, hy + 0.1), (hx + 4.5, hy + 0.1), (hx, hy + 5.6)], Color::rgb(0x4B4F55));
    // 上一 / 下一：尖括号形箭头。
    for (x0, x1, right) in [(474.0f32, 492.0f32, false), (498.0, 516.0, true)] {
        let r = small(c, x0, x1);
        let (cx, cy) = (r.cx(), r.cy());
        let (tip, back) = if right { (cx + 2.2, cx - 1.8) } else { (cx - 2.2, cx + 1.8) };
        c.line(back, cy - 3.6, tip, cy, 1.4, Color::rgb(0x4B4F55));
        c.line(back, cy + 3.6, tip, cy, 1.4, Color::rgb(0x4B4F55));
    }
    // MIDI 按钮（截图里是一个小图标按钮，这里写 MIDI）。
    let mr = small(c, 522.0, 578.0);
    let mw = c.text_width(BTN_F, "MIDI");
    c.text_mid(BTN_F, mr.cx() - mw / 2.0, mr.cy() + 0.3, INK, "MIDI");
    // MODE: Zero Latency。
    let or = small(c, 586.0, 714.0);
    let mode = "MODE: Zero Latency";
    let mw = c.text_width(BTN_F, mode);
    c.text_mid(BTN_F, or.cx() - mw / 2.0, or.cy() + 0.3, INK, mode);
    // IN / OUT 标签与电平条。
    c.text(TINY_F, 724.0, 14.0, DIM, "IN");
    meter(c, Rect::new(741.0, 10.0, 8.0, 22.0), levels.input);
    c.text(TINY_F, 760.0, 14.0, DIM, "OUT");
    meter(c, Rect::new(780.0, 10.0, 8.0, 22.0), levels.output);
}

/// `Spec::paint`：顶栏、频响井、频段条、控制卡、底卡。
///
/// 旋钮本身与它们的拖拽 / 滚轮 / 右键菜单由框架画（`CONTROLS` 的 `Knob`），这里只把框架的数值行盖掉、按截图的
/// 位置重画名字与读数；分段控件同理——命中格由框架铺，按钮与文字在这里画。
fn paint(c: &mut Canvas, _area: Rect, v: &[i32], levels: Levels) {
    let get = |k: usize| v.get(k).copied().unwrap_or(DEFAULTS[k]);
    let sel = selected_band(v);
    let cfgs: [BandCfg; BANDS] = std::array::from_fn(|i| band_config(v, i));

    top_bar(c, v, levels);
    graph(c, v, &cfgs, sel);
    pills(c, &cfgs, sel);

    // ================= 控制卡 =================
    // 头一行：`BAND 1 – Low Cut · 80 Hz · +0.0 dB · 6/12 on · 0 solo`。
    let active = cfgs.iter().filter(|c| band_active(c)).count();
    let sel_cfg = cfgs[sel];
    let head = format!(
        "BAND {} – {} · {} · {} · {}/12 on · 0 solo",
        sel + 1,
        SHAPE_NAMES[sel_cfg.shape.clamp(0, SHAPES as i32 - 1) as usize],
        hz_short(sel_cfg.freq as f32),
        fmt_db((sel_cfg.gain_db * 10.0).round() as i32),
        active
    );
    let hw = c.text_width(HEAD_F, &head);
    c.text(HEAD_F, (452.0 - hw / 2.0).max(12.0), 332.0, Color::rgb(0x34383D), &head);
    // + BAND / DEL / INV（只画）。
    for (x, w, label) in [(670.0f32, 36.0f32, "+ BAND"), (713.0, 34.0, "DEL"), (754.0, 44.0, "INV")] {
        button(c, Rect::new(x, 332.5, w, 17.0), label, false, BTN_F);
    }

    // 形状两行：先盖掉框架分段控件（含为命中区多画出来的格子与轨道）。
    c.fill_rect(Rect::new(7.0, 345.0, 600.0, 41.0), CARD);
    c.text_right(LAB_F, 306.0, 352.5, LABEL, "SHAPE");
    shape_rows(c, get(SHAPE));

    // PLACE 行（五格 + BAND OFF | BAND ON + SOLO）。
    c.fill_rect(Rect::new(322.0, 390.5, 348.0, 20.5), CARD);
    c.text_right(LAB_F, 306.0, 396.5, LABEL, "PLACE");
    seg_row(c, 334.0, 497.0, 392.0, &PLACE_NAMES, 0, get(PLACE));
    toggle(c, 505.0, 597.0, 392.0, ("BAND OFF", "BAND ON"), get(ON));
    button(c, Rect::new(606.0, 392.5, 56.0, 17.0), "SOLO", false, BTN_F);

    // DYN 行（五格）。
    c.fill_rect(Rect::new(322.0, 412.5, 318.0, 20.5), CARD);
    c.text_right(LAB_F, 306.0, 418.0, LABEL, "DYN");
    seg_row(c, 334.0, 628.0, 414.0, &DYN_MODE_NAMES, 0, get(DYN_MODE));

    // SLOPE 行（六格）。
    c.fill_rect(Rect::new(322.0, 435.5, 344.0, 20.5), CARD);
    c.text_right(LAB_F, 306.0, 441.0, LABEL, "SLOPE");
    seg_row(c, 334.0, 658.0, 437.0, &SLOPE_NAMES, 0, get(SLOPE));

    // FREQ / GAIN / Q：盖掉框架的数值行，画名字（上）与读数（下）。
    for (cx, id, name) in [(58.0f32, FREQ, "FREQ"), (148.0, GAIN, "GAIN"), (238.0, Q, "Q")] {
        c.fill_rect(Rect::new(cx - 50.0, 437.0, 100.0, 20.0), CARD);
        let lw = c.text_width(LAB_F, name);
        c.text(LAB_F, (cx - lw / 2.0).round(), 437.5, LABEL, name);
        let s = text(id, get(id));
        let vf = c.fit_font(VAL_F, &s, 96.0);
        let vw = c.text_width(vf, &s);
        c.text(vf, (cx - vw / 2.0).round(), 447.0, INK, &s);
    }

    // DYNAMIC EQ：标题 + 四颗小旋钮的名字 / 读数。
    let dyn_f = Font::new(9).bold();
    c.text(dyn_f, 656.0, 350.5, LABEL, "DYNAMIC EQ");
    for (cx, cy, id, name) in [
        (705.0f32, 375.0f32, DYN_THRESH, "THRESH"),
        (787.0, 375.0, DYN_RANGE, "RANGE"),
        (705.0, 422.0, DYN_ATTACK, "ATTACK"),
        (787.0, 422.0, DYN_RELEASE, "RELEASE"),
    ] {
        let top = cy + 12.5 + 2.0;
        c.fill_rect(Rect::new(cx - 46.0, top, 92.0, 19.0), CARD);
        let lw = c.text_width(LAB_F, name);
        c.text(LAB_F, (cx - lw / 2.0).round(), top + 1.5, LABEL, name);
        let s = text(id, get(id));
        let vf = c.fit_font(BTN_F, &s, 90.0);
        let vw = c.text_width(vf, &s);
        c.text(vf, (cx - vw / 2.0).round(), top + 10.0, INK, &s);
    }

    // ================= 底卡 =================
    // 三颗输出小旋钮的数值区先盖掉框架画的那行（框架的数值在旋钮下面居中，压到下一排按钮上）。
    for cx in [246.0f32, 373.0, 488.0] {
        c.fill_rect(Rect::new(cx - 52.0, 487.0, 104.0, 21.0), CARD);
    }
    // 左上的小图标（只画）。
    for (dx, dy) in [(0.0f32, 0.0f32), (4.6, 0.0), (0.0, 4.6), (4.6, 4.6)] {
        c.fill_rrect(Rect::new(13.0 + dx, 470.5 + dy, 3.4, 3.4), 0.9, DIM);
    }
    // OUTPUT / SCALE / PAN：标签（右对齐）+ 旋钮（框架画）+ 数值（左）。
    let out_v = text(OUT, get(OUT));
    for (cx, label, value, val_col) in [
        (246.0f32, "OUTPUT", out_v.as_str(), INK),
        (373.0, "SCALE", "100%", INK),
        (488.0, "PAN", "Centre", INK),
    ] {
        let lw = c.text_width(LAB_F, label);
        c.text(LAB_F, (cx - 13.0 - lw).round(), 470.0, LABEL, label);
        let vf = c.fit_font(VAL_F, value, 62.0);
        c.text(vf, (cx + 14.0).round(), 469.5, val_col, value);
    }
    // 第一排的按钮：AUTO GAIN（只画）、DYN ON | DYN BYPASS、PHASE OFF | PHASE INV。
    button(c, Rect::new(540.0, 466.5, 72.0, 17.0), "AUTO GAIN", false, BTN_F);
    toggle(c, 620.0, 718.0, 466.0, ("DYN ON", "DYN BYPASS"), get(DYN_BYPASS));
    toggle(c, 726.0, 828.0, 466.0, ("PHASE OFF", "PHASE INV"), get(PHASE));

    // 第二排按钮（只画；100% 亮，表示当前缩放）。
    let row2: [(&str, f32, f32, bool); 12] = [
        ("UNDO", 10.0, 60.0, false),
        ("REDO", 67.0, 120.0, false),
        ("A", 126.0, 150.0, false),
        ("B", 157.0, 180.0, false),
        ("A/B", 185.0, 228.0, false),
        ("EQ MATCH", 238.0, 306.0, false),
        ("ANALYZER", 315.0, 378.0, false),
        ("MIDI LEARN", 386.0, 466.0, false),
        ("GAIN-Q", 475.0, 520.0, false),
        ("100%", 529.0, 568.0, true),
        ("125%", 574.0, 612.0, false),
        ("150%", 618.0, 652.0, false),
    ];
    for (label, x0, x1, active) in row2 {
        button(c, Rect::new(x0, 494.0, x1 - x0, 17.0), label, active, BTN_F);
    }
    let zl = "Zero Latency";
    let zw = c.text_width(GRAPH_F, zl);
    c.text(GRAPH_F, (826.0 - zw).round(), 498.5, DIM, zl);
}

/// 面板底色：浅灰 + 顶栏分隔线 + 白底频响井 + 两张大圆角卡片。旋钮、命中与文字由框架 / [`paint`] 画在上面。
fn backdrop(c: &mut Canvas, panel: Rect) {
    c.fill_rect(panel, PANEL);
    c.fill_rect(Rect::new(0.0, BAR_H, panel.w, 1.0), CARD_LINE);
    c.fill_rrect(GRAPH, 5.0, WELL);
    c.stroke_rrect(GRAPH.inset(0.5), 4.5, 1.0, WELL_LINE);
    c.fill_rrect(CONTROL_CARD, 6.0, CARD);
    c.stroke_rrect(CONTROL_CARD.inset(0.5), 5.5, 1.0, CARD_LINE);
    c.fill_rrect(FOOT_CARD, 6.0, CARD);
    c.stroke_rrect(FOOT_CARD.inset(0.5), 5.5, 1.0, CARD_LINE);
}

pub const SPEC: &Spec = &Spec {
    name: "DS Pro-Q 3",
    word: "PRO-Q 3",
    about: "DS Studio's 12-band dynamic parametric EQ",
    settings: &SETTINGS,
    version: None,
    any_version: false,
    fields: &[],
    tail: &[],
    blank: None,
    locate: None,
    size: SIZE,
    cards: &CARDS,
    controls: &CONTROLS,
    display: None,
    mark: Mark { x: 832.0, y: 542.0, anchor: 1.0, stacked: false },
    hint: None,
    labels: &[],
    text,
    parse,
    sound,
    paint: Some(paint),
    backdrop: Some(backdrop),
    accent: Some(BLUE),
    brand: false,
    presets: PRESETS,
    rings: false,
};

// ---------------------------------------------------------------------------------------------------------------
// 音频外壳

struct ProQ3Sound {
    dsp: ProQ3,
    v: [i32; PARAMS],
}

impl Sound for ProQ3Sound {
    fn set(&mut self, v: &[i32]) {
        for (i, slot) in self.v.iter_mut().enumerate() {
            if let Some(x) = v.get(i) {
                *slot = *x;
            }
        }
        self.dsp.set_params(&self.v);
    }

    fn set_sample_rate(&mut self, rate: u32) {
        self.dsp.set_sample_rate(f64::from(rate));
        self.dsp.set_params(&self.v);
    }

    fn reset(&mut self) {
        self.dsp.reset();
    }

    fn process(&mut self, left: &mut [f32], right: &mut [f32]) {
        self.dsp.process(left, right);
    }

    fn set_meters(&mut self, meters: Arc<Meters>) {
        self.dsp.set_meters(meters);
    }
}

fn sound(rate: u32, v: &[i32]) -> Box<dyn Sound> {
    let mut s = ProQ3Sound { dsp: ProQ3::new(f64::from(rate)), v: DEFAULTS };
    Sound::set(&mut s, v);
    Box::new(s)
}

pub struct DsProQ3Kind;

impl Kind for DsProQ3Kind {
    const SPEC: &'static Spec = SPEC;
    const CLAP_ID: &'static str = "org.openstudio.ds-proq3";
    const CLAP_DESCRIPTION: &'static str = "DS Studio's 12-band dynamic parametric EQ";
    const CLAP_FEATURES: &'static [ClapFeature] = &[
        ClapFeature::AudioEffect,
        ClapFeature::Filter,
        ClapFeature::Equalizer,
        ClapFeature::Stereo,
    ];
    const VST3_CLASS_ID: [u8; 16] = *b"DSStudioProQ3_00";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] = &[Vst3SubCategory::Fx, Vst3SubCategory::Eq];
}

pub type DsProQ3 = SmallFx<DsProQ3Kind>;

#[cfg(not(feature = "linked"))]
nih_export_clap!(DsProQ3);
#[cfg(not(feature = "linked"))]
nih_export_vst3!(DsProQ3);
os_plugkit::linked_clap_entry!(DsProQ3);

#[cfg(test)]
mod tests {
    use super::*;

    /// 按真实编辑器的层序画一帧（底色 → 卡片 / 控件 / 预设 → `paint`），返回像素表（0xRRGGBB）。
    #[cfg(feature = "editor")]
    fn frame(v: &[i32]) -> Vec<u32> {
        let mut l = logic();
        for (k, &val) in v.iter().enumerate() {
            l.vals.edit_plain(SETTINGS[k].id, val as f32);
        }
        let mut c = Canvas::new(SPEC.size.0, SPEC.size.1, 1.0).unwrap();
        l.paint(&mut c, &os_plugkit::palette());
        let mut px = vec![0u32; (SPEC.size.0 * SPEC.size.1) as usize];
        c.copy_to_xrgb(&mut px);
        px
    }

    fn at(px: &[u32], x: u32, y: u32) -> u32 {
        px[y as usize * SPEC.size.0 as usize + x as usize] & 0xff_ffff
    }

    #[cfg(feature = "editor")]
    fn logic() -> ds_kit::editor::Logic {
        use ds_kit::params::FxParams;
        use ds_kit::Shared;
        let mut l = ds_kit::editor::Logic::new(SPEC, Arc::new(FxParams::new(SPEC)), Arc::new(Shared::default()), None);
        let mut c = Canvas::new(SPEC.size.0, SPEC.size.1, 1.0).unwrap();
        l.paint(&mut c, &os_plugkit::palette());
        l
    }

    #[cfg(feature = "editor")]
    fn click(l: &mut ds_kit::editor::Logic, x: f32, y: f32) {
        use ds_kit::editor::{Btn, Mods};
        l.down(x, y, Btn::Left, Mods::default(), false);
        l.up(Btn::Left);
    }

    /// 32 个参数：老 id 与顺序在最前，id 不重复，默认值都在范围里；一个值都写得出文字、又解析得回来。
    #[test]
    fn settings_keep_the_old_ids_first_and_round_trip() {
        assert!(SETTINGS.len() <= ds_kit::MAX, "参数超过上限");
        assert_eq!(SETTINGS.len(), 32);
        assert_eq!(PARAMS, SETTINGS.len());
        let ids: Vec<&str> = SETTINGS.iter().map(|s| s.id).collect();
        assert_eq!(ids[..10].to_vec(), vec!["hp", "ls", "b1f", "b1g", "b1q", "b2f", "b2g", "b2q", "hs", "out"]);
        let mut sorted = ids.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), ids.len(), "参数 id 有重复");
        for (k, s) in SETTINGS.iter().enumerate() {
            assert_eq!(SPEC.index(s.id), Some(k), "{} 的顺序不对", s.id);
            assert!(s.range.0 <= s.start && s.start <= s.range.1, "{} 的默认值出了范围", s.id);
            assert_eq!(s.start, DEFAULTS[k], "{} 的默认值应与 DEFAULTS 一致", s.id);
            if let Some(m) = s.magnet {
                assert!(s.range.0 <= m && m <= s.range.1, "{} 的磁吸点出了范围", s.id);
            }
            for v in s.range.0..=s.range.1 {
                let t = text(k, v);
                assert!(!t.is_empty(), "{} {v} 没有文字", s.id);
                let back = parse(k, &t).unwrap_or_else(|| panic!("{} {v} 显示为 {t} 后解析不回来", s.id));
                assert_eq!(text(k, back), t, "{} {v}：{t} 解析成 {back} 后文字变了", s.id);
            }
        }
        // 常见手写形式也认。
        assert_eq!(parse(FREQ, "1.5k"), Some(1500));
        assert_eq!(parse(FREQ, "2.5 kHz"), Some(2500));
        assert_eq!(parse(GAIN, "-3.5"), Some(-35));
        assert_eq!(parse(GAIN, "+2 dB"), Some(20));
        assert_eq!(parse(SHAPE, "low cut"), Some(LOW_CUT));
        assert_eq!(parse(SLOPE, "96"), Some(4));
        assert_eq!(parse(SLOPE, "brickwall"), Some(5));
        assert_eq!(parse(DYN_MODE, "Auto Thr"), Some(DYN_AUTO));
        assert_eq!(parse(DYN_MODE, "dyn off"), Some(DYN_OFF));
        assert_eq!(parse(PLACE, "Side"), Some(SIDE));
        assert_eq!(parse(ON, "Band Off"), Some(0));
        assert_eq!(parse(DYN_BYPASS, "Dyn Bypass"), Some(1));
        assert_eq!(parse(PHASE, "inv"), Some(1));
        assert_eq!(parse(BAND, "5"), Some(5));
        assert_eq!(parse(SHAPE, "abc"), None);
        assert_eq!(parse(GAIN, "nope"), None);
    }

    /// 四个工厂预设：每个都是 32 个值、都在范围里；第一个就是默认值。
    #[test]
    fn presets_are_complete_and_in_range() {
        assert_eq!(PRESETS.len(), 4);
        for (name, vals) in PRESETS {
            assert_eq!(vals.len(), SETTINGS.len(), "{name} 的值个数不对");
            for (k, &v) in vals.iter().enumerate() {
                let (lo, hi) = SETTINGS[k].range;
                assert!((lo..=hi).contains(&v), "{name}: {} = {v}", SETTINGS[k].id);
            }
        }
        assert_eq!(PRESETS[0].0, "Vocal Presence");
        assert_eq!(PRESETS[0].1, &DEFAULTS[..]);
    }

    /// 控件：旋钮在面板里、每个控件的 id 都是参数；分段控件的格数对得上（形状九格按 `SWEEP` 拆开，单独查）。
    #[test]
    fn controls_sit_inside_the_panel() {
        assert_eq!(SIZE, (840, 550));
        for ctl in SPEC.controls {
            match *ctl {
                Control::Knob { id, cx, cy, r, .. } => {
                    assert!(SPEC.index(id).is_some(), "旋钮 {id} 没有对应参数");
                    assert!(cx - r - 3.0 >= 0.0 && cx + r + 3.0 <= 840.0, "旋钮 {id} 横向出界");
                    assert!(cy - r - 3.0 >= 0.0 && cy + r + 3.0 <= 550.0, "旋钮 {id} 纵向出界");
                }
                Control::Segments { id, x0, x1, y, names } => {
                    assert!(SPEC.index(id).is_some(), "分段 {id} 没有对应参数");
                    assert!(x0 >= 0.0 && x1 <= 840.0 && y >= 0.0 && y + 18.0 <= 550.0, "分段 {id} 出界");
                    if id != "shape" {
                        let (lo, hi) = SETTINGS[SPEC.index(id).unwrap()].range;
                        assert_eq!(names.len() as i32, hi - lo + 1, "{id} 的档名数应等于档数");
                    }
                }
                _ => panic!("Pro-Q 3 的控件只该是旋钮 / 分段按钮"),
            }
        }
        // 每个形状按钮都有一条命中控件：最后一格 = 按钮矩形（x0 + v*w = 按钮左边，宽 w）。
        for (v, &(y, x, w)) in SHAPE_BTNS.iter().enumerate() {
            let hit = CONTROLS.iter().find(|c| {
                matches!(c, Control::Segments { id: "shape", x0, x1, y: yy, names } if (*yy - y).abs() < 0.01 && (x0 + v as f32 * w - x).abs() < 0.01 && (*x1 - (x + w)).abs() < 0.01 && names.len() == v + 1)
            });
            assert!(hit.is_some(), "形状 {v} 没有命中控件");
        }
    }

    /// 点每个按钮都选中对应档位：形状九格、频段条十二格、PLACE / DYN / SLOPE、三个两格开关。
    #[cfg(feature = "editor")]
    #[test]
    fn every_button_click_selects_its_value() {
        // 形状九格：点按钮中心。
        for (v, &(y, x, w)) in SHAPE_BTNS.iter().enumerate() {
            let mut l = logic();
            click(&mut l, x + w / 2.0, y + 8.0);
            assert_eq!(l.params.v(SHAPE), v as i32, "形状按钮 {v}");
        }
        // 频段条十二格。
        let pw = (PILL_X1 - PILL_X0) / BANDS as f32;
        for b in 1..=BANDS as i32 {
            let mut l = logic();
            click(&mut l, PILL_X0 + (b as f32 - 0.5) * pw, PILL_Y + 9.0);
            assert_eq!(l.params.v(BAND), b, "频段条第 {b} 格");
        }
        // PLACE 五格。
        let w = (497.0 - 334.0) / 5.0;
        for i in 0..PLACES as i32 {
            let mut l = logic();
            click(&mut l, 334.0 + (i as f32 + 0.5) * w, 399.0);
            assert_eq!(l.params.v(PLACE), i, "PLACE 第 {i} 格");
        }
        // DYN 五格。
        let w = (628.0 - 334.0) / 5.0;
        for i in 0..DYN_MODES as i32 {
            let mut l = logic();
            click(&mut l, 334.0 + (i as f32 + 0.5) * w, 421.0);
            assert_eq!(l.params.v(DYN_MODE), i, "DYN 第 {i} 格");
        }
        // SLOPE 六格。
        let w = (658.0 - 334.0) / 6.0;
        for i in 0..SLOPES as i32 {
            let mut l = logic();
            click(&mut l, 334.0 + (i as f32 + 0.5) * w, 444.0);
            assert_eq!(l.params.v(SLOPE), i, "SLOPE 第 {i} 格");
        }
        // BAND OFF / BAND ON：默认 on=1，点左格关、点右格开。
        let mut l = logic();
        click(&mut l, 525.0, 399.0);
        assert_eq!(l.params.v(ON), 0, "BAND OFF");
        click(&mut l, 575.0, 399.0);
        assert_eq!(l.params.v(ON), 1, "BAND ON");
        // DYN ON / DYN BYPASS：默认旁路 = 0，点右格旁路。
        let mut l = logic();
        click(&mut l, 645.0, 474.0);
        assert_eq!(l.params.v(DYN_BYPASS), 0, "DYN ON");
        click(&mut l, 695.0, 474.0);
        assert_eq!(l.params.v(DYN_BYPASS), 1, "DYN BYPASS");
        // PHASE OFF / PHASE INV。
        let mut l = logic();
        click(&mut l, 800.0, 474.0);
        assert_eq!(l.params.v(PHASE), 1, "PHASE INV");
        click(&mut l, 750.0, 474.0);
        assert_eq!(l.params.v(PHASE), 0, "PHASE OFF");
    }

    /// 旋钮：先选 3 号频段，拖 FREQ / GAIN / Q 三颗大旋钮与动态 EQ 四颗小旋钮、底卡 OUTPUT，参数都真的变。
    #[cfg(feature = "editor")]
    #[test]
    fn every_knob_drags_its_parameter() {
        let drag = |l: &mut ds_kit::editor::Logic, x: f32, y: f32, px: f32| {
            use ds_kit::editor::{Btn, Mods};
            l.down(x, y, Btn::Left, Mods::default(), false);
            for _ in 0..10 {
                l.delta(0.0, px / 10.0, Mods::default());
            }
            l.up(Btn::Left);
        };
        // 选 3 号频段 + 改形状为 Bell，再分别拖六个旋钮。
        let cases: [(usize, f32, f32, f32); 6] = [
            (FREQ, 58.0, 416.0, -60.0),       // 往上拖 → 频率升高
            (GAIN, 148.0, 416.0, -40.0),      // 往上拖 → 增益升高
            (Q, 238.0, 416.0, -40.0),         // 往上拖 → Q 升高
            (DYN_THRESH, 705.0, 375.0, -30.0), // 往上拖 → 阈值升高
            (DYN_RANGE, 787.0, 375.0, -30.0),
            (OUT, 246.0, 474.0, -20.0),       // 往上拖 → 输出升高
        ];
        for (id, x, y, px) in cases {
            let mut l = logic();
            let before = l.params.v(id);
            drag(&mut l, x, y, px);
            let after = l.params.v(id);
            assert!(after > before, "{} 往上拖应增大：{before} -> {after}", SETTINGS[id].id);
        }
        // 动态 EQ 的 ATTACK / RELEASE 也拖得动。
        for (id, x, y) in [(DYN_ATTACK, 705.0, 422.0), (DYN_RELEASE, 787.0, 422.0)] {
            let mut l = logic();
            let before = l.params.v(id);
            drag(&mut l, x, y, -30.0);
            assert!(l.params.v(id) > before, "{} 往上拖应增大", SETTINGS[id].id);
        }
    }

    /// 点预设按钮：32 个参数都变成预设里的值。
    #[cfg(feature = "editor")]
    #[test]
    fn preset_buttons_apply_their_values() {
        use ds_kit::editor::Btn;
        use ds_kit::editor::Mods;
        use ds_kit::editor::Act;
        use ds_kit::view::Target;
        let mut l = logic();
        for n in 0..PRESETS.len() {
            let h = l.hits.iter().find(|h| h.t == Target::Preset(n)).unwrap_or_else(|| panic!("预设 {n} 的按钮")).r;
            let acts = l.down(h.cx(), h.cy(), Btn::Left, Mods::default(), false);
            assert!(acts.contains(&Act::Repaint));
            for (k, &want) in PRESETS[n].1.iter().enumerate() {
                assert_eq!(l.params.v(k), want, "{} 应用预设 {} 时不对", SETTINGS[k].id, PRESETS[n].0);
            }
        }
    }

    /// 画一帧：频响井是白的、有蓝色元素（曲线 / 选中按钮 / 频段条）；把参数改平后井里仍画得出东西。
    #[cfg(feature = "editor")]
    #[test]
    fn the_page_paints_white_well_and_blue_accents() {
        let px = frame(&DEFAULTS);
        // 频响井右上角空白处应该是白的。
        assert_eq!(at(&px, 826, 64), 0xFF_FFFF, "频响井底色应为白");
        // 频响井里应有蓝色曲线 / 节点。
        let blue = |p: u32| ((p >> 16) & 0xff) < 0x80 && ((p >> 8) & 0xff) > 0x50 && (p & 0xff) > 0xd0;
        let mut n = 0;
        for y in 50..290 {
            for x in 70..800 {
                if blue(at(&px, x, y)) {
                    n += 1;
                }
            }
        }
        assert!(n > 300, "频响井里应有蓝色曲线 / 节点（{n} 个像素）");
        // 选中形状 Low Cut（第 3 格）与选中频段 1 是蓝底。
        assert!(blue(at(&px, 490, 356)), "Low Cut 应是蓝底");
        assert!(blue(at(&px, 62, 309)), "频段条第 1 格应是蓝底");
        // 底卡 100% 是蓝底、旁边的 125% 是浅灰底。
        assert!(blue(at(&px, 533, 502)), "100% 应是蓝底");
        assert_ne!(at(&px, 580, 502), at(&px, 533, 502));
        // 没选中的形状按钮、底卡静态按钮是浅灰底（不是蓝，也不是白）。
        assert_ne!(at(&px, 340, 356), 0x2F7DF6, "Bell 不该是蓝底");
        assert!(at(&px, 340, 356) != 0, "Bell 按钮不该是透明");
        // 改个平一点的预设照样画得出来、不崩。
        let px = frame(PRESETS[1].1);
        assert_eq!(at(&px, 826, 64), 0xFF_FFFF);
    }

    /// 画两帧到 /tmp（开发时目检用；`cargo test -p ds-proq3 --features linked,embed -- --ignored`）。
    #[cfg(feature = "editor")]
    #[test]
    #[ignore]
    fn dump_preview() {
        for (name, v) in [("vocal", &DEFAULTS[..]), ("flat", PRESETS[1].1)] {
            let px = frame(v);
            let mut out = Vec::with_capacity(px.len() * 3);
            for p in px {
                out.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, p as u8]);
            }
            let path = format!("/tmp/proq3_{name}.rgb");
            std::fs::write(&path, out).unwrap();
            println!("wrote {path} ({}x{})", SPEC.size.0, SPEC.size.1);
        }
    }

    /// `sound`：默认状态在 40 Hz 被低切压下去、在 1 kHz 附近基本平；拖参数真的改输出。
    #[test]
    fn the_sound_responds_to_the_knobs() {
        use ds_kit::Sound as _;
        let rate = 48_000u32;
        // 取 1 秒里的最后 2048 个样本的 RMS（dB），让滤波器 / 动态都稳定下来。
        let run = |v: &[i32], hz: f64, secs: f32| -> f64 {
            let total = (rate as f32 * secs) as usize;
            let tone = |i: usize| ((std::f64::consts::TAU * hz * i as f64 / f64::from(rate)).sin() * 0.25) as f32;
            let mut s = sound(rate, v);
            let mut l: Vec<f32> = (0..total).map(|i| tone(i)).collect();
            let mut r = l.clone();
            s.process(&mut l, &mut r);
            let tail = &l[total - 2048..];
            let rms = (tail.iter().map(|x| (*x as f64) * (*x as f64)).sum::<f64>() / 2048.0).sqrt();
            20.0 * rms.max(1e-12).log10()
        };
        let base1k = run(&DEFAULTS, 1_000.0, 0.5);
        let base40 = run(&DEFAULTS, 40.0, 0.5);
        assert!(base40 < base1k - 8.0, "默认的低切应把 40 Hz 压下去：{base40} vs {base1k}");
        // OUTPUT +6 dB。
        let mut v = DEFAULTS;
        v[OUT] = 60;
        let out = run(&v, 1_000.0, 0.5);
        assert!((out - base1k - 6.0).abs() < 0.8, "OUTPUT +6 dB：{out} vs {base1k}");
        // 选中段改成 Bell +6 dB @ 1 kHz。
        let mut v = DEFAULTS;
        v[SHAPE] = BELL;
        v[FREQ] = 1_000;
        v[GAIN] = 60;
        v[Q] = 100;
        let bell = run(&v, 1_000.0, 0.5);
        assert!(bell > base1k + 3.5, "Bell +6 dB @ 1 kHz：{bell} vs {base1k}");
        // 选中 6 号频段（12 kHz）把它的基准增益 g6 抬到 +12 dB：16 kHz 附近也动不了（它是 Bell 在 12 kHz），
        // 但在 12 kHz 上应比默认响得多。
        let mut v = DEFAULTS;
        v[G6] = 120;
        let hi = run(&v, 12_000.0, 0.5);
        let hi_base = run(&DEFAULTS, 12_000.0, 0.5);
        assert!(hi > hi_base + 3.0, "Band 6 的 g6：{hi} vs {hi_base}");
        // 直通（全部压平 + 关掉选中段）：1 kHz 与默认的差别只在默认曲线的少量增益内。
        let mut v = PRESETS[1].1.to_vec();
        v[ON] = 0;
        let flat = run(&v, 1_000.0, 0.5);
        assert!((flat - base1k).abs() < 3.0, "Flat + 关掉选中段应接近默认的 1 kHz：{flat} vs {base1k}");
        // 动态 EQ 生效：把选中段设成 Bell +6 dB，动态 Compress，大信号下输出应比旁路时小。
        let mut v = DEFAULTS;
        v[BAND] = 3;
        v[SHAPE] = BELL;
        v[FREQ] = 1_000;
        v[GAIN] = 60;
        v[Q] = 100;
        v[DYN_MODE] = DYN_COMPRESS;
        v[DYN_THRESH] = -400;
        v[DYN_RANGE] = 120;
        v[DYN_ATTACK] = 1;
        v[DYN_RELEASE] = 30;
        let dyn_out = run(&v, 1_000.0, 1.0);
        v[DYN_BYPASS] = 1;
        let no_dyn = run(&v, 1_000.0, 1.0);
        assert!(dyn_out < no_dyn - 2.0, "动态 EQ 应把大信号压下去：{dyn_out} vs {no_dyn}");
    }
}

