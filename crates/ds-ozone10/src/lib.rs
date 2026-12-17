//! DS Ozone 10：DS Studio 手机版的母带链，页面照 Ozone 10 的界面重画。
//!
//! 面板 **840×520**（原版截图约 1847×1131，按 0.455 / 0.46 缩下来），从上到下：
//!
//! * 标题带：左边 Ozone 字标 + ADVANCED；中间 PRESET 框（框架把三个工厂预设的按钮画在框里，默认「Default」）；
//!   右边两颗小旋钮（MASTER GAIN / MAKEUP，读数就是截图里那两个 +0.0 dB）；
//! * 一排四张模块卡（Equalizer / Dynamics / Imager / Maximizer）：电源点、名字、`s ≡ ×` 角标、右边的滚动条，
//!   每张卡里是该模块自己的旋钮（EQ 是 MIX，动态是 THR / RATIO / ATK / REL，声场是 WIDTH，限幅是 CEIL / THR）；
//! * 大 EQ 图：dB 网格（+12…-12，右侧标数）、8 个频段的节点（B1 60 Hz … B8 12 kHz）、白色频响曲线与曲线下的
//!   蓝色填充、底部 60 Hz…10 kHz 的频率刻度；
//! * 频段条：8 个格子，B1 由 `hp`（高通频点）与 B1 的增益驱动，B2..B8 是固定频点 + 每格一颗小旋钮（增益），
//!   格子顶上是「B1 · 60 Hz」这种频率；
//! * 下排：FREQ / GAIN / Q 三颗旋钮（B1 与共用的 Q）、TYPE / MODE / PHASE 三排分段按钮、OUT 旋钮；
//!   左下是 IN / OUT 的 LUFS 读数；
//! * 右边窄条：I/O 电平表（Peak / LUFS 读数、dB 刻度、IN / OUT 增益）、MODE / PRESET 两个读数框、
//!   BYPASS / GAIN MATCH / Off（抖动）/ ΔOFF（Δ 监听）四颗按钮、GR 条、以及「Dither applies after the Maximizer.」。
//!
//! 参数共 28 个（[`ds_kit::MAX`] 是 32），前 10 个保持旧版（146 版）的 id 与顺序，老工程读进来还是那批值：
//! `hp`、`eql`、`eqm`、`eqh`、`thresh`、`ratio`、`width`、`ceiling`、`dither`、`mix`；后面追加 `b1` / `b3` / `b5` /
//! `b6` / `b7`（另外五段的增益）、`q`、`atk`、`rel`、`mthr`、`output`、`makeup`、`gain`、`phase`、`mode`、`type`、
//! `gmatch`、`delta`、`bypass`。DSP 见 [`dsp`]：8 段 biquad 真的按段的频点 / 增益跑，三段压缩、M/S 宽度、前视限幅、
//! 抖动、Δ 监听与增益匹配都接上了参数。

mod dsp;

use std::sync::Arc;

use ds_kit::{Card, Control, Kind, Levels, Mark, Meters, Setting, SmallFx, Sound, Spec, SILENT};
use nih_plug::prelude::*;
use os_ui::kit::lemon::{spaced, spaced_width};
use os_ui::{Canvas, Color, Font, Rect};

// ---------------------------------------------------------------------------------------------------------------
// 参数表：前 10 个是 146 版的老 id（顺序不变，老工程按顺序读），后面追加。

const HP: usize = 0;
const EQL: usize = 1;
const EQM: usize = 2;
const EQH: usize = 3;
const THRESH: usize = 4;
const RATIO: usize = 5;
const WIDTH: usize = 6;
const CEILING: usize = 7;
const DITHER: usize = 8;
const MIX: usize = 9;
const B1: usize = 10;
const B3: usize = 11;
const B5: usize = 12;
const B6: usize = 13;
const B7: usize = 14;
const Q: usize = 15;
const ATK: usize = 16;
const REL: usize = 17;
const MTHR: usize = 18;
const OUTPUT: usize = 19;
const MAKEUP: usize = 20;
const GAIN: usize = 21;
const PHASE: usize = 22;
const MODE: usize = 23;
const TYPE: usize = 24;
const GMATCH: usize = 25;
const DELTA: usize = 26;
const BYPASS: usize = 27;
/// 参数个数。
const COUNT: usize = 28;

/// MODE / PHASE / TYPE 三排分段按钮上的档位名（顺序就是参数的 0、1、2）。
const MODE_NAMES: [&str; 3] = ["Stereo", "Mid", "Side"];
const PHASE_NAMES: [&str; 2] = ["Minimum", "Analog"];
const TYPE_NAMES: [&str; 2] = ["Bell", "Shelf"];
/// BYPASS / GAIN MATCH / 抖动 / Δ 四颗开关按钮的两格（0 = 关，1 = 开）。
const ON_OFF: [&str; 2] = ["Off", "On"];
/// PHASE 两格上的短名（格子只有 34 px，写全「Minimum / Analog」放不下；完整名字在 [`text`] 与提示里）。
const PHASE_CELLS: [&str; 2] = ["Min", "Analog"];

/// 28 个设置。dB 类都存十分之一 dB，% 类存整数百分比，Q / 比率存十分之一。
const SETTINGS: [Setting; COUNT] = [
    Setting { id: "hp", name: "HP Freq", range: (20, 500), start: 60, magnet: None },
    Setting { id: "eql", name: "EQ Low", range: (-120, 120), start: 0, magnet: Some(0) },
    Setting { id: "eqm", name: "EQ Mid", range: (-120, 120), start: 0, magnet: Some(0) },
    Setting { id: "eqh", name: "EQ High", range: (-120, 120), start: 0, magnet: Some(0) },
    Setting { id: "thresh", name: "Threshold", range: (-480, 0), start: -120, magnet: None },
    Setting { id: "ratio", name: "Ratio", range: (10, 200), start: 30, magnet: None },
    Setting { id: "width", name: "Width", range: (0, 200), start: 100, magnet: Some(100) },
    Setting { id: "ceiling", name: "Ceiling", range: (-120, 0), start: -10, magnet: None },
    Setting { id: "dither", name: "Dither", range: (0, 1), start: 0, magnet: Some(0) },
    Setting { id: "mix", name: "Mix", range: (0, 100), start: 100, magnet: Some(100) },
    Setting { id: "b1", name: "Band 1 Gain", range: (-120, 120), start: 0, magnet: Some(0) },
    Setting { id: "b3", name: "Band 3 Gain", range: (-120, 120), start: 0, magnet: Some(0) },
    Setting { id: "b5", name: "Band 5 Gain", range: (-120, 120), start: 0, magnet: Some(0) },
    Setting { id: "b6", name: "Band 6 Gain", range: (-120, 120), start: 0, magnet: Some(0) },
    Setting { id: "b7", name: "Band 7 Gain", range: (-120, 120), start: 0, magnet: Some(0) },
    Setting { id: "q", name: "EQ Q", range: (10, 200), start: 10, magnet: None },
    Setting { id: "atk", name: "Attack", range: (1, 200), start: 20, magnet: None },
    Setting { id: "rel", name: "Release", range: (20, 1000), start: 200, magnet: None },
    Setting { id: "mthr", name: "Max Threshold", range: (-240, 0), start: -30, magnet: None },
    Setting { id: "output", name: "Output", range: (-240, 240), start: 0, magnet: Some(0) },
    Setting { id: "makeup", name: "Makeup Gain", range: (0, 240), start: 0, magnet: None },
    Setting { id: "gain", name: "Master Gain", range: (-240, 240), start: 0, magnet: Some(0) },
    Setting { id: "phase", name: "Phase", range: (0, 1), start: 0, magnet: None },
    Setting { id: "mode", name: "Mode", range: (0, 2), start: 0, magnet: None },
    Setting { id: "type", name: "Type", range: (0, 1), start: 0, magnet: None },
    Setting { id: "gmatch", name: "Gain Match", range: (0, 1), start: 0, magnet: Some(0) },
    Setting { id: "delta", name: "Delta", range: (0, 1), start: 0, magnet: Some(0) },
    Setting { id: "bypass", name: "Bypass", range: (0, 1), start: 0, magnet: Some(0) },
];

// ---------------------------------------------------------------------------------------------------------------
// 版式（840×520）

/// 面板尺寸。
const PANEL: (u32, u32) = (840, 520);
/// 标题带高度。
const HEAD_H: f32 = 34.0;

