//! DS Nectar 3：DS Studio 的 人声链（照 EPSM「Choongtai Nectar 3」截图排的页面）。
//!
//! 32 个参数，DSP 在 [`dsp`]（`Chain`）：高通 → 3 段 EQ → 压缩 1 / 压缩 2（并联）→ 去齿 → 门限 →
//! 饱和 → 音高（移调 / 校正 / 共振峰 / 三声部和声）→ 延迟 → 混响 → ALM 限幅 → 声像/宽度 → 总干湿。
//!
//! 页面 840×560：顶部 NECTAR 3 字标 + 预设框（Clean Lead Vocal 等）+ Vintage / Modern / Dialogue 三个
//! 模式按钮；第二行 10 个模块卡（PITCH / EQ 1 / COMP 1 / COMP 2 / DE-ESSER / GATE / SAT / REVERB /
//! DELAY / HARMONY，`Segments` 切换 MODULE）；中部 3 行 9 列共 27 个旋钮（一参数一旋钮）；右侧
//! ALM · LIMITER 窄条（ALM TARGET / CEILING 两根推子 + PAN / WIDTH 两个旋钮 + IN / OUT 电平表）；
//! 底部一条 C 大调键盘 + 当前调式名。
//!
//! 参数顺序固定（保存状态按顺序读），前 14 个保持老版本（146 版）的顺序与含义，后面 18 个追加：
//! hp, deessf, deess, thresh, ratio, eql, eqm, eqh, sat, rev, dly, fb, dlymix, mix,
//! transpose, strength, speed, formant, form_scale, calib, key, comp_attack, comp_release,
//! comp_makeup, comp2, gate, harmony, alm_target, alm_ceiling, pan, width, module。

mod dsp;

use std::sync::Arc;

use ds_kit::{Card, Control, Kind, Levels, Mark, Meters, Setting, SmallFx, Sound, Spec, SILENT};
use nih_plug::prelude::*;
use os_ui::{Canvas, Color, Font, Rect};

/// 模块卡的档位名（顺序同 [`dsp::MODULE`]）。
const MODULE_NAMES: [&str; 10] = ["Pitch", "EQ 1", "Comp 1", "Comp 2", "De-Esser", "Gate", "Saturation", "Reverb", "Delay", "Harmony"];

/// 调式名：0 = 半音阶，1..12 = C..B 大调，13..24 = C..B 小调。
const KEY_NAMES: [&str; 25] = [
    "Chromatic", "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
    "Cm", "C#m", "Dm", "D#m", "Em", "Fm", "F#m", "Gm", "G#m", "Am", "A#m", "Bm",
];

