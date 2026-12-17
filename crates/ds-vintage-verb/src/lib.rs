//! DS VintageVerb：DS Studio 的老式板式混响，照 Valhalla VintageVerb 4.0.0 截图排的页面。
//!
//! 17 个参数，DSP 在 [`dsp`]（`VintageVerb`）：预延迟 → 低切 → 梳状早反射 → 全通晚反射 → 早/晚混合 →
//! 阻尼低通 → 低架 → 高架 → 干湿。Attack 是早反射起音，Mode 换反馈区间与全通长度，Color 换阻尼/调制。
//!
//! 页面 840×560（红黑面板）：左上 "DS VintageVerb" 字标 + 右上 "Version 4.0.0"；左列 MIX / PREDELAY 两个
//! 旋钮；中间大 DECAY 同心环（显示 RT60 秒数）；右侧 5 列参数区：DAMPING（HighFreq / HighShelf / BassFreq /
//! BassMult）、SHAPE（Size / Attack）、DIFF（Early / Late）、MOD（Rate / Depth）、EQ（HighCut / LowCut）；
//! 底部三行下拉条：MODE [Concert Hall]、COLOR [1970s]、PRESETS [Default] + 一行描述 + BYPASS。
//!
//! 参数顺序固定（保存状态按顺序读），前 9 个保持老版本（146 版）的顺序与含义，后面 8 个追加：
//! decay, size, mod, mod_rate, high_cut, low_cut, color, predelay, mix,
//! highfreq, highshelf, bassfreq, bassmult, attack, early, late, mode。

mod dsp;

use std::sync::Arc;

use ds_kit::{Card, Control, Kind, Levels, Mark, Meters, Setting, SmallFx, Sound, Spec};
use nih_plug::prelude::*;
use os_ui::{Canvas, Color, Font, Rect};

/// 参数下标（顺序固定）。
const DECAY: usize = 0;
const SIZE: usize = 1;
const MOD: usize = 2;
const MOD_RATE: usize = 3;
const HIGH_CUT: usize = 4;
const LOW_CUT: usize = 5;
const COLOR: usize = 6;
const PREDELAY: usize = 7;
const MIX: usize = 8;
const HIGHFREQ: usize = 9;
const HIGHSHELF: usize = 10;
const BASSFREQ: usize = 11;
const BASSMULT: usize = 12;
const ATTACK: usize = 13;
const EARLY: usize = 14;
const LATE: usize = 15;
const MODE: usize = 16;

/// Color 三档名。
const COLOR_NAMES: [&str; 3] = ["1970s", "1980s", "Now"];
/// Mode 六档名（顺序同 [`dsp::MODES`]）。
const MODE_NAMES: [&str; 6] = ["Concert Hall", "Vintage Plate", "Room", "Chamber", "Sanctuary", "Tile"];

/// 17 个设置（dB 类存 ×10）。
const SETTINGS: [Setting; 17] = [
    Setting { id: "decay", name: "Decay", range: (0, 100), start: 55, magnet: None },
    Setting { id: "size", name: "Size", range: (0, 100), start: 50, magnet: None },
    Setting { id: "mod", name: "Mod Depth", range: (0, 100), start: 30, magnet: None },
    Setting { id: "mod_rate", name: "Mod Rate", range: (0, 100), start: 50, magnet: None },
    Setting { id: "high_cut", name: "High Cut", range: (0, 100), start: 55, magnet: None },
    Setting { id: "low_cut", name: "Low Cut", range: (0, 100), start: 30, magnet: None },
    Setting { id: "color", name: "Color", range: (0, 2), start: 1, magnet: None },
    Setting { id: "predelay", name: "Predelay", range: (0, 150), start: 15, magnet: Some(0) },
    Setting { id: "mix", name: "Mix", range: (0, 100), start: 30, magnet: None },
    Setting { id: "highfreq", name: "High Freq", range: (2000, 20000), start: 8000, magnet: Some(8000) },
    Setting { id: "highshelf", name: "High Shelf", range: (-240, 0), start: 0, magnet: Some(0) },
    Setting { id: "bassfreq", name: "Bass Freq", range: (50, 1000), start: 700, magnet: Some(700) },
    Setting { id: "bassmult", name: "Bass Mult", range: (-120, 120), start: 0, magnet: Some(0) },
    Setting { id: "attack", name: "Attack", range: (0, 100), start: 0, magnet: Some(0) },
    Setting { id: "early", name: "Early", range: (0, 100), start: 100, magnet: Some(100) },
    Setting { id: "late", name: "Late", range: (0, 100), start: 100, magnet: Some(100) },
    Setting { id: "mode", name: "Mode", range: (0, 5), start: 0, magnet: None },
];