/// 标题带中间的 PRESET 框：框架把工厂预设的按钮画进这张卡里（默认那格就是截图里的「Default」）。
const PRESET_CARD: Card = Card { x0: 442.0, x1: 614.0, y0: 2.0, y1: 34.0, heading: "" };
/// 四张模块卡（左边到右边）与它们的高度。
const CARD_X: [(f32, f32); 4] = [(6.0, 169.0), (175.0, 338.0), (344.0, 507.0), (513.0, 676.0)];
const CARD_Y: (f32, f32) = (38.0, 100.0);
/// 卡片的顺序与名字（也是 [`MODULE_NAMES`]）。
const MODULE_NAMES: [&str; 4] = ["Equalizer", "Dynamics", "Imager", "Maximizer"];
/// 卡片里每颗旋钮的名字（MICRO 号字，画在旋钮上面）。
const CARD_KNOBS: [&[(f32, &str)]; 4] = [
    &[(101.0, "MIX")],
    &[(221.0, "THR"), (251.0, "RATIO"), (281.0, "ATK"), (311.0, "REL")],
    &[(439.0, "WIDTH")],
    &[(573.0, "CEIL"), (623.0, "THR")],
];

/// 四张卡都是一张 [`Card`]（框架画底板，[`paint`] 再描边、画内容）。
const CARDS: [Card; 5] = [
    PRESET_CARD,
    Card { x0: 6.0, x1: 169.0, y0: 38.0, y1: 100.0, heading: "" },
    Card { x0: 175.0, x1: 338.0, y0: 38.0, y1: 100.0, heading: "" },
    Card { x0: 344.0, x1: 507.0, y0: 38.0, y1: 100.0, heading: "" },
    Card { x0: 513.0, x1: 676.0, y0: 38.0, y1: 100.0, heading: "" },
];

/// 大 EQ 图的外框（井）。
const EQ_WELL: Rect = Rect::new(12.0, 106.0, 660.0, 242.0);
/// 图里画曲线 / 网格的区域：井内留 6 px，底下留一行频率刻度。
const EQ_PLOT: Rect = Rect::new(18.0, 112.0, 648.0, 210.0);
/// 频率刻度的横坐标位置（对数轴）：20 Hz .. 20 kHz。
fn f_to_x(f: f32) -> f32 {
    EQ_PLOT.x + EQ_PLOT.w * ((f / 20.0).log10() / 3.0)
}
/// dB 的纵坐标：+12 在顶、-12 在底。
fn db_to_y(db: f32) -> f32 {
    EQ_PLOT.y + (12.0 - db) / 24.0 * EQ_PLOT.h
}

/// 频段条：8 个格子，从 x 16 起，每格 78 宽、间隔 4，高 52。
const BAND_Y: f32 = 348.0;
const BAND_H: f32 = 52.0;
fn band_x(i: usize) -> f32 {
    16.0 + i as f32 * 82.0
}
fn band_cx(i: usize) -> f32 {
    band_x(i) + 39.0
}

/// 下排：三颗旋钮、三排分段按钮、OUT 旋钮。
const FREQ_KNOB: (f32, f32) = (98.0, 440.0);
const GAIN_KNOB: (f32, f32) = (187.0, 440.0);
const Q_KNOB: (f32, f32) = (278.0, 440.0);
const OUT_KNOB: (f32, f32) = (658.0, 440.0);
const KNOB_R: f32 = 21.0;
const TYPE_SEG: (f32, f32, f32) = (342.0, 448.0, 433.0);
const MODE_SEG: (f32, f32, f32) = (458.0, 558.0, 433.0);
const PHASE_SEG: (f32, f32, f32) = (566.0, 634.0, 433.0);

/// 右边的窄条。
const STRIP: Rect = Rect::new(683.0, 55.0, 149.0, 455.0);
/// 窄条里四颗开关按钮的位置（2×2）。
const BYPASS_BTN: Rect = Rect::new(690.0, 410.0, 66.0, 18.0);
const GMATCH_BTN: Rect = Rect::new(762.0, 410.0, 66.0, 18.0);
const DITHER_BTN: Rect = Rect::new(690.0, 434.0, 66.0, 18.0);
const DELTA_BTN: Rect = Rect::new(762.0, 434.0, 66.0, 18.0);
/// I/O 电平表的两个槽。
const METER_L: Rect = Rect::new(720.0, 102.0, 18.0, 236.0);
const METER_R: Rect = Rect::new(778.0, 102.0, 18.0, 236.0);

/// 29 个控件：一参数至少一个控件（B1 的增益在频段条与下排 GAIN 各有一颗，同一参数）。
const CONTROLS: [Control; 29] = [
    // 标题带：MASTER GAIN / MAKEUP（截图右上那两颗小旋钮）。
    Control::Knob { id: "gain", cx: 735.0, cy: 12.0, r: 8.0, caption: "", bipolar: true },
    Control::Knob { id: "makeup", cx: 789.0, cy: 12.0, r: 8.0, caption: "", bipolar: false },
    // Equalizer 卡：MIX。
    Control::Knob { id: "mix", cx: 101.0, cy: 74.0, r: 8.0, caption: "", bipolar: false },
    // Dynamics 卡：THR / RATIO / ATK / REL。
    Control::Knob { id: "thresh", cx: 221.0, cy: 74.0, r: 8.0, caption: "", bipolar: false },
    Control::Knob { id: "ratio", cx: 251.0, cy: 74.0, r: 8.0, caption: "", bipolar: false },
    Control::Knob { id: "atk", cx: 281.0, cy: 74.0, r: 8.0, caption: "", bipolar: false },
    Control::Knob { id: "rel", cx: 311.0, cy: 74.0, r: 8.0, caption: "", bipolar: false },
    // Imager 卡：WIDTH。
    Control::Knob { id: "width", cx: 439.0, cy: 74.0, r: 8.0, caption: "", bipolar: false },
    // Maximizer 卡：CEIL / THR。
    Control::Knob { id: "ceiling", cx: 573.0, cy: 74.0, r: 8.0, caption: "", bipolar: false },
    Control::Knob { id: "mthr", cx: 623.0, cy: 74.0, r: 8.0, caption: "", bipolar: false },
    // 频段条：B1..B8 的增益（B1 与下排 GAIN 是同一个参数）。
    Control::Knob { id: "b1", cx: 55.0, cy: 372.0, r: 9.0, caption: "", bipolar: true },
    Control::Knob { id: "eql", cx: 137.0, cy: 372.0, r: 9.0, caption: "", bipolar: true },
    Control::Knob { id: "b3", cx: 219.0, cy: 372.0, r: 9.0, caption: "", bipolar: true },
    Control::Knob { id: "eqm", cx: 301.0, cy: 372.0, r: 9.0, caption: "", bipolar: true },
    Control::Knob { id: "b5", cx: 383.0, cy: 372.0, r: 9.0, caption: "", bipolar: true },
    Control::Knob { id: "b6", cx: 465.0, cy: 372.0, r: 9.0, caption: "", bipolar: true },
    Control::Knob { id: "b7", cx: 547.0, cy: 372.0, r: 9.0, caption: "", bipolar: true },
    Control::Knob { id: "eqh", cx: 629.0, cy: 372.0, r: 9.0, caption: "", bipolar: true },
    // 下排：FREQ（B1 的通频点）/ GAIN（B1）/ Q（共用）/ OUT。
    Control::Knob { id: "hp", cx: FREQ_KNOB.0, cy: FREQ_KNOB.1, r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "b1", cx: GAIN_KNOB.0, cy: GAIN_KNOB.1, r: KNOB_R, caption: "", bipolar: true },
    Control::Knob { id: "q", cx: Q_KNOB.0, cy: Q_KNOB.1, r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "output", cx: OUT_KNOB.0, cy: OUT_KNOB.1, r: KNOB_R, caption: "", bipolar: true },
    // TYPE / MODE / PHASE 三排分段按钮。
    Control::Segments { id: "type", x0: TYPE_SEG.0, x1: TYPE_SEG.1, y: TYPE_SEG.2, names: &TYPE_NAMES },
    Control::Segments { id: "mode", x0: MODE_SEG.0, x1: MODE_SEG.1, y: MODE_SEG.2, names: &MODE_NAMES },
    Control::Segments { id: "phase", x0: PHASE_SEG.0, x1: PHASE_SEG.1, y: PHASE_SEG.2, names: &PHASE_CELLS },
    // 窄条：BYPASS / GAIN MATCH / 抖动 / Δ 四颗开关（两格，由 paint 画成一颗按钮）。
    Control::Segments { id: "bypass", x0: 690.0, x1: 756.0, y: 410.0, names: &ON_OFF },
    Control::Segments { id: "gmatch", x0: 762.0, x1: 828.0, y: 410.0, names: &ON_OFF },
    Control::Segments { id: "dither", x0: 690.0, x1: 756.0, y: 434.0, names: &ON_OFF },
    Control::Segments { id: "delta", x0: 762.0, x1: 828.0, y: 434.0, names: &ON_OFF },
];