/// 32 个设置（单位 / 范围照 [`dsp`] 的缩放：dB 类存 ×10，百分比类存 0..100，半音类存 ×10）。
const SETTINGS: [Setting; 32] = [
    Setting { id: "hp", name: "HP", range: (20, 500), start: 20, magnet: Some(20) },
    Setting { id: "deessf", name: "De-Ess Freq", range: (1000, 14000), start: 6000, magnet: None },
    Setting { id: "deess", name: "De-Ess", range: (0, 100), start: 0, magnet: Some(0) },
    Setting { id: "thresh", name: "Comp Thresh", range: (-480, 0), start: -180, magnet: Some(-180) },
    Setting { id: "ratio", name: "Comp Ratio", range: (10, 200), start: 30, magnet: Some(10) },
    Setting { id: "eql", name: "EQ Low", range: (-120, 120), start: 0, magnet: Some(0) },
    Setting { id: "eqm", name: "EQ Mid", range: (-120, 120), start: 0, magnet: Some(0) },
    Setting { id: "eqh", name: "EQ High", range: (-120, 120), start: 0, magnet: Some(0) },
    Setting { id: "sat", name: "Saturation", range: (0, 100), start: 0, magnet: Some(0) },
    Setting { id: "rev", name: "Reverb", range: (0, 100), start: 0, magnet: Some(0) },
    Setting { id: "dly", name: "Delay", range: (0, 1000), start: 120, magnet: Some(0) },
    Setting { id: "fb", name: "Feedback", range: (0, 95), start: 30, magnet: None },
    Setting { id: "dlymix", name: "Delay Mix", range: (0, 100), start: 0, magnet: Some(0) },
    Setting { id: "mix", name: "Mix", range: (0, 100), start: 100, magnet: Some(100) },
    Setting { id: "transpose", name: "Transpose", range: (-24, 24), start: 0, magnet: Some(0) },
    Setting { id: "strength", name: "Strength", range: (0, 100), start: 0, magnet: Some(0) },
    Setting { id: "speed", name: "Speed", range: (1, 100), start: 50, magnet: None },
    Setting { id: "formant", name: "Formant", range: (-120, 120), start: 0, magnet: Some(0) },
    Setting { id: "form_scale", name: "Form Scale", range: (0, 100), start: 0, magnet: Some(0) },
    Setting { id: "calib", name: "Calib A", range: (430, 450), start: 440, magnet: Some(440) },
    Setting { id: "key", name: "Key", range: (0, 24), start: 1, magnet: Some(0) },
    Setting { id: "comp_attack", name: "Comp Attack", range: (1, 100), start: 10, magnet: None },
    Setting { id: "comp_release", name: "Comp Release", range: (10, 1000), start: 120, magnet: None },
    Setting { id: "comp_makeup", name: "Comp Makeup", range: (0, 240), start: 0, magnet: Some(0) },
    Setting { id: "comp2", name: "Comp 2", range: (0, 100), start: 0, magnet: Some(0) },
    Setting { id: "gate", name: "Gate", range: (0, 100), start: 0, magnet: Some(0) },
    Setting { id: "harmony", name: "Harmony", range: (0, 100), start: 0, magnet: Some(0) },
    Setting { id: "alm_target", name: "ALM Target", range: (-600, 0), start: -180, magnet: Some(-180) },
    Setting { id: "alm_ceiling", name: "ALM Ceiling", range: (-120, 0), start: -1, magnet: Some(-1) },
    Setting { id: "pan", name: "Pan", range: (-100, 100), start: 0, magnet: Some(0) },
    Setting { id: "width", name: "Width", range: (-100, 100), start: 0, magnet: Some(0) },
    Setting { id: "module", name: "Module", range: (0, 9), start: 0, magnet: None },
];

/// 面板 840×560。
const PANEL: (u32, u32) = (840, 560);

/// 顶部预设框（框架把预设按钮画在这张卡片的顶部）。
const CARDS: [Card; 1] = [Card { x0: 520.0, x1: 820.0, y0: 6.0, y1: 44.0, heading: "" }];

/// 模块卡行（`Segments` 切换 MODULE）：横排 10 格。
const MODULE_SEG: (f32, f32, f32) = (8.0, 832.0, 52.0);

/// 中部 27 个旋钮：3 行 × 9 列（按参数下标 0..26 的顺序排，跳过 module）。
const KNOB_CX: [f32; 9] = [42.0, 108.0, 174.0, 240.0, 306.0, 372.0, 438.0, 504.0, 570.0];
const KNOB_CY: [f32; 3] = [150.0, 250.0, 350.0];
const KNOB_R: f32 = 20.0;

/// 旋钮短名（框架画在旋钮下面，66 px 间距下不叠字）。
const KNOB_CAPS: [&str; 27] = [
    "HP", "D-ESS F", "D-ESS", "THRESH", "RATIO", "EQ LOW", "EQ MID", "EQ HIGH", "SAT",
    "REVERB", "DELAY", "FDBK", "DLY MIX", "MIX", "TRANSP", "STRNG", "SPEED", "FORM",
    "F-SCALE", "CALIB", "KEY", "C-ATK", "C-REL", "C-GAIN", "COMP2", "GATE", "HARM",
];