/// 面板 840×560。
const PANEL: (u32, u32) = (840, 560);

/// 顶部预设框。
const CARDS: [Card; 1] = [Card { x0: 520.0, x1: 820.0, y0: 6.0, y1: 42.0, heading: "" }];

/// 底部三根下拉条（MODE / COLOR / PRESETS）。
const BAR_Y: [f32; 3] = [486.0, 512.0, 538.0];

/// 左列两个大旋钮（MIX / PREDELAY）。
const LEFT_X: f32 = 120.0;
/// 中间大 DECAY 环。
const DECAY_CX: f32 = 330.0;
const DECAY_CY: f32 = 260.0;
const DECAY_R: f32 = 92.0;
/// 右侧 5 列参数区：每列 2~4 个旋钮。
const COLS_X: [f32; 5] = [520.0, 600.0, 680.0, 760.0, 820.0];

const CONTROLS: [Control; 17] = [
    Control::Knob { id: "mix", cx: LEFT_X, cy: 140.0, r: 30.0, caption: "MIX", bipolar: false },
    Control::Knob { id: "predelay", cx: LEFT_X, cy: 240.0, r: 30.0, caption: "PREDELAY", bipolar: false },
    Control::Knob { id: "decay", cx: DECAY_CX, cy: DECAY_CY, r: DECAY_R, caption: "DECAY", bipolar: false },
    Control::Knob { id: "highfreq", cx: COLS_X[0], cy: 130.0, r: 16.0, caption: "HighFreq", bipolar: false },
    Control::Knob { id: "highshelf", cx: COLS_X[0], cy: 190.0, r: 16.0, caption: "HighShelf", bipolar: false },
    Control::Knob { id: "bassfreq", cx: COLS_X[0], cy: 250.0, r: 16.0, caption: "BassFreq", bipolar: false },
    Control::Knob { id: "bassmult", cx: COLS_X[0], cy: 310.0, r: 16.0, caption: "BassMult", bipolar: true },
    Control::Knob { id: "size", cx: COLS_X[1], cy: 130.0, r: 16.0, caption: "Size", bipolar: false },
    Control::Knob { id: "attack", cx: COLS_X[1], cy: 190.0, r: 16.0, caption: "Attack", bipolar: false },
    Control::Knob { id: "early", cx: COLS_X[2], cy: 130.0, r: 16.0, caption: "Early", bipolar: false },
    Control::Knob { id: "late", cx: COLS_X[2], cy: 190.0, r: 16.0, caption: "Late", bipolar: false },
    Control::Knob { id: "mod_rate", cx: COLS_X[3], cy: 130.0, r: 16.0, caption: "Rate", bipolar: false },
    Control::Knob { id: "mod", cx: COLS_X[3], cy: 190.0, r: 16.0, caption: "Depth", bipolar: false },
    Control::Knob { id: "high_cut", cx: COLS_X[4], cy: 130.0, r: 16.0, caption: "HighCut", bipolar: false },
    Control::Knob { id: "low_cut", cx: COLS_X[4], cy: 190.0, r: 16.0, caption: "LowCut", bipolar: false },
    Control::Segments { id: "color", x0: 280.0, x1: 480.0, y: BAR_Y[1], names: &COLOR_NAMES },
    Control::Segments { id: "mode", x0: 280.0, x1: 540.0, y: BAR_Y[0], names: &MODE_NAMES },
];