/// 三个工厂预设：Default（全部起始值）、Loud（推响）、Clean（透明的母带）。
const PRESETS: &[(&str, &[i32])] = &[
    ("Default", &[60, 0, 0, 0, -120, 30, 100, -10, 0, 100, 0, 0, 0, 0, 0, 10, 20, 200, -30, 0, 0, 0, 0, 0, 0, 0, 0, 0]),
    ("Loud", &[70, 10, 0, 30, -180, 40, 110, -10, 1, 100, 0, 0, 10, -10, 20, 10, 10, 150, -60, 0, 30, 0, 0, 0, 0, 0, 0, 0]),
    ("Clean", &[30, -10, 10, 15, -60, 20, 100, -20, 0, 100, 0, 10, -10, 0, 10, 10, 30, 250, -20, 0, 0, 0, 1, 1, 1, 1, 0, 0]),
];

// ---------------------------------------------------------------------------------------------------------------
// 配色（照截图：深灰面板、近黑的井、白曲线、蓝填充与蓝强调色）

const PANEL_TOP: Color = Color::rgb(0x30343B);
const PANEL_BOTTOM: Color = Color::rgb(0x181A1E);
const HEAD_LINE: Color = Color::rgb(0x41474F);
const CARD_BG: Color = Color::rgb(0x353A42);
const CARD_LINE: Color = Color::rgb(0x4A515B);
const WELL_BG: Color = Color::rgb(0x0B0C0E);
const WELL_LINE: Color = Color::rgb(0x282C32);
const GRID: Color = Color::rgb(0x22262C);
const GRID_MAJOR: Color = Color::rgb(0x353B44);
const TRACK: Color = Color::rgb(0x1B1E23);
const BLUE: Color = Color::rgb(0x5AA3DA);
const BLUE_DIM: Color = Color::rgb(0x24425C);
const FILL_BLUE: Color = Color::rgb(0x1D3B54);
const CURVE: Color = Color::rgb(0xE9F0F7);
const INK: Color = Color::rgb(0xD3DAE2);
const DIM: Color = Color::rgb(0x93A0AC);
const FAINT: Color = Color::rgb(0x66717C);
/// 频段节点：浅蓝的圆心 + 白圈。
const NODE: Color = Color::rgb(0xC3DAEC);
/// 窄条：卡片底 / 边、按钮、输入框、电平槽。
const STRIP_BG: Color = Color::rgb(0x3A4048);
const STRIP_LINE: Color = Color::rgb(0x4C535D);
const BTN: Color = Color::rgb(0x3D434B);
const FIELD: Color = Color::rgb(0x2A2F36);
const METER_BG: Color = Color::rgb(0x0E1013);

const TITLE: Font = Font::new(16).bold();
const WORD: Font = Font::new(6).bold();
const HEAD: Font = Font::new(9).bold();
const NAME: Font = Font::new(8).bold();
const TINY: Font = Font::new(7);
const TINY_B: Font = Font::new(7).bold();
const MICRO: Font = Font::new(7).bold();
const MINI: Font = Font::new(7);
const NODE_F: Font = Font::new(7).bold();
const BTN_F: Font = Font::new(8).bold();

// ---------------------------------------------------------------------------------------------------------------
// 值的文字与读回来的值

/// dB：十分之一 dB 存成整数，显示成「+0.0 dB」。
fn db_text(v: i32) -> String {
    let d = v as f32 / 10.0;
    format!("{d:+.1} dB")
}

fn on_off(v: i32) -> String {
    if v >= 1 { "On".to_string() } else { "Off".to_string() }
}

/// 存进去的整数和给人看的文字。
fn text(setting: usize, v: i32) -> String {
    match setting {
        HP => format!("{v} Hz"),
        EQL | EQM | EQH | B1 | B3 | B5 | B6 | B7 | THRESH | CEILING | MTHR | OUTPUT | MAKEUP | GAIN => db_text(v),
        Q => format!("{:.2}", v as f32 / 10.0),
        RATIO => format!("{:.1}:1", v as f32 / 10.0),
        ATK | REL => format!("{v} ms"),
        WIDTH | MIX => format!("{v}%"),
        DITHER | GMATCH | DELTA | BYPASS => on_off(v),
        PHASE => PHASE_NAMES[v.clamp(0, 1) as usize].to_string(),
        MODE => MODE_NAMES[v.clamp(0, 2) as usize].to_string(),
        TYPE => TYPE_NAMES[v.clamp(0, 1) as usize].to_string(),
        _ => format!("{v}"),
    }
}

/// 认数字：去掉 dB / ms / Hz / % / :1 后缀，`1k` / `1kHz` 认千。
fn number(s: &str) -> Option<f64> {
    let low = s.trim().to_ascii_lowercase();
    let (body, mult) = if let Some(b) = low.strip_suffix("khz") {
        (b, 1000.0)
    } else if let Some(b) = low.strip_suffix("hz") {
        (b, 1.0)
    } else if let Some(b) = low.strip_suffix("db") {
        (b, 1.0)
    } else if let Some(b) = low.strip_suffix("ms") {
        (b, 1.0)
    } else if let Some(b) = low.strip_suffix(":1") {
        (b, 1.0)
    } else if let Some(b) = low.strip_suffix('%') {
        (b, 1.0)
    } else if let Some(b) = low.strip_suffix('k') {
        (b, 1000.0)
    } else {
        (low.as_str(), 1.0)
    };
    let x: f64 = body.trim().parse().ok()?;
    if x.is_finite() { Some(x * mult) } else { None }
}

/// 档位名：输入的开头对上某一档就用那一档（大小写都认）。
fn named(names: &[&str], s: &str) -> Option<i32> {
    let q = s.trim().to_ascii_lowercase();
    names.iter().position(|n| {
        let n = n.to_ascii_lowercase();
        n.starts_with(&q) || q.starts_with(&n)
    }).map(|i| i as i32)
}