const CONTROLS: [Control; 32] = [
    Control::Knob { id: "hp", cx: KNOB_CX[0], cy: KNOB_CY[0], r: KNOB_R, caption: KNOB_CAPS[0], bipolar: false },
    Control::Knob { id: "deessf", cx: KNOB_CX[1], cy: KNOB_CY[0], r: KNOB_R, caption: KNOB_CAPS[1], bipolar: false },
    Control::Knob { id: "deess", cx: KNOB_CX[2], cy: KNOB_CY[0], r: KNOB_R, caption: KNOB_CAPS[2], bipolar: false },
    Control::Knob { id: "thresh", cx: KNOB_CX[3], cy: KNOB_CY[0], r: KNOB_R, caption: KNOB_CAPS[3], bipolar: false },
    Control::Knob { id: "ratio", cx: KNOB_CX[4], cy: KNOB_CY[0], r: KNOB_R, caption: KNOB_CAPS[4], bipolar: false },
    Control::Knob { id: "eql", cx: KNOB_CX[5], cy: KNOB_CY[0], r: KNOB_R, caption: KNOB_CAPS[5], bipolar: false },
    Control::Knob { id: "eqm", cx: KNOB_CX[6], cy: KNOB_CY[0], r: KNOB_R, caption: KNOB_CAPS[6], bipolar: false },
    Control::Knob { id: "eqh", cx: KNOB_CX[7], cy: KNOB_CY[0], r: KNOB_R, caption: KNOB_CAPS[7], bipolar: false },
    Control::Knob { id: "sat", cx: KNOB_CX[8], cy: KNOB_CY[0], r: KNOB_R, caption: KNOB_CAPS[8], bipolar: false },
    Control::Knob { id: "rev", cx: KNOB_CX[0], cy: KNOB_CY[1], r: KNOB_R, caption: KNOB_CAPS[9], bipolar: false },
    Control::Knob { id: "dly", cx: KNOB_CX[1], cy: KNOB_CY[1], r: KNOB_R, caption: KNOB_CAPS[10], bipolar: false },
    Control::Knob { id: "fb", cx: KNOB_CX[2], cy: KNOB_CY[1], r: KNOB_R, caption: KNOB_CAPS[11], bipolar: false },
    Control::Knob { id: "dlymix", cx: KNOB_CX[3], cy: KNOB_CY[1], r: KNOB_R, caption: KNOB_CAPS[12], bipolar: false },
    Control::Knob { id: "mix", cx: KNOB_CX[4], cy: KNOB_CY[1], r: KNOB_R, caption: KNOB_CAPS[13], bipolar: false },
    Control::Knob { id: "transpose", cx: KNOB_CX[5], cy: KNOB_CY[1], r: KNOB_R, caption: KNOB_CAPS[14], bipolar: false },
    Control::Knob { id: "strength", cx: KNOB_CX[6], cy: KNOB_CY[1], r: KNOB_R, caption: KNOB_CAPS[15], bipolar: false },
    Control::Knob { id: "speed", cx: KNOB_CX[7], cy: KNOB_CY[1], r: KNOB_R, caption: KNOB_CAPS[16], bipolar: false },
    Control::Knob { id: "formant", cx: KNOB_CX[8], cy: KNOB_CY[1], r: KNOB_R, caption: KNOB_CAPS[17], bipolar: false },
    Control::Knob { id: "form_scale", cx: KNOB_CX[0], cy: KNOB_CY[2], r: KNOB_R, caption: KNOB_CAPS[18], bipolar: false },
    Control::Knob { id: "calib", cx: KNOB_CX[1], cy: KNOB_CY[2], r: KNOB_R, caption: KNOB_CAPS[19], bipolar: false },
    Control::Knob { id: "key", cx: KNOB_CX[2], cy: KNOB_CY[2], r: KNOB_R, caption: KNOB_CAPS[20], bipolar: false },
    Control::Knob { id: "comp_attack", cx: KNOB_CX[3], cy: KNOB_CY[2], r: KNOB_R, caption: KNOB_CAPS[21], bipolar: false },
    Control::Knob { id: "comp_release", cx: KNOB_CX[4], cy: KNOB_CY[2], r: KNOB_R, caption: KNOB_CAPS[22], bipolar: false },
    Control::Knob { id: "comp_makeup", cx: KNOB_CX[5], cy: KNOB_CY[2], r: KNOB_R, caption: KNOB_CAPS[23], bipolar: false },
    Control::Knob { id: "comp2", cx: KNOB_CX[6], cy: KNOB_CY[2], r: KNOB_R, caption: KNOB_CAPS[24], bipolar: false },
    Control::Knob { id: "gate", cx: KNOB_CX[7], cy: KNOB_CY[2], r: KNOB_R, caption: KNOB_CAPS[25], bipolar: false },
    Control::Knob { id: "harmony", cx: KNOB_CX[8], cy: KNOB_CY[2], r: KNOB_R, caption: KNOB_CAPS[26], bipolar: false },
    Control::Fader { id: "alm_target", x: 644.0, top: 120.0, bot: 220.0, label: "TARGET", col: ACCENT, bipolar: false, marks: &[] },
    Control::Fader { id: "alm_ceiling", x: 712.0, top: 120.0, bot: 220.0, label: "CEILING", col: ACCENT, bipolar: false, marks: &[] },
    Control::Knob { id: "pan", cx: 660.0, cy: 300.0, r: 18.0, caption: "PAN", bipolar: true },
    Control::Knob { id: "width", cx: 770.0, cy: 300.0, r: 18.0, caption: "WIDTH", bipolar: true },
    Control::Segments { id: "module", x0: MODULE_SEG.0, x1: MODULE_SEG.1, y: MODULE_SEG.2, names: &MODULE_NAMES },
];