/// 右侧 5 列的分组标题（DAMPING / SHAPE / DIFF / MOD / EQ）。
const COL_HEADINGS: [(f32, &str); 5] = [
    (COLS_X[0], "DAMPING"),
    (COLS_X[1], "SHAPE"),
    (COLS_X[2], "DIFF"),
    (COLS_X[3], "MOD"),
    (COLS_X[4], "EQ"),
];

// ---------------------------------------------------------------------------------------------------------------
// 配色：照 Valhalla VintageVerb 截图——暗红/黑渐变 + 橙红强调。

const PANEL_TOP: Color = Color::rgb(0x2B1414);
const PANEL_BOTTOM: Color = Color::rgb(0x120808);
const HEAD_LINE: Color = Color::rgb(0x4A2020);
const ACCENT: Color = Color::rgb(0xE05A3C);
const ACCENT_DIM: Color = Color::rgb(0x8A3020);
const INK: Color = Color::rgb(0xE8DCD4);
const DIM: Color = Color::rgb(0x9C8478);
const WELL_BG: Color = Color::rgb(0x1A0C0C);
const WELL_LINE: Color = Color::rgb(0x3A1E1A);
const GOLD: Color = Color::rgb(0xE0A03C);

const TITLE: Font = Font::new(24).bold();
const GROUP: Font = Font::new(13).bold();
const TINY: Font = Font::new(11);

// ---------------------------------------------------------------------------------------------------------------
// 显示文字

fn db10(v: i32) -> String {
    let d = v as f32 / 10.0;
    if d == 0.0 { "0.0 dB".into() } else { format!("{d:+.1} dB") }
}

/// Decay 0..100 映射到 RT60 秒数（0.1 s..70 s，对数）。
fn decay_seconds(v: i32) -> f64 {
    let p = v as f64 / 100.0;
    0.1f64 * (70.0f64 / 0.1f64).powf(p)
}

fn text(setting: usize, v: i32) -> String {
    match setting {
        DECAY => format!("{:.2} s", decay_seconds(v)),
        SIZE | MOD | HIGH_CUT | LOW_CUT | MIX | ATTACK | EARLY | LATE => format!("{v}%"),
        MOD_RATE => format!("{:.2} Hz", v as f32 / 20.0),
        COLOR => COLOR_NAMES[v.clamp(0, 2) as usize].to_string(),
        PREDELAY => format!("{v} ms"),
        HIGHFREQ | BASSFREQ => format!("{v} Hz"),
        HIGHSHELF | BASSMULT => db10(v),
        MODE => MODE_NAMES[v.clamp(0, 5) as usize].to_string(),
        _ => format!("{v}"),
    }
}

fn parse(setting: usize, s: &str) -> Option<i32> {
    let t = s.trim();
    if setting == COLOR {
        let q = t.to_ascii_lowercase();
        return COLOR_NAMES.iter().position(|n| n.eq_ignore_ascii_case(t) || q.starts_with(&n.to_ascii_lowercase())).map(|i| i as i32);
    }
    if setting == MODE {
        let q = t.to_ascii_lowercase();
        return MODE_NAMES.iter().position(|n| n.eq_ignore_ascii_case(t) || q.starts_with(&n.to_ascii_lowercase())).map(|i| i as i32);
    }
    let low = t.to_ascii_lowercase();
    let (num, unit) = if let Some(n) = low.strip_suffix("hz") {
        (&t[..n.len()], "hz")
    } else if let Some(n) = low.strip_suffix("ms") {
        (&t[..n.len()], "ms")
    } else if let Some(n) = low.strip_suffix("db") {
        (&t[..n.len()], "db")
    } else if let Some(n) = low.strip_suffix('%') {
        (&t[..n.len()], "%")
    } else if let Some(n) = low.strip_suffix('s') {
        (&t[..n.len()], "s")
    } else {
        (t, "")
    };
    let f: f64 = num.trim().parse().ok()?;
    if !f.is_finite() {
        return None;
    }
    let scaled = match setting {
        HIGHSHELF | BASSMULT => f * 10.0,
        MOD_RATE => f * 20.0,
        DECAY if unit == "s" => {
            // RT60 秒数换回 0..100（对数）。
            let p = (f / 0.1f64).ln() / (70.0f64 / 0.1f64).ln();
            (p * 100.0).clamp(0.0, 100.0)
        }
        _ => f,
    };
    let (lo, hi) = SETTINGS.get(setting)?.range;
    Some((scaled.round() as i32).clamp(lo, hi))
}