/// `text` 的逆。
fn parse(setting: usize, s: &str) -> Option<i32> {
    let low = s.trim().to_ascii_lowercase();
    match setting {
        PHASE => named(&PHASE_NAMES, &low),
        MODE => named(&MODE_NAMES, &low),
        TYPE => named(&TYPE_NAMES, &low),
        DITHER | GMATCH | DELTA | BYPASS => match low.as_str() {
            "on" | "yes" | "true" | "1" => Some(1),
            "off" | "no" | "false" | "0" => Some(0),
            _ => None,
        },
        _ => {
            let f = number(&low)?;
            let scaled = match setting {
                EQL | EQM | EQH | B1 | B3 | B5 | B6 | B7 | THRESH | CEILING | MTHR | OUTPUT | MAKEUP | GAIN | Q | RATIO => f * 10.0,
                _ => f,
            };
            let (lo, hi) = SETTINGS.get(setting)?.range;
            Some((scaled.round() as i32).clamp(lo, hi))
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// 参数 → DSP 参数

fn params(v: &[i32]) -> dsp::Params {
    let g = |k: usize| v.get(k).copied().unwrap_or(SETTINGS[k].start);
    let db = |k: usize| g(k) as f64 / 10.0;
    dsp::Params {
        hp_hz: g(HP) as f64,
        // 频段条的顺序：B1、B2(eql)、B3、B4(eqm)、B5、B6、B7、B8(eqh)。
        gains: [db(B1), db(EQL), db(B3), db(EQM), db(B5), db(B6), db(B7), db(EQH)],
        q: g(Q) as f64 / 10.0,
        shelf: g(TYPE) >= 1,
        thresh_db: db(THRESH),
        ratio: g(RATIO) as f64 / 10.0,
        atk_ms: g(ATK) as f64,
        rel_ms: g(REL) as f64,
        width: g(WIDTH) as f64 / 100.0,
        ceiling_db: db(CEILING),
        mthr_db: db(MTHR),
        dither: g(DITHER) >= 1,
        mix: g(MIX) as f64 / 100.0,
        out_db: db(OUTPUT),
        makeup_db: db(MAKEUP),
        gain_db: db(GAIN),
        analog: g(PHASE) >= 1,
        mode: g(MODE).clamp(0, 2) as u8,
        gmatch: g(GMATCH) >= 1,
        delta: g(DELTA) >= 1,
        bypass: g(BYPASS) >= 1,
    }
}

// ---------------------------------------------------------------------------------------------------------------
// 声音

struct DsOzone10Sound {
    dsp: dsp::Ozone,
    v: [i32; COUNT],
    meters: Option<Arc<Meters>>,
}

impl Sound for DsOzone10Sound {
    fn set(&mut self, values: &[i32]) {
        for (i, slot) in self.v.iter_mut().enumerate() {
            if let Some(x) = values.get(i) {
                *slot = *x;
            }
        }
        self.dsp.set(params(&self.v));
    }

    fn set_sample_rate(&mut self, rate: u32) {
        self.dsp.set_sample_rate(rate as f64);
        self.dsp.set(params(&self.v));
    }

    fn reset(&mut self) {
        self.dsp.reset();
    }

    fn set_meters(&mut self, meters: Arc<Meters>) {
        self.meters = Some(meters);
    }

    fn process(&mut self, left: &mut [f32], right: &mut [f32]) {
        let rep = self.dsp.process(left, right);
        if let Some(meters) = &self.meters {
            meters.set(rep.gr as f32, rep.peak_in as f32, rep.peak_out as f32);
            // 三段通道：前两格放输入 / 输出的 K 加权瞬时响度（窄条里的 LUFS 读数），第三格不用；三段的 GR 照常。
            meters.set_bands(
                rep.band_gr.map(|x| x as f32),
                [rep.lufs_in as f32, rep.lufs_out as f32, SILENT],
            );
        }
    }
}

fn sound(rate: u32, v: &[i32]) -> Box<dyn Sound> {
    let mut s = DsOzone10Sound { dsp: dsp::Ozone::new(rate as f64), v: [0; COUNT], meters: None };
    s.v = std::array::from_fn(|i| SETTINGS[i].start);
    s.set(v);
    Box::new(s)
}

// ---------------------------------------------------------------------------------------------------------------
// 描述

pub const SPEC: &Spec = &Spec {
    name: "DS Ozone 10",
    word: "OZONE 10",
    about: "DS Studio's Ozone 10 mastering chain",
    settings: &SETTINGS,
    version: None,
    any_version: false,
    fields: &[],
    tail: &[],
    blank: None,
    locate: None,
    size: PANEL,
    cards: &CARDS,
    controls: &CONTROLS,
    display: None,
    mark: Mark { x: 832.0, y: 508.0, anchor: 1.0, stacked: false },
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
    // 前视只有 2 ms，不需要宿主在输入停下后继续跑块。
    rings: false,
};

// ---------------------------------------------------------------------------------------------------------------
// 绘制

/// 面板底色：上亮下暗的灰渐变、标题带下面一条细线、频段条的 8 个格子、右窄条的卡片底。
///
/// 频段条与窄条的底都在这一层（控件之前），这样格子里的旋钮、窄条里的按钮都压在它们上面。
fn backdrop(c: &mut Canvas, r: Rect) {
    c.fill_rect_gradient(r, PANEL_TOP, PANEL_BOTTOM, 0.0);
    c.fill_rect(Rect::new(0.0, HEAD_H, r.w, 1.0), HEAD_LINE.with_alpha(140));
    // 频段条的格子。
    for i in 0..8 {
        let cell = Rect::new(band_x(i), BAND_Y, 78.0, BAND_H);
        c.fill_rrect(cell, 4.0, CARD_BG);
        c.stroke_rrect(cell.inset(0.6), 4.0, 1.0, CARD_LINE.with_alpha(190));
    }
    // 右窄条。
    c.fill_rrect(STRIP, 8.0, STRIP_BG);
    c.stroke_rrect(STRIP.inset(0.7), 8.0, 1.2, STRIP_LINE);
}

/// 一行居中的字。
fn centered(c: &mut Canvas, f: Font, cx: f32, y: f32, col: Color, s: &str) {
    let w = c.text_width(f, s);
    c.text(f, (cx - w / 2.0).round(), y, col, s);
}

/// dBFS 读数：静音写 `-inf`。
fn lvl(db: f32) -> String {
    if !db.is_finite() || db <= SILENT + 0.5 { "-inf".to_string() } else { format!("{db:.1}") }
}

/// 频率的文字（60 Hz / 1.0 kHz）。
fn hz_text(hz: f32) -> String {
    if hz >= 1000.0 { format!("{:.1} kHz", hz / 1000.0) } else { format!("{hz:.0} Hz") }
}

/// 字标左边那个 Ozone 的圆环标志。
fn logo(c: &mut Canvas) {
    c.stroke_circle(17.0, 12.0, 7.4, 1.6, BLUE);
    c.stroke_circle(17.0, 12.0, 4.2, 1.4, BLUE.with_alpha(170));
    c.fill_circle(17.0, 12.0, 2.0, BLUE);
}

/// 卡片角上的电源点：圆环加一竖（截图里模块左边的那个开关图标）。
fn power(c: &mut Canvas, cx: f32, cy: f32, lit: bool) {
    let col = if lit { BLUE } else { FAINT };
    c.stroke_circle(cx, cy, 4.0, 1.3, col);
    c.fill_rect(Rect::new(cx - 0.7, cy - 6.0, 1.4, 5.0), col);
}

/// `×`（卡片右上角那个关闭）。
fn cross(c: &mut Canvas, cx: f32, cy: f32) {
    c.line(cx - 4.0, cy - 4.0, cx + 4.0, cy + 4.0, 1.3, FAINT);
    c.line(cx + 4.0, cy - 4.0, cx - 4.0, cy + 4.0, 1.3, FAINT);
}

/// 模块卡左下的小图标（Equalizer 波形 / Dynamics 竖条 / Imager、Maximizer 的表头弧）。
fn module_icon(c: &mut Canvas, kind: usize, cx: f32, cy: f32) {
    match kind {
        0 => {
            let pts = [
                (cx - 9.0, cy + 3.0),
                (cx - 6.0, cy - 3.0),
                (cx - 3.0, cy + 2.5),
                (cx, cy - 2.5),
                (cx + 3.0, cy + 1.5),
                (cx + 6.0, cy - 1.5),
                (cx + 9.0, cy + 1.0),
            ];
            c.polyline(&pts, 1.2, FAINT);
        }
        1 => {
            for (i, h) in [5.0f32, 11.0, 7.0, 13.0, 9.0].iter().enumerate() {
                let x = cx - 9.0 + i as f32 * 4.5;
                c.fill_rect(Rect::new(x, cy - h / 2.0, 2.2, *h), FAINT);
            }
        }
        _ => {
            c.arc(cx, cy + 3.0, 8.0, std::f32::consts::PI, std::f32::consts::PI, 1.4, FAINT);
            c.line(cx, cy + 3.0, cx + (if kind == 2 { 3.5 } else { -3.5 }), cy - 4.0, 1.4, FAINT);
        }
    }
}

/// 窄条开关按钮：整块盖成一颗按钮（框架的分段按钮画在下面，被这层盖掉）。
fn strip_button(c: &mut Canvas, r: Rect, label: &str, active: bool) {
    c.fill_rrect(r, 4.0, if active { BLUE_DIM } else { BTN });
    c.stroke_rrect(r.inset(0.7), 4.0, 1.2, if active { BLUE } else { CARD_LINE });
    let lh = c.line_height(BTN_F);
    c.text_center(BTN_F, Rect::new(r.x, (r.cy() - lh / 2.0).round(), r.w, lh), if active { CURVE } else { INK }, label);
}

/// 窄条里的读数框（MODE / PRESET）：左边小字，右边数值。
fn readout(c: &mut Canvas, r: Rect, label: &str, value: &str) {
    c.fill_rrect(r, 3.0, FIELD);
    c.stroke_rrect(r.inset(0.5), 3.0, 1.0, CARD_LINE.with_alpha(150));
    let lh = c.line_height(MINI);
    let y = (r.cy() - lh / 2.0).round();
    c.text(MINI, r.x + 5.0, y, FAINT, label);
    let w = c.text_width(MINI, value);
    c.text(MINI, (r.right() - 5.0 - w).round(), y, INK, value);
}

/// 电平槽：底 + 从下往上填的蓝条。
fn meter(c: &mut Canvas, r: Rect, frac: f32) {
    c.fill_rrect(r, 2.0, METER_BG);
    let h = (r.h * frac.clamp(0.0, 1.0)).round();
    if h > 1.0 {
        c.fill_rrect(Rect::new(r.x + 1.0, r.bottom() - h, r.w - 2.0, h - 1.0), 2.0, BLUE.with_alpha(205));
    }
    c.stroke_rrect(r.inset(0.5), 2.0, 1.0, WELL_LINE);
}

/// dB → 电平条长度（-60 dBFS 以下是 0）。
fn meter_frac(db: f32) -> f32 {
    if db.is_finite() { ((-db) / 60.0).clamp(0.0, 1.0) } else { 0.0 }
}

/// 大 EQ 图：网格、8 段曲线（白色，曲线下蓝色填充）、节点、频率刻度、右侧 dB 刻度。
fn eq_graph(c: &mut Canvas, v: &[i32]) {
    let p = params(v);
    c.fill_rrect(EQ_WELL, 6.0, WELL_BG);
    c.stroke_rrect(EQ_WELL.inset(0.6), 6.0, 1.2, WELL_LINE);
    c.push_clip(Rect::new(EQ_WELL.x + 2.0, EQ_WELL.y + 2.0, EQ_WELL.w - 4.0, EQ_WELL.h - 4.0));
    // 横向网格（+12 … -12，每 3 dB 一条；0 dB 亮一档）。
    for db in [12.0f32, 9.0, 6.0, 3.0, 0.0, -3.0, -6.0, -9.0, -12.0] {
        let y = db_to_y(db).round();
        c.fill_rect(Rect::new(EQ_PLOT.x, y, EQ_PLOT.w, 1.0), if db == 0.0 { GRID_MAJOR } else { GRID });
    }
    // 竖向网格（频率刻度那几条）。
    for hz in [60.0f32, 100.0, 300.0, 600.0, 1000.0, 3000.0, 6000.0, 10000.0] {
        let x = f_to_x(hz).round();
        c.fill_rect(Rect::new(x, EQ_PLOT.y, 1.0, EQ_PLOT.h), GRID);
    }
    // 频率曲线 + 曲线下的蓝色填充。
    let steps = 232usize;
    let mut pts: Vec<(f32, f32)> = Vec::with_capacity(steps + 2);
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let f = 20.0 * 10f32.powf(3.0 * t);
        let db = dsp::curve_db(&p, f as f64) as f32;
        pts.push((EQ_PLOT.x + EQ_PLOT.w * t, db_to_y(db.clamp(-12.0, 12.0))));
    }
    let mut poly = pts.clone();
    poly.push((EQ_PLOT.right(), EQ_PLOT.bottom()));
    poly.push((EQ_PLOT.x, EQ_PLOT.bottom()));
    c.fill_polygon(&poly, FILL_BLUE.with_alpha(210));
    c.polyline(&pts, 1.6, CURVE);
    c.pop_clip();
    // 右侧 dB 刻度（字底下垫一块井底色，网格线与曲线不会从字里穿过去）。
    for db in [12.0f32, 9.0, 6.0, 3.0, 0.0, -3.0, -6.0, -9.0, -12.0] {
        let label = format!("{}", db as i32);
        let w = c.text_width(TINY, &label);
        let lh = c.line_height(TINY);
        let y = (db_to_y(db) - 4.0).round();
        c.fill_rect(Rect::new(EQ_WELL.right() - 8.0 - w, y - 1.0, w + 6.0, lh), WELL_BG.with_alpha(225));
        c.text_right(TINY, EQ_WELL.right() - 6.0, y, FAINT, &label);
    }
    // 8 个节点（B1 是当前编辑的那段，画两圈）。
    for k in 0..8 {
        let x = f_to_x(dsp::BAND_HZ[k] as f32);
        let db = v.get([B1, EQL, B3, EQM, B5, B6, B7, EQH][k]).copied().unwrap_or(0) as f32 / 10.0;
        let y = db_to_y(db.clamp(-12.0, 12.0));
        c.fill_circle(x, y, 3.4, NODE);
        c.stroke_circle(x, y, 3.4, 0.9, WELL_BG);
        if k == 0 {
            c.stroke_circle(x, y, 6.6, 1.2, BLUE);
        }
        centered(c, NODE_F, x, y - 16.0, DIM, &format!("{}", k + 1));
    }
    // 底部频率刻度。
    for (hz, s) in [
        (60.0f32, "60 Hz"),
        (100.0, "100 Hz"),
        (300.0, "300 Hz"),
        (600.0, "600 Hz"),
        (1000.0, "1.0 kHz"),
        (3000.0, "3.0 kHz"),
        (6000.0, "6.0 kHz"),
        (10000.0, "10.0 kHz"),
    ] {
        centered(c, TINY, f_to_x(hz), EQ_PLOT.bottom() + 6.0, FAINT, s);
    }
}

/// 频段条每个格子上面的「B1 · 60 Hz」，以及 B1 格子的选中框。
fn band_strip(c: &mut Canvas, v: &[i32]) {
    let hp = v.get(HP).copied().unwrap_or(60) as f32;
    for i in 0..8 {
        let hz = if i == 0 { hp } else { dsp::BAND_HZ[i] as f32 };
        let cell = Rect::new(band_x(i), BAND_Y, 78.0, BAND_H);
        if i == 0 {
            c.stroke_rrect(cell.inset(0.6), 4.0, 1.4, BLUE);
        }
        centered(c, TINY_B, cell.cx(), cell.y + 3.0, DIM, &format!("B{} · {}", i + 1, hz_text(hz)));
    }
}

/// 右窄条：I/O 表、Peak / LUFS 读数、刻度、IN / OUT 增益、MODE / PRESET 读数、四颗按钮、GR 条。
fn strip(c: &mut Canvas, v: &[i32], levels: Levels) {
    let get = |k: usize| v.get(k).copied().unwrap_or(SETTINGS[k].start);
    centered(c, BTN_F, STRIP.cx(), 62.0, INK, "I/O");
    // 左列输入、右列输出，中间是标签。
    let pk_in = levels.input;
    let pk_out = levels.output;
    let lufs_in = levels.band_in[0];
    let lufs_out = levels.band_in[1];
    c.text_right(TINY, 716.0, 73.0, DIM, &lvl(pk_in));
    c.text_right(TINY, 716.0, 85.0, DIM, &lvl(lufs_in));
    centered(c, MINI, 758.0, 74.0, FAINT, "Peak");
    centered(c, MINI, 758.0, 86.0, FAINT, "LUFS");
    c.text(TINY, 800.0, 73.0, DIM, &lvl(pk_out));
    c.text(TINY, 800.0, 85.0, DIM, &lvl(lufs_out));
    // 刻度：0 .. -50，按 -60..0 dBFS 线性铺在两条表上。
    for db in [0.0f32, -3.0, -6.0, -10.0, -15.0, -20.0, -30.0, -40.0, -50.0] {
        let y = METER_L.y + (METER_L.h * (-db) / 60.0) - 4.0;
        centered(c, MINI, 758.0, y.round(), FAINT, &format!("{}", -db as i32 * -1));
    }
    // 两条表。
    meter(c, METER_L, meter_frac(pk_in));
    meter(c, METER_R, meter_frac(pk_out));
    centered(c, MINI, 758.0, 340.0, FAINT, "Inf");
    for x in [METER_L.x, METER_R.x] {
        c.fill_rect(Rect::new(x, 345.0, 18.0, 1.4), CURVE.with_alpha(170));
    }
    // IN / OUT 的增益（截图上表下面那两行）。
    c.text(MINI, 688.0, 350.0, DIM, &format!("IN {:+.1} dB", get(GAIN) as f32 / 10.0));
    let right = format!("OUT {:+.1} dB", get(MAKEUP) as f32 / 10.0);
    let w = c.text_width(MINI, &right);
    c.text(MINI, (826.0 - w).round(), 350.0, DIM, &right);
    // MODE / PRESET 两个读数框。
    let mode = MODE_NAMES[get(MODE).clamp(0, 2) as usize];
    readout(c, Rect::new(688.0, 362.0, 140.0, 16.0), "MODE", mode);
    let preset = PRESETS
        .iter()
        .find(|(_, vals)| vals.iter().enumerate().all(|(k, &x)| get(k) == x))
        .map_or("Custom", |(name, _)| name);
    readout(c, Rect::new(688.0, 382.0, 140.0, 16.0), "PRESET", preset);
    // 四颗开关（框架的分段按钮被这里整块盖成按钮的样子）。
    strip_button(c, BYPASS_BTN, "BYPASS", get(BYPASS) >= 1);
    strip_button(c, GMATCH_BTN, "GAIN MATCH", get(GMATCH) >= 1);
    strip_button(c, DITHER_BTN, if get(DITHER) >= 1 { "On" } else { "Off" }, get(DITHER) >= 1);
    strip_button(c, DELTA_BTN, if get(DELTA) >= 1 { "Δ On" } else { "Δ Off" }, get(DELTA) >= 1);
    // 抖动的说明。
    c.text(MINI, 690.0, 462.0, FAINT, "Dither applies after the Maximizer.");
    // GR 条。
    c.text(MINI, 688.0, 480.0, FAINT, "GR");
    let bar = Rect::new(710.0, 482.0, 88.0, 10.0);
    c.fill_rrect(bar, 2.0, TRACK);
    let g = (levels.gr / 12.0).clamp(0.0, 1.0) as f32;
    if g > 0.0 {
        c.fill_rrect(Rect::new(bar.x, bar.y, (bar.w * g).max(2.0), bar.h), 2.0, BLUE.with_alpha(200));
    }
    let gtext = format!("{:.1} dB", levels.gr);
    let gw = c.text_width(MINI, &gtext);
    c.text(MINI, (828.0 - gw).round(), 480.0, FAINT, &gtext);
}

/// 所有自绘的那一层：字标、标题带、模块卡的内容、EQ 图、频段条、下排文字、窄条、左下读数。
fn paint(c: &mut Canvas, _area: Rect, v: &[i32], levels: Levels) {
    let get = |k: usize| v.get(k).copied().unwrap_or(SETTINGS[k].start);

    // ---- 字标与标题带 ----
    logo(c);
    c.text(TITLE, 32.0, 1.0, INK, "Ozone");
    let adv = spaced_width(c, WORD, "ADVANCED", 1.4);
    let wide = c.text_width(TITLE, "Ozone");
    spaced(c, WORD, (32.0 + (wide - adv) / 2.0).round(), 20.0, DIM, "ADVANCED", 1.4);
    // PRESET 框两边的两个小图标按钮（照截图，纯装饰），以及框的亮边。
    for x in [420.0f32, 618.0] {
        let b = Rect::new(x, 8.0, 14.0, 14.0);
        c.fill_rrect(b, 3.0, BTN);
        c.stroke_rrect(b.inset(0.5), 3.0, 1.0, CARD_LINE);
        centered(c, MICRO, b.cx(), b.y + 4.0, FAINT, "?");
    }
    c.stroke_rrect(Rect::new(PRESET_CARD.x0 + 0.8, PRESET_CARD.y0 + 0.8, PRESET_CARD.x1 - PRESET_CARD.x0 - 1.6, PRESET_CARD.y1 - PRESET_CARD.y0 - 1.6), 9.0, 1.2, CARD_LINE);
    c.text(TINY, 386.0, 13.0, DIM, "PRESET:");

    // ---- 四张模块卡 ----
    for i in 0..4 {
        let (x0, x1) = CARD_X[i];
        let (y0, y1) = CARD_Y;
        let card = Rect::new(x0, y0, x1 - x0, y1 - y0);
        c.stroke_rrect(card.inset(0.8), 10.0, 1.3, if i == 0 { BLUE } else { CARD_LINE });
        power(c, x0 + 12.0, y0 + 11.0, i == 0 || i == 3);
        c.text(HEAD, x0 + 22.0, y0 + 4.0, INK, MODULE_NAMES[i]);
        // `s ≡ ×`
        c.text(TINY_B, x1 - 43.0, y0 + 6.0, FAINT, "s");
        for k in 0..3 {
            c.fill_rect(Rect::new(x1 - 33.0, y0 + 7.0 + k as f32 * 4.0, 11.0, 1.3), FAINT);
        }
        cross(c, x1 - 9.0, y0 + 12.0);
        // 右边的滚动槽（截图卡片右缘那条小滑条）。
        c.fill_rrect(Rect::new(x1 - 9.0, y0 + 15.0, 3.0, 36.0), 1.5, TRACK);
        c.fill_rrect(Rect::new(x1 - 10.0, y0 + 19.0, 5.0, 8.0), 2.0, FAINT.with_alpha(150));
        module_icon(c, i, x0 + 17.0, y0 + 36.0);
        // 卡里旋钮的名字。
        for &(cx, name) in CARD_KNOBS[i] {
            centered(c, MICRO, cx, y0 + 20.0, DIM, name);
        }
    }

    // ---- 大 EQ 图与频段条 ----
    eq_graph(c, v);
    band_strip(c, v);

    // ---- 下排 ----
    centered(c, NAME, FREQ_KNOB.0, 407.0, INK, "FREQ");
    centered(c, NAME, GAIN_KNOB.0, 407.0, INK, "GAIN");
    centered(c, NAME, Q_KNOB.0, 407.0, INK, "Q");
    centered(c, NAME, OUT_KNOB.0, 407.0, INK, "OUT");
    c.text(TINY, TYPE_SEG.0, 407.0, DIM, "TYPE (click to change)");
    c.text(TINY, MODE_SEG.0, 407.0, DIM, "MODE");
    c.text(TINY, PHASE_SEG.0, 407.0, DIM, "PHASE");

    // ---- 左下读数 ----
    c.text(TINY, 14.0, 490.0, FAINT, &format!("IN {} LUFS", lvl(levels.band_in[0])));
    c.text(TINY, 14.0, 502.0, FAINT, &format!("OUT {} LUFS", lvl(levels.band_in[1])));

    // ---- 右窄条 ----
    strip(c, v, levels);

    // 标题带右上两颗小旋钮下面不画名字（截图里只有 +0.0 dB 的读数，由框架画）。
    let _ = get;
}

pub struct DsOzone10Kind;

impl Kind for DsOzone10Kind {
    const SPEC: &'static Spec = SPEC;
    const CLAP_ID: &'static str = "org.openstudio.ds-ozone10";
    const CLAP_DESCRIPTION: &'static str = "DS Studio's Ozone 10 mastering chain";
    const CLAP_FEATURES: &'static [ClapFeature] = &[
        ClapFeature::AudioEffect,
        ClapFeature::Mastering,
        ClapFeature::Equalizer,
        ClapFeature::Compressor,
        ClapFeature::Stereo,
    ];
    const VST3_CLASS_ID: [u8; 16] = *b"DSStudioOzone100";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] = &[Vst3SubCategory::Fx];
}