// ---------------------------------------------------------------------------------------------------------------
// 配色：照截图——深色面板 + 橙色强调（Nectar 3 的暖橙）。

const PANEL_TOP: Color = Color::rgb(0x23262B);
const PANEL_BOTTOM: Color = Color::rgb(0x15171A);
const HEAD: Color = Color::rgb(0x2B2F35);
const HEAD_LINE: Color = Color::rgb(0x3A3F47);
const ACCENT: Color = Color::rgb(0xF2922C);
const ACCENT_DIM: Color = Color::rgb(0x7A4A16);
const INK: Color = Color::rgb(0xE8E4DD);
const DIM: Color = Color::rgb(0x8E9399);
const WELL_BG: Color = Color::rgb(0x0E0F12);
const WELL_LINE: Color = Color::rgb(0x33373E);
const GRID: Color = Color::rgb(0x23262B);

const TITLE: Font = Font::new(26).bold();
const GROUP: Font = Font::new(13).bold();
const TINY: Font = Font::new(11);

/// 三个模式按钮的位置（Vintage / Modern / Dialogue，画在标题带里）。
const MODE_LABELS: [(f32, &str); 3] = [(300.0, "VINTAGE"), (382.0, "MODERN"), (466.0, "DIALOGUE")];

/// 右侧窄条里 IN / OUT 电平表的位置。
const ALM_WELL: Rect = Rect::new(632.0, 336.0, 192.0, 90.0);

/// 键盘：白键 C3..B4，起点与键宽。
const KEYS_TOP: f32 = 428.0;
const KEYS_BOTTOM: f32 = 548.0;
const KEY_X0: f32 = 8.0;
const KEY_W: f32 = 26.0;

/// 把 dB×10 的整数显示成一位小数 dB。
fn db10(v: i32) -> String {
    format!("{:.1} dB", v as f32 / 10.0)
}

/// 半音×10 的整数显示成带符号半音。
fn st10(v: i32) -> String {
    let s = v as f32 / 10.0;
    if s > 0.0 { format!("+{s:.1} st") } else if s < 0.0 { format!("{s:.1} st") } else { "0 st".to_string() }
}