const PRESETS: &[(&str, &[i32])] = &[
    ("Default", &[55, 50, 30, 50, 55, 30, 1, 15, 30, 8000, 0, 700, 0, 0, 100, 100, 0]),
    ("Big Hall", &[75, 70, 40, 30, 40, 20, 1, 40, 45, 7000, -60, 300, 40, 10, 90, 100, 0]),
    ("80s Plate", &[60, 45, 50, 60, 60, 40, 1, 10, 40, 9000, 0, 500, 20, 0, 80, 100, 1]),
    ("Dark Room", &[45, 35, 25, 45, 25, 60, 0, 5, 35, 4000, -120, 250, 60, 20, 100, 60, 2]),
];

// ---------------------------------------------------------------------------------------------------------------
// 绘制

fn backdrop(c: &mut Canvas, panel: Rect) {
    c.fill_rect_gradient(panel, PANEL_TOP, PANEL_BOTTOM, 0.0);
    // 顶部一条分隔
    c.fill_rect(Rect::new(0.0, 46.0, panel.w, 2.0), HEAD_LINE);
    // 大 DECAY 环的底
    c.fill_circle(DECAY_CX, DECAY_CY, DECAY_R + 14.0, WELL_BG);
    c.stroke_circle(DECAY_CX, DECAY_CY, DECAY_R + 14.0, 2.0, WELL_LINE);
}

fn centered(c: &mut Canvas, f: Font, cx: f32, y: f32, col: Color, s: &str) {
    let w = c.text_width(f, s);
    c.text(f, (cx - w / 2.0).round(), y, col, s);
}

fn paint(c: &mut Canvas, _area: Rect, v: &[i32], _levels: Levels) {
    let get = |k: usize| v.get(k).copied().unwrap_or(0);

    // 字标 + 版本
    c.text(TITLE, 20.0, 12.0, INK, "DS VintageVerb");
    c.text_right(TINY, 820.0, 12.0, DIM, "Version 4.0.0");

    // 大 DECAY 环：RT60 秒数 + 标签
    let secs = decay_seconds(get(DECAY));
    centered(c, Font::new(34).bold(), DECAY_CX, DECAY_CY - 10.0, GOLD, &format!("{secs:.2} s"));
    centered(c, TINY, DECAY_CX, DECAY_CY + 26.0, DIM, "RT60 · seconds");
    centered(c, TINY, DECAY_CX, DECAY_CY + 44.0, DIM, "DECAY");

    // 右侧 5 列分组标题
    for &(cx, name) in COL_HEADINGS.iter() {
        centered(c, GROUP, cx, 92.0, INK, name);
    }

    // 底部三根下拉条（MODE / COLOR / PRESETS）
    let bar = |c: &mut Canvas, y: f32, label: &str, value: &str| {
        c.text(TINY, 20.0, y, DIM, label);
        c.fill_rrect(Rect::new(140.0, y - 12.0, 120.0, 22.0), 4.0, WELL_BG);
        c.stroke_rrect(Rect::new(140.0, y - 12.0, 120.0, 22.0), 4.0, 1.5, WELL_LINE);
        c.text(TINY, 150.0, y - 6.0, INK, value);
    };
    bar(c, BAR_Y[0], "MODE", MODE_NAMES[get(MODE).clamp(0, 5) as usize]);
    bar(c, BAR_Y[1], "COLOR", COLOR_NAMES[get(COLOR).clamp(0, 2) as usize]);
    bar(c, BAR_Y[2], "PRESETS", "Default");

    // 底部描述行
    c.text(TINY, 20.0, 470.0, DIM, "VintageVerb 4.0.0 · 17 parameters");
}