pub type DsOzone10 = SmallFx<DsOzone10Kind>;

#[cfg(not(feature = "linked"))]
nih_export_clap!(DsOzone10);
#[cfg(not(feature = "linked"))]
nih_export_vst3!(DsOzone10);
os_plugkit::linked_clap_entry!(DsOzone10);

#[cfg(test)]
mod tests {
    use super::*;

    /// 每个设置都有控件（B1 的增益在频段条与下排 GAIN 各有一颗），且 id 的顺序就是参数的顺序。
    #[test]
    fn every_setting_has_a_control() {
        assert!(SETTINGS.len() <= ds_kit::MAX, "参数超过 {} 个", ds_kit::MAX);
        for (k, setting) in SETTINGS.iter().enumerate() {
            assert_eq!(SPEC.index(setting.id), Some(k), "{} 的顺序不对", setting.id);
            assert!(
                SPEC.controls.iter().any(|c| c.id() == setting.id),
                "{} 没有对应控件",
                setting.id
            );
        }
        // 只有 B1 有两颗（频段条里的 B1 与下排的 GAIN 是同一个参数）。
        for setting in SETTINGS.iter() {
            let n = SPEC.controls.iter().filter(|c| c.id() == setting.id).count();
            assert!(n == 1 || (setting.id == "b1" && n == 2), "{} 有 {n} 个控件", setting.id);
        }
    }