fn text(setting: usize, v: i32) -> String {
    match setting {
        dsp::HP => format!("{v} Hz"),
        dsp::DEESSF => format!("{v} Hz"),
        dsp::DEESS | dsp::SAT | dsp::REV | dsp::DLYMIX | dsp::MIX | dsp::STRENGTH | dsp::FORM_SCALE | dsp::COMP2 | dsp::GATE | dsp::HARMONY => format!("{v}%"),
        dsp::THRESH | dsp::EQL | dsp::EQM | dsp::EQH | dsp::COMP_MAKEUP | dsp::ALM_TARGET | dsp::ALM_CEILING => db10(v),
        dsp::RATIO => format!("{:.1}:1", v as f32 / 10.0),
        dsp::DLY => format!("{v} ms"),
        dsp::FB => format!("{v}%"),
        dsp::TRANSPOSE => {
            if v > 0 { format!("+{v} st") } else if v < 0 { format!("{v} st") } else { "0 st".to_string() }
        }
        dsp::SPEED => format!("{v}"),
        dsp::FORMANT => st10(v),
        dsp::CALIB => format!("{v} Hz"),
        dsp::KEY => KEY_NAMES[v.clamp(0, 24) as usize].to_string(),
        dsp::COMP_ATTACK | dsp::COMP_RELEASE => format!("{v} ms"),
        dsp::PAN => match v.signum() {
            1 => format!("{v} R"),
            0 => "C".to_string(),
            _ => format!("{} L", -v),
        },
        dsp::WIDTH => format!("{v}%"),
        dsp::MODULE => MODULE_NAMES[v.clamp(0, 9) as usize].to_string(),
        _ => format!("{v}"),
    }
}

/// `text` 的逆：认 Hz / dB / ms / % / st / :1 / R / L 后缀，也认纯数字。
fn parse(setting: usize, s: &str) -> Option<i32> {
    let t = s.trim();
    if setting == dsp::MODULE {
        let q = t.to_ascii_lowercase();
        return MODULE_NAMES.iter().position(|n| n.eq_ignore_ascii_case(t))
            .or_else(|| MODULE_NAMES.iter().position(|n| q.starts_with(&n.to_ascii_lowercase())))
            .map(|i| i as i32);
    }
    if setting == dsp::KEY {
        let q = t.to_ascii_lowercase();
        return KEY_NAMES.iter().position(|n| n.eq_ignore_ascii_case(t))
            .or_else(|| KEY_NAMES.iter().position(|n| q.starts_with(&n.to_ascii_lowercase())))
            .map(|i| i as i32);
    }
    let low = t.to_ascii_lowercase();
    if setting == dsp::PAN && low == "c" {
        return Some(0);
    }
    let (num, unit) = if let Some(n) = low.strip_suffix("hz") {
        (&t[..n.len()], "hz")
    } else if let Some(n) = low.strip_suffix("ms") {
        (&t[..n.len()], "ms")
    } else if let Some(n) = low.strip_suffix("db") {
        (&t[..n.len()], "db")
    } else if let Some(n) = low.strip_suffix("st") {
        (&t[..n.len()], "st")
    } else if let Some(n) = low.strip_suffix(":1") {
        (&t[..n.len()], "ratio")
    } else if let Some(n) = low.strip_suffix('r') {
        (&t[..n.len()], "r")
    } else if let Some(n) = low.strip_suffix('l') {
        (&t[..n.len()], "l")
    } else if let Some(n) = low.strip_suffix('%') {
        (&t[..n.len()], "%")
    } else {
        (t, "")
    };
    let f: f64 = num.trim().parse().ok()?;
    if !f.is_finite() {
        return None;
    }
    let scaled = match setting {
        dsp::THRESH | dsp::EQL | dsp::EQM | dsp::EQH | dsp::COMP_MAKEUP | dsp::ALM_TARGET | dsp::ALM_CEILING => f * 10.0,
        dsp::RATIO => f * 10.0,
        dsp::FORMANT => f * 10.0,
        dsp::PAN if unit == "l" => -f,
        dsp::PAN if unit == "r" => f,
        _ => f,
    };
    let (lo, hi) = SETTINGS.get(setting)?.range;
    Some((scaled.round() as i32).clamp(lo, hi))
}