// ---------------------------------------------------------------------------------------------------------------
// 声音

struct VerbSound {
    dsp: dsp::VintageVerb,
    v: [i32; 17],
}

impl Sound for VerbSound {
    fn set(&mut self, v: &[i32]) {
        for (i, slot) in self.v.iter_mut().enumerate() {
            if let Some(x) = v.get(i) {
                *slot = *x;
            }
        }
    }
    fn set_sample_rate(&mut self, rate: u32) {
        self.dsp.set_sample_rate(rate as f64);
    }
    fn reset(&mut self) {
        self.dsp.reset();
    }
    fn process(&mut self, left: &mut [f32], right: &mut [f32]) {
        let v = self.v;
        let f = |i: usize| v.get(i).copied().unwrap_or(0) as f32;
        self.dsp.process(
            left, right,
            f(DECAY), f(SIZE), f(MOD), f(MOD_RATE), f(HIGH_CUT), f(LOW_CUT), f(COLOR),
            f(PREDELAY), f(MIX), f(HIGHFREQ), f(HIGHSHELF), f(BASSFREQ), f(BASSMULT),
            f(ATTACK), f(EARLY), f(LATE), f(MODE),
        );
    }
}

fn sound(rate: u32, v: &[i32]) -> Box<dyn Sound> {
    let mut s = VerbSound { dsp: dsp::VintageVerb::new(rate as f64), v: [0; 17] };
    s.v = std::array::from_fn(|i| SETTINGS[i].start);
    s.set(v);
    Box::new(s)
}

pub const SPEC: &Spec = &Spec {
    name: "DS VintageVerb",
    word: "VINTAGEVERB",
    about: "DS Studio's vintage plate reverb",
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

pub struct DsVintageVerbKind;

impl Kind for DsVintageVerbKind {
    const SPEC: &'static Spec = SPEC;
    const CLAP_ID: &'static str = "org.openstudio.ds-vintage-verb";
    const CLAP_DESCRIPTION: &'static str = "DS Studio's vintage plate reverb";
    const CLAP_FEATURES: &'static [ClapFeature] = &[
        ClapFeature::AudioEffect,
        ClapFeature::Reverb,
    ];
    const VST3_CLASS_ID: [u8; 16] = *b"DSStudioVintVerb";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] = &[Vst3SubCategory::Fx, Vst3SubCategory::Reverb];
}

pub type DsVintageVerb = SmallFx<DsVintageVerbKind>;

#[cfg(not(feature = "linked"))]
nih_export_clap!(DsVintageVerb);
#[cfg(not(feature = "linked"))]
nih_export_vst3!(DsVintageVerb);
os_plugkit::linked_clap_entry!(DsVintageVerb);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_setting_has_one_control_and_stays_inside() {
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
    fn the_first_nine_ids_keep_the_old_order() {
        let old = ["decay", "size", "mod", "mod_rate", "high_cut", "low_cut", "color", "predelay", "mix"];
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
        assert_eq!(text(COLOR, 0), "1970s");
        assert_eq!(text(MODE, 0), "Concert Hall");
        assert_eq!(parse(MODE, "Room"), Some(2));
        assert_eq!(parse(HIGHSHELF, "-6.0 dB"), Some(-60));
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