    /// 840×520 的密度：旋钮都在面板里，下排三颗在频段条下面、OUT 在窄条左边。
    #[test]
    fn the_controls_stay_inside_the_panel() {
        assert_eq!(SPEC.size, (840, 520));
        for c in SPEC.controls {
            match c {
                Control::Knob { id, cx, cy, r, .. } => {
                    assert!(*cx - *r - 2.0 >= 0.0 && *cx + *r + 2.0 <= 840.0, "{id} 出了左右边");
                    // 标题带里那两颗小旋钮在标题带内，别的旋钮都在标题带下面。
                    let top = if *cy < HEAD_H { 0.0 } else { HEAD_H };
                    assert!(*cy - *r - 2.0 >= top && *cy + *r + 2.0 <= 520.0, "{id} 出了上下边");
                    if *cy < HEAD_H {
                        assert!(*id == "gain" || *id == "makeup", "{id} 不该在标题带里");
                    }
                }
                Control::Segments { id, x0, x1, y, .. } => {
                    assert!(*x0 >= 0.0 && *x1 <= 840.0, "{id} 出了左右边");
                    assert!(*y >= HEAD_H && *y + 18.0 <= 520.0, "{id} 压到标题带或底边");
                }
                _ => panic!("Ozone 10 只有旋钮与分段按钮"),
            }
        }
        // OUT 旋钮在窄条左边（不压住窄条）。
        assert!(OUT_KNOB.0 + KNOB_R + 3.0 <= STRIP.x);
        // 频段条的 8 颗小旋钮在 8 个格子里。
        for i in 0..8 {
            let cell = Rect::new(band_x(i), BAND_Y, 78.0, BAND_H);
            let cx = band_cx(i);
            assert!(cell.x <= cx - 12.0 && cx + 12.0 <= cell.right(), "第 {i} 格的旋钮出了格子");
        }
        // 大 EQ 图、频段条、下排旋钮从上到下排开，不互相压。
        assert!(EQ_WELL.bottom() <= BAND_Y);
        assert!(BAND_Y + BAND_H <= 407.0);
        assert!(OUT_KNOB.1 + KNOB_R + 2.0 <= 520.0);
    }