/// 四个工厂预设（值顺序同 [`SETTINGS`]）。
const PRESETS: &[(&str, &[i32])] = &[
    ("Clean Lead Vocal", &[20, 6000, 20, -180, 30, 0, 0, 0, 0, 0, 120, 30, 0, 100, 0, 40, 50, 0, 0, 440, 1, 10, 120, 0, 0, 0, 0, -180, -1, 0, 0, 0]),
    ("Vintage", &[60, 7000, 40, -200, 40, 20, 0, -10, 30, 40, 160, 35, 20, 100, 0, 30, 40, 0, 0, 440, 1, 15, 160, 20, 0, 0, 0, -160, -1, 0, 20, 0]),
    ("Modern", &[40, 8000, 50, -160, 25, 0, 10, 30, 20, 20, 90, 25, 10, 100, 0, 60, 60, 0, 0, 440, 1, 8, 100, 10, 20, 0, 20, -180, -1, 0, 0, 0]),
    ("Dialogue", &[100, 5000, 30, -220, 35, 30, 10, 0, 10, 0, 0, 0, 0, 100, 0, 20, 30, 0, 0, 440, 1, 20, 200, 20, 0, 10, 0, -120, -1, 0, 0, 0]),
];

// ---------------------------------------------------------------------------------------------------------------
// 绘制

fn backdrop(c: &mut Canvas, panel: Rect) {
    c.fill_rect_gradient(panel, PANEL_TOP, PANEL_BOTTOM, 0.0);
    // 标题带
    c.fill_rect(Rect::new(0.0, 0.0, panel.w, 48.0), HEAD);
    c.fill_rect(Rect::new(0.0, 46.0, panel.w, 2.0), HEAD_LINE);
    // 右侧 ALM 井
    c.fill_rrect(ALM_WELL, 8.0, WELL_BG);
    c.stroke_rrect(ALM_WELL.inset(1.0), 8.0, 2.0, WELL_LINE);
}

fn centered(c: &mut Canvas, f: Font, cx: f32, y: f32, col: Color, s: &str) {
    let w = c.text_width(f, s);
    c.text(f, (cx - w / 2.0).round(), y, col, s);
}

/// 电平条长度（0..1）。
fn bar_len(db: f32) -> f32 {
    let d = if db.is_finite() { db.clamp(SILENT, 0.0) } else { SILENT };
    ((d - SILENT) / -SILENT).clamp(0.0, 1.0)
}

/// 电平条：IN / OUT 两条。
fn meter_bar(c: &mut Canvas, y: f32, label: &str, db: f32) {
    c.text(TINY, ALM_WELL.x + 10.0, y, DIM, label);
    let x0 = ALM_WELL.x + 34.0;
    let w = ALM_WELL.w - 44.0;
    c.fill_rect(Rect::new(x0, y + 2.0, w, 8.0), GRID);
    let f = bar_len(db);
    if f > 0.0 {
        c.fill_rect(Rect::new(x0, y + 2.0, w * f, 8.0), if label == "IN" { ACCENT_DIM } else { ACCENT });
    }
    c.text_right(TINY, ALM_WELL.right() - 10.0, y, DIM, &format!("{db:.0}"));
}

fn paint(c: &mut Canvas, _area: Rect, v: &[i32], levels: Levels) {
    let get = |k: usize| v.get(k).copied().unwrap_or(0);

    // 标题带字标
    c.text(TITLE, 18.0, 12.0, ACCENT, "NECTAR 3");
    // 三个模式按钮（Vintage / Modern / Dialogue：画成小胶囊）
    for &(cx, name) in MODE_LABELS.iter() {
        let w = c.text_width(GROUP, name) + 14.0;
        c.fill_rrect(Rect::new(cx, 12.0, w, 24.0), 12.0, WELL_BG);
        c.stroke_rrect(Rect::new(cx, 12.0, w, 24.0), 12.0, 1.5, WELL_LINE);
        centered(c, GROUP, cx + w / 2.0, 18.0, INK, name);
    }

    // 当前模块说明（模块卡下面一行）
    let module = get(dsp::MODULE).clamp(0, 9) as usize;
    c.text(TINY, 12.0, 86.0, DIM, &format!("Module: {}", MODULE_NAMES[module]));

    // 右侧 ALM 井里的 IN / OUT 表
    meter_bar(c, ALM_WELL.y + 8.0, "IN", levels.input);
    meter_bar(c, ALM_WELL.y + 30.0, "OUT", levels.output);
    // 音高读数（levels.band_in = [f0 Hz, cents, corr]）
    let f0 = levels.band_in[0];
    let cents = levels.band_in[1];
    if f0 > 20.0 {
        c.text(TINY, ALM_WELL.x + 10.0, ALM_WELL.y + 56.0, INK, &format!("{f0:.0} Hz"));
        c.text(TINY, ALM_WELL.x + 90.0, ALM_WELL.y + 56.0, DIM, &format!("{cents:+.0} c"));
    } else {
        c.text(TINY, ALM_WELL.x + 10.0, ALM_WELL.y + 56.0, DIM, "— Hz");
    }

    // 底部键盘 + 当前调式名
    let key = get(dsp::KEY).clamp(0, 24) as usize;
    c.text(GROUP, 12.0, KEYS_TOP - 20.0, INK, &format!("KEY: {}", KEY_NAMES[key]));
    draw_keyboard(c);
}