    /// 三个工厂预设都写全了 28 个值，而且都在范围内；Default 就是新实例的起始值。
    #[test]
    fn the_presets_are_complete() {
        assert_eq!(SPEC.presets.len(), 3);
        assert_eq!(SPEC.presets[0].0, "Default");
        for (name, values) in SPEC.presets {
            assert_eq!(values.len(), SETTINGS.len(), "{name} 的预设没写全");
            for (k, &v) in values.iter().enumerate() {
                let (lo, hi) = SETTINGS[k].range;
                assert!((lo..=hi).contains(&v), "{name} 的第 {k} 个值 {v} 越界");
            }
        }
        let start: Vec<i32> = SETTINGS.iter().map(|s| s.start).collect();
        assert_eq!(*SPEC.presets[0].1, start[..], "Default 应该就是起始值");
    }

    /// 每个值写成文字再读回来还是同一个值；认不出的输入不猜。
    #[test]
    fn text_and_parse_round_trip() {
        for (k, setting) in SETTINGS.iter().enumerate() {
            for v in setting.range.0..=setting.range.1 {
                let t = text(k, v);
                assert_eq!(parse(k, &t), Some(v), "{} 的 {v}：{t}", setting.id);
            }
        }
        assert_eq!(text(HP, 60), "60 Hz");
        assert_eq!(text(EQL, -15), "-1.5 dB");
        assert_eq!(text(Q, 10), "1.00");
        assert_eq!(text(RATIO, 30), "3.0:1");
        assert_eq!(text(ATK, 20), "20 ms");
        assert_eq!(text(WIDTH, 100), "100%");
        assert_eq!(text(DITHER, 1), "On");
        assert_eq!(text(PHASE, 0), "Minimum");
        assert_eq!(text(MODE, 2), "Side");
        assert_eq!(text(TYPE, 1), "Shelf");
        // 带单位、不带单位、大写都认；越界夹回范围。
        assert_eq!(parse(HP, "60"), Some(60));
        assert_eq!(parse(HP, "60HZ"), Some(60));
        assert_eq!(parse(HP, "1k"), Some(500));
        assert_eq!(parse(EQL, "-1.5 dB"), Some(-15));
        assert_eq!(parse(THRESH, "-12"), Some(-120));
        assert_eq!(parse(RATIO, "3.0:1"), Some(30));
        assert_eq!(parse(ATK, "20MS"), Some(20));
        assert_eq!(parse(MIX, "150%"), Some(100));
        assert_eq!(parse(MODE, "mid"), Some(1));
        assert_eq!(parse(PHASE, "a"), Some(1));
        assert_eq!(parse(DITHER, "on"), Some(1));
        assert_eq!(parse(MIX, ""), None);
        assert_eq!(parse(MIX, "abc"), None);
    }

    /// CLAP / VST3 / 显示名都不能变（老工程与宿主按它们认插件）。
    #[test]
    fn the_ids_stay_the_same() {
        assert_eq!(DsOzone10Kind::CLAP_ID, "org.openstudio.ds-ozone10");
        assert_eq!(SPEC.name, "DS Ozone 10");
        assert_eq!(DsOzone10Kind::VST3_CLASS_ID, *b"DSStudioOzone100");
        assert_eq!(SPEC.settings[..10].iter().map(|s| s.id).collect::<Vec<_>>(), vec![
            "hp", "eql", "eqm", "eqh", "thresh", "ratio", "width", "ceiling", "dither", "mix"
        ]);
    }

    // ---- DSP ----

    const SR: f64 = 48000.0;

    fn values() -> [i32; COUNT] {
        std::array::from_fn(|i| SETTINGS[i].start)
    }

    fn sine(freq: f64, n: usize, amp: f64) -> (Vec<f32>, Vec<f32>) {
        let mut l = vec![0.0f32; n];
        let mut r = vec![0.0f32; n];
        for i in 0..n {
            let s = (std::f64::consts::TAU * freq * i as f64 / SR).sin() * amp;
            l[i] = s as f32;
            r[i] = s as f32;
        }
        (l, r)
    }

    fn rms(x: &[f32], from: usize) -> f64 {
        let n = x.len() - from;
        let sum: f64 = x[from..].iter().map(|&s| (s as f64) * (s as f64)).sum();
        (sum / n as f64).sqrt()
    }

    fn run(v: &[i32], mut l: Vec<f32>, mut r: Vec<f32>) -> (Vec<f32>, Vec<f32>, dsp::Report) {
        let mut d = dsp::Ozone::new(SR);
        d.set(params(v));
        let rep = d.process(&mut l, &mut r);
        (l, r, rep)
    }

    /// 整条链能把一个正弦放过去，输出都是有限值（不会爆成 NaN / inf）。
    #[test]
    fn the_chain_passes_a_tone() {
        let (l, r) = sine(1000.0, 9600, 0.25);
        let (l, r, rep) = run(&values(), l, r);
        assert!(l.iter().all(|x| x.is_finite()) && r.iter().all(|x| x.is_finite()));
        assert!(rms(&l, 4800) > 0.05, "输出太小：{}", rms(&l, 4800));
        assert!(rep.peak_out > -30.0 && rep.lufs_out > -40.0);
    }

    /// maximizer 真的把输出压在 ceiling 上（阈值推得越狠，压得越多）。
    #[test]
    fn the_maximizer_holds_the_ceiling() {
        let mut v = values();
        v[CEILING] = -60; // -6 dB
        v[MTHR] = -120; // 推 12 dB
        let (l, r) = sine(300.0, 48000, 0.5);
        let (l, r, rep) = run(&v, l, r);
        let ceil = 10f64.powf(-6.0 / 20.0) as f32;
        let peak = l[2400..].iter().chain(r[2400..].iter()).fold(0.0f32, |m, &s| m.max(s.abs()));
        assert!(peak <= ceil * 1.02, "峰值 {peak} 超过天花板 {ceil}");
        assert!(rep.peak_out <= -6.0 + 0.2, "报告的输出峰值 {}", rep.peak_out);
    }

    /// EQ 的某一颗旋钮（B4 1 kHz）真的改变它那个频率的电平。
    #[test]
    fn an_eq_band_lifts_its_frequency() {
        let flat = {
            let (l, r) = sine(1000.0, 48000, 0.05);
            let (l, _, _) = run(&values(), l, r);
            rms(&l, 9600)
        };
        let mut v = values();
        v[EQM] = 90; // +9 dB
        let (l, r) = sine(1000.0, 48000, 0.05);
        let (l, _, _) = run(&v, l, r);
        let lifted = rms(&l, 9600);
        assert!(lifted > flat * 2.5, "{flat} → {lifted}");
    }

    /// 高通（B1 的频点）把低频切掉：60 Hz 的正弦比 1 kHz 的少一大截。
    #[test]
    fn the_high_pass_cuts_the_lows() {
        let mut v = values();
        v[HP] = 400;
        let (l, r) = sine(60.0, 48000, 0.25);
        let (l, _, _) = run(&v, l, r);
        let low = rms(&l, 9600);
        let (l2, r2) = sine(1000.0, 48000, 0.25);
        let (l2, _, _) = run(&v, l2, r2);
        let high = rms(&l2, 9600);
        assert!(low < high * 0.2, "60 Hz {low} / 1 kHz {high}");
    }

    /// 宽度 0 把左右合成单声道；宽度 200 把边声道放大。
    #[test]
    fn the_width_collapses_to_mono() {
        let mut v = values();
        v[WIDTH] = 0;
        let n = 9600;
        let mut l = vec![0.0f32; n];
        let r = vec![0.0f32; n];
        for i in 0..n {
            let s = (std::f64::consts::TAU * 440.0 * i as f64 / SR).sin() * 0.3;
            l[i] = s as f32;
        }
        let (l, r, _) = run(&v, l, r);
        // 前视延迟之后两个声道应该一模一样。
        let diff = l[1200..].iter().zip(r[1200..].iter()).fold(0.0f32, |m, (a, b)| m.max((a - b).abs()));
        assert!(diff < 1e-6, "左右差 {diff}");
    }