/// C 大调键盘（白键 + 黑键），纯装饰（KEY 由旋钮/输入改）。
fn draw_keyboard(c: &mut Canvas) {
    let white = [0, 2, 4, 5, 7, 9, 11]; // 白键的半音偏移
    // 白键
    let mut x = KEY_X0;
    for oct in 0..2 {
        for &off in white.iter() {
            let _midi = 48 + oct * 12 + off; // C3 = 48
            c.fill_rect(Rect::new(x, KEYS_TOP, KEY_W - 2.0, KEYS_BOTTOM - KEYS_TOP), Color::rgb(0xE8E4DD));
            x += KEY_W;
        }
    }
    // 黑键
    x = KEY_X0;
    for _oct in 0..2 {
        for &off in white.iter() {
            if off != 0 && off != 5 {
                let bw = KEY_W * 0.6;
                let bx = x - bw / 2.0;
                c.fill_rect(Rect::new(bx, KEYS_TOP, bw, (KEYS_BOTTOM - KEYS_TOP) * 0.6), Color::rgb(0x1A1C20));
            }
            x += KEY_W;
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// 声音

struct Nectar3Sound {
    chain: dsp::Chain,
    v: [i32; 32],
}

impl Sound for Nectar3Sound {
    fn set(&mut self, v: &[i32]) {
        for (i, slot) in self.v.iter_mut().enumerate() {
            if let Some(x) = v.get(i) {
                *slot = *x;
            }
        }
        self.chain.configure(&self.v);
    }
    fn set_sample_rate(&mut self, rate: u32) {
        self.chain.set_sample_rate(rate as f64);
        self.chain.configure(&self.v);
    }
    fn reset(&mut self) {
        self.chain.reset();
    }
    fn process(&mut self, left: &mut [f32], right: &mut [f32]) {
        self.chain.process(left, right);
    }
    fn set_meters(&mut self, meters: Arc<Meters>) {
        self.chain.set_meters(meters);
    }
}

fn sound(rate: u32, v: &[i32]) -> Box<dyn Sound> {
    let mut s = Nectar3Sound { chain: dsp::Chain::new(rate as f64), v: [0; 32] };
    s.v = std::array::from_fn(|i| SETTINGS[i].start);
    s.set(v);
    Box::new(s)
}

pub const SPEC: &Spec = &Spec {
    name: "DS Nectar 3",
    word: "NECTAR 3",
    about: "DS Studio's vocal production suite",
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
    mark: Mark { x: 832.0, y: 552.0, anchor: 1.0, stacked: false },
    hint: None,
    labels: &[],
    text,
    parse,
    sound,
    paint: Some(paint),
    backdrop: Some(backdrop),
    accent: Some(ACCENT),
    brand: false,
    presets: PRESETS,
    rings: true,
};

pub struct DsNectar3Kind;

impl Kind for DsNectar3Kind {
    const SPEC: &'static Spec = SPEC;
    const CLAP_ID: &'static str = "org.openstudio.ds-nectar3";
    const CLAP_DESCRIPTION: &'static str = "DS Studio's vocal production suite";
    const CLAP_FEATURES: &'static [ClapFeature] = &[
        ClapFeature::AudioEffect,
        ClapFeature::PitchCorrection,
        ClapFeature::Compressor,
        ClapFeature::Equalizer,
        ClapFeature::MultiEffects,
    ];
    const VST3_CLASS_ID: [u8; 16] = *b"DSStudioNectar30";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] = &[Vst3SubCategory::Fx];
}

pub type DsNectar3 = SmallFx<DsNectar3Kind>;

#[cfg(not(feature = "linked"))]
nih_export_clap!(DsNectar3);
#[cfg(not(feature = "linked"))]
nih_export_vst3!(DsNectar3);
os_plugkit::linked_clap_entry!(DsNectar3);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_setting_has_one_control_and_the_knobs_stay_inside() {
        assert_eq!(SPEC.controls.len(), SETTINGS.len());
        for (k, setting) in SETTINGS.iter().enumerate() {
            assert_eq!(SPEC.index(setting.id), Some(k), "{} 的顺序不对", setting.id);
            assert_eq!(SPEC.controls.iter().filter(|c| c.id() == setting.id).count(), 1, "{} 没有唯一控件", setting.id);
        }
        for c in SPEC.controls {
            if let Control::Knob { cx, cy, r, .. } = c {
                assert!(*cx - *r >= 0.0 && *cx + *r <= PANEL.0 as f32, "{cx}");
                assert!(*cy - *r >= 0.0 && *cy + *r <= PANEL.1 as f32, "{cy}");
            }
        }
    }

    #[test]
    fn the_first_fourteen_ids_keep_the_old_order() {
        let old = ["hp", "deessf", "deess", "thresh", "ratio", "eql", "eqm", "eqh", "sat", "rev", "dly", "fb", "dlymix", "mix"];
        for (k, id) in old.iter().enumerate() {
            assert_eq!(SPEC.index(id), Some(k), "{id} 不在老位置");
        }
    }

    #[test]
    fn value_texts_round_trip() {
        for (i, s) in SETTINGS.iter().enumerate() {
            let t = text(i, s.start);
            assert!(!t.is_empty());
            assert!(parse(i, &t).is_some(), "parse {} from {t}", s.id);
        }
        // 特殊格式
        assert_eq!(text(dsp::RATIO, 30), "3.0:1");
        assert_eq!(text(dsp::PAN, 0), "C");
        assert_eq!(text(dsp::TRANSPOSE, 12), "+12 st");
        assert_eq!(parse(dsp::KEY, "Am"), Some(22));
        assert_eq!(parse(dsp::MODULE, "Reverb"), Some(7));
        assert_eq!(parse(dsp::THRESH, "-18.0 dB"), Some(-180));
    }

    #[test]
    fn presets_are_complete_and_in_range() {
        for (name, values) in SPEC.presets {
            assert_eq!(values.len(), SETTINGS.len(), "{name} 的预设没写全");
            for (k, &v) in values.iter().enumerate() {
                let (lo, hi) = SETTINGS[k].range;
                assert!((lo..=hi).contains(&v), "{name} 的第 {k} 个值 {v} 越界");
            }
        }
    }
}