    /// 旁路是完全干声直通（不经过 EQ / 限幅）。
    #[test]
    fn bypass_passes_the_dry_signal() {
        let mut v = values();
        v[BYPASS] = 1;
        let (l, r) = sine(1000.0, 4800, 0.4);
        let (orig_l, _) = (l.clone(), r.clone());
        let (l, r, _) = run(&v, l, r);
        let diff = l.iter().zip(orig_l.iter()).fold(0.0f32, |m, (a, b)| m.max((a - b).abs()));
        let diff2 = r.iter().zip(orig_l.iter()).fold(0.0f32, |m, (a, b)| m.max((a - b).abs()));
        assert!(diff < 1e-6 && diff2 < 1e-6, "旁路有差：{diff} {diff2}");
    }

    /// 干湿 0% 时输出就是（前视延迟过的）干声。
    #[test]
    fn mix_zero_returns_the_delayed_dry() {
        let mut v = values();
        v[MIX] = 0;
        let (mut l, mut r) = sine(700.0, 9600, 0.3);
        let orig = l.clone();
        let rep = {
            let mut d = dsp::Ozone::new(SR);
            d.set(params(&v));
            d.process(&mut l, &mut r)
        };
        let _ = rep;
        let la = ((2.0 * 0.001 * SR).round() as usize).max(1);
        let diff = (0..(l.len() - la)).fold(0.0f32, |m, i| m.max((l[i + la] - orig[i]).abs()));
        assert!(diff < 1e-6, "干声没对齐：{diff}");
    }

    /// 抖动打开后，静音输入也会有一点噪声（关掉就完全没有）。
    #[test]
    fn dither_adds_a_little_noise() {
        let l = vec![0.0f32; 4800];
        let r = vec![0.0f32; 4800];
        let (l0, _, _) = run(&values(), l.clone(), r.clone());
        let mut v = values();
        v[DITHER] = 1;
        let (l1, _, _) = run(&v, l, r);
        let quiet = l0.iter().fold(0.0f32, |m, s| m.max(s.abs()));
        let noisy = l1.iter().fold(0.0f32, |m, s| m.max(s.abs()));
        assert!(quiet < 1e-7, "没开抖动却有 {quiet}");
        assert!(noisy > 1e-6 && noisy < 1e-3, "抖动幅度 {noisy}");
    }

    /// TYPE 切到 Shelf 时 B8（高架）与 Bell 的频响不一样；PHASE 切到 Analog 幅频不变（只改相位）。
    #[test]
    fn type_and_phase_change_the_dsp() {
        let mut v = values();
        v[B7] = 60; // B7（8 kHz）+6 dB
        let p_bell = params(&v);
        v[TYPE] = 1;
        let p_shelf = params(&v);
        // 4 kHz 处：Bell（Q 1 的峰值在 8 kHz）还提得挺多，Shelf（8 kHz 高架）到 4 kHz 已经落下去一半
        // 多，两者差 1 dB 以上，说明 TYPE 真的换了滤波器形状。
        let bell = dsp::curve_db(&p_bell, 4000.0);
        let shelf = dsp::curve_db(&p_shelf, 4000.0);
        assert!((shelf - bell).abs() > 0.5, "Bell {bell} / Shelf {shelf}");
        // PHASE 的 Analog 是全通：幅频一样。
        let mut v2 = values();
        v2[EQH] = 60;
        let a = dsp::curve_db(&params(&v2), 1000.0);
        v2[PHASE] = 1;
        let b = dsp::curve_db(&params(&v2), 1000.0);
        assert!((a - b).abs() < 1e-6, "全通改了幅频：{a} vs {b}");
    }

    /// 三段动态：阈值压下来时真的减增益，而且报告里能看到 GR。
    #[test]
    fn the_dynamics_take_gain_off() {
        let mut v = values();
        v[THRESH] = -240; // -24 dB
        v[RATIO] = 100; // 10:1
        let (l, r) = sine(1000.0, 48000, 0.5);
        let (l, _, rep) = run(&v, l, r);
        assert!(rep.gr > 6.0, "GR 只有 {}", rep.gr);
        let flat = {
            let (l, r) = sine(1000.0, 48000, 0.5);
            let (l, _, _) = run(&values(), l, r);
            rms(&l, 9600)
        };
        assert!(rms(&l, 9600) < flat * 0.6, "压完还这么响：{} vs {flat}", rms(&l, 9600));
    }

    /// `OZONE_PPM=<dir> cargo test -p ds-ozone10 --features linked,embed render_page -- --ignored`
    /// 把面板画成 PPM（P6），用来看版式（和 ds-kit 的 `SMALLFX_PNG` 一个用法；不想给 crate 加图片依赖，
    /// 所以直接写 PPM，谁要看就转成 PNG）。
    #[test]
    #[ignore]
    fn render_page() {
        use ds_kit::view::{self, Model, ViewState};

        struct Vals([i32; COUNT]);
        impl Model for Vals {
            fn norm(&self, id: &str) -> f32 {
                let Some(k) = SPEC.index(id) else { return 0.0 };
                let (lo, hi) = SETTINGS[k].range;
                ((self.0[k] - lo) as f32 / (hi - lo).max(1) as f32).clamp(0.0, 1.0)
            }
            fn plain(&self, id: &str) -> f32 {
                SPEC.index(id).map_or(0.0, |k| self.0[k] as f32)
            }
            fn text(&self, id: &str) -> String {
                SPEC.index(id).map_or_else(String::new, |k| text(k, self.0[k]))
            }
        }

        let Some(dir) = std::env::var_os("OZONE_PPM") else { return };
        let scale = 2.0f32;
        let (w, h) = ((SPEC.size.0 as f32 * scale) as u32, (SPEC.size.1 as f32 * scale) as u32);
        let mut c = os_ui::Canvas::new(w, h, scale).expect("canvas");
        let model = Vals(values());
        let state = ViewState { settings: values().to_vec(), ..ViewState::default() };
        let palette = os_plugkit::palette();
        view::paint(SPEC, &mut c, &palette, &model, &state, "", ds_kit::Levels { gr: 4.5, input: -12.3, output: -9.1, band_gr: [3.0, 5.0, 2.0], band_in: [-18.0, -15.5, SILENT] });
        let mut px = vec![0u32; (w * h) as usize];
        c.copy_to_xrgb(&mut px);
        let mut out = String::new();
        out.push_str("P6\n");
        out.push_str(&format!("{w} {h}\n255\n"));
        let mut bytes = out.into_bytes();
        for p in &px {
            bytes.push((p >> 16) as u8);
            bytes.push((p >> 8) as u8);
            bytes.push(*p as u8);
        }
        let path = std::path::Path::new(&dir).join("ozone10_panel.ppm");
        std::fs::write(&path, bytes).expect("write ppm");
        println!("{path:?}");
    }

    /// MODE：同样的 EQ 提量，Mid 模式作用在中置上（左右一样的信号被提起），Side 模式不碰它。
    #[test]
    fn mode_mid_and_side_route_the_eq() {
        let mut v = values();
        v[EQM] = 90; // B4 1 kHz +9 dB
        v[MODE] = 1; // Mid
        let (l, r) = sine(1000.0, 48000, 0.05);
        let (ml, _, _) = run(&v, l.clone(), r.clone());
        let mid = rms(&ml, 9600);
        v[MODE] = 2; // Side
        let (sl, _, _) = run(&v, l, r);
        let side = rms(&sl, 9600);
        assert!(mid > side * 2.0, "Mid {mid} / Side {side}");
    }

    /// 增益匹配把输出电平贴回输入（开之前 push 过 6 dB，开了以后接近原样）。
    #[test]
    fn gain_match_keeps_the_level() {
        let mut v = values();
        v[MTHR] = -180; // 推 18 dB
        v[MAKEUP] = 60; // 再 +6 dB
        let (l, r) = sine(1000.0, 96000, 0.1);
        // 增益匹配是每块末尾更新、下一块生效的，所以要多跑几块。
        let run_blocks = |v: &[i32]| -> Vec<f32> {
            let mut d = dsp::Ozone::new(SR);
            d.set(params(v));
            let mut out = Vec::new();
            for _ in 0..8 {
                let mut bl = l[..12000].to_vec();
                let mut br = r[..12000].to_vec();
                d.process(&mut bl, &mut br);
                out = bl;
            }
            out
        };
        let loud = rms(&run_blocks(&v), 6000);
        v[GMATCH] = 1;
        let matched = rms(&run_blocks(&v), 6000);
        assert!(loud > 0.1 && matched < loud * 0.5, "推响 {loud} / 匹配后 {matched}");
    }
}
