//! DS Mini Breadth：DS Studio Mobile 的中/侧立体声宽度处理器，移植自 Gridline 0.7.9
//! mini pack 的 Breadth（`gl.minibreadth`）。
//!
//! 参数范围和默认值照抄 C++ `mini_info.cpp` 的 `using namespace breadth`：
//! Width 0..2（0..200%）、Mid 0..1（0..100%）、Pan -1..1、Mono Below 0..400 Hz，
//! 默认 100 / 100 / 0 / 0。DSP 逐行移植在 [`dsp`]，不依赖 `ds-dsp`。
//!
//! 外观并进 Mini 一族的深蓝灰面板：标题带、中间的 M/S 声场井（声场圆 + 两侧宽度箭头 +
//! 低切标记），底下一排四个旋钮 WIDTH / MID / PAN / MONO BELOW。

pub mod dsp;

use ds_kit::{Card, Control, Kind, Levels, Mark, Setting, SmallFx, Sound, Spec};
use nih_plug::prelude::*;
use os_ui::{Canvas, Color, Font, Rect};

/// Width：侧信号倍数，存 0..200（即 0..2.0）。
const WIDTH: usize = 0;
/// Mid：中信号倍数，存 0..100（即 0..1.0）。
const MID: usize = 1;
/// Pan：-1..1 的平衡，存 -100..100。
const PAN: usize = 2;
/// Mono Below：侧信号低切频率（Hz）；0..19 就是不切。
const MONO: usize = 3;

/// 四个设置，顺序就是 C++ `breadth` 的参数顺序（Width、Mid、Pan、MonoBelow）。
const SETTINGS: [Setting; 4] = [
    Setting { id: "width", name: "Width", range: (0, 200), start: 100, magnet: Some(100) },
    Setting { id: "mid", name: "Mid", range: (0, 100), start: 100, magnet: Some(100) },
    Setting { id: "pan", name: "Pan", range: (-100, 100), start: 0, magnet: Some(0) },
    Setting { id: "mono", name: "Mono Below", range: (0, 400), start: 0, magnet: Some(0) },
];

/// 面板 420×256。
const SIZE: (u32, u32) = (420, 256);

/// 顶部一条窄卡片：预设按钮。
const CARDS: [Card; 1] = [Card { x0: 8.0, x1: 412.0, y0: 34.0, y1: 62.0, heading: "" }];

/// M/S 声场井：宽 392、高 92。
const WELL: Rect = Rect::new(14.0, 68.0, 392.0, 92.0);

/// 四个旋钮排成一行。
const CONTROLS: [Control; 4] = [
    Control::Knob { id: "width", cx: 70.0, cy: 198.0, r: 24.0, caption: "", bipolar: false },
    Control::Knob { id: "mid", cx: 165.0, cy: 198.0, r: 24.0, caption: "", bipolar: false },
    Control::Knob { id: "pan", cx: 260.0, cy: 198.0, r: 24.0, caption: "", bipolar: true },
    Control::Knob { id: "mono", cx: 355.0, cy: 198.0, r: 24.0, caption: "", bipolar: false },
];

/// 旋钮名字（caption 留空，让框架画实时数值）。
const LABELS: [(f32, f32, &'static str); 4] = [
    (70.0, 160.0, "WIDTH"),
    (165.0, 160.0, "MID"),
    (260.0, 160.0, "PAN"),
    (355.0, 160.0, "MONO BELOW"),
];

/// 四个工厂预设：名字 + 四个整数，顺序同 [`SETTINGS`]。
const PRESETS: &[(&str, &[i32])] = &[
    ("Normal", &[100, 100, 0, 0]),
    ("Mono", &[0, 100, 0, 0]),
    ("Wide", &[160, 100, 0, 0]),
    ("Tight", &[140, 90, 0, 120]),
];

// ---------------------------------------------------------------------------------------------------------------
// 配色（Mini 一族：深蓝灰面板 + 柠檬绿强调色）

const PANEL_TOP: Color = Color::rgb(0x1C232B);
const PANEL_BOTTOM: Color = Color::rgb(0x12171D);
const HEADER: Color = Color::rgb(0x222A33);
const HEAD_LINE: Color = Color::rgb(0x2E3842);
const WELL_FILL: Color = Color::rgb(0x0D1216);
const WELL_LINE: Color = Color::rgb(0x2A333D);
const GRID: Color = Color::rgb(0x1E262E);
const GRID_MID: Color = Color::rgb(0x33404B);
const ACCENT: Color = Color::rgb(0xA6D94A);
const ACCENT_DIM: Color = Color::rgb(0x6E9130);
const CURVE: Color = Color::rgb(0xCBE88E);
const INK: Color = Color::rgb(0xD5DEE4);
const FAINT: Color = Color::rgb(0x7C8A95);

const TITLE: Font = Font::condensed(18, 0).bold();
const SUB: Font = Font::new(8).bold();
const TINY: Font = Font::new(8);

/// 声场图中心与最大半径。
const MID_POINT: (f32, f32) = (210.0, 114.0);
const FIELD_R: f32 = 30.0;

pub const SPEC: &Spec = &Spec {
    name: "DS Breadth",
    word: "BREADTH",
    about: "DS Studio's mid/side width",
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
    mark: Mark { x: 412.0, y: 14.0, anchor: 1.0, stacked: false },
    hint: None,
    labels: &LABELS,
    text,
    parse,
    sound,
    paint: Some(paint),
    backdrop: Some(backdrop),
    accent: Some(ACCENT),
    brand: false,
    presets: PRESETS,
    rings: false,
};

/// 深蓝灰面板：竖向渐变 + 标题带 + 柠檬绿分隔线。
fn backdrop(c: &mut Canvas, panel: Rect) {
    c.fill_rect_gradient(panel, PANEL_TOP, PANEL_BOTTOM, 0.0);
    c.fill_rect(Rect::new(0.0, 0.0, panel.w, 34.0), HEADER);
    c.fill_rect(Rect::new(0.0, 34.0, panel.w, 1.0), HEAD_LINE);
    c.fill_rrect(Rect::new(12.0, 9.0, 3.0, 12.0), 1.5, ACCENT);
}

/// 井的底：圆角深色底 + 边 + 四等分网格与中置横线。
fn well(c: &mut Canvas, r: Rect) {
    c.fill_rrect(r, 6.0, WELL_FILL);
    c.stroke_rrect(r.inset(0.5), 6.0, 1.0, WELL_LINE);
    for q in 1..4 {
        let x = (r.x + r.w * q as f32 / 4.0).round();
        c.fill_rect(Rect::new(x, r.y + 6.0, 1.0, r.h - 12.0), GRID);
    }
    let y = r.cy().round();
    c.fill_rect(Rect::new(r.x + 6.0, y, r.w - 12.0, 1.0), GRID_MID);
}

/// 存进去的整数和给人看的文字：Width / Mid 是 %，Pan 是 `Centred` / `50.0% left`，
/// Mono Below 是 Hz（0 显示 Off）。
fn text(setting: usize, v: i32) -> String {
    match setting {
        WIDTH | MID => format!("{v}%"),
        PAN => {
            if v == 0 {
                "Centred".to_owned()
            } else {
                format!(
                    "{:.1}% {}",
                    f64::from(v.unsigned_abs()),
                    if v < 0 { "left" } else { "right" }
                )
            }
        }
        MONO => {
            if v <= 0 {
                "Off".to_owned()
            } else {
                format!("{v}Hz")
            }
        }
        _ => format!("{v}"),
    }
}

/// 去掉尾巴上的单位字母（dB、Hz）和百分号，剩下的当数字。
fn strip_unit(s: &str) -> &str {
    s.trim_end_matches(|c: char| c.is_ascii_alphabetic() || c == '%').trim()
}

/// `text` 的逆：认 `C` / `centre`、`50% left` / `50 right`、Gridline 的 `L40` / `R40`、
/// `150Hz` / `Off` 和纯数字，最后夹回范围。
fn parse(setting: usize, s: &str) -> Option<i32> {
    let t = s.trim();
    let (lo, hi) = SETTINGS[setting].range;

    if setting == PAN {
        let t = t.to_ascii_lowercase();
        if t.starts_with('c') || t == "mid" {
            return Some(0);
        }
        let left = t.contains("left") || t.starts_with('l');
        let right = t.contains("right") || t.starts_with('r');
        let mut body = t.as_str();
        for word in ["left", "right"] {
            if let Some(rest) = body.trim_end().strip_suffix(word) {
                body = rest;
            }
        }
        let body = body.trim().trim_end_matches('%').trim();
        let body = body.strip_prefix('l').or_else(|| body.strip_prefix('r')).unwrap_or(body);
        let f: f32 = strip_unit(body).parse().ok()?;
        let v = if left { -f.abs() } else if right { f.abs() } else { f };
        return Some((v.round() as i32).clamp(lo, hi));
    }

    if setting == MONO && t.eq_ignore_ascii_case("off") {
        return Some(0);
    }

    let f: f32 = strip_unit(t).parse().ok()?;
    Some((f.round() as i32).clamp(lo, hi))
}

struct BreadthSound {
    dsp: dsp::Breadth,
    v: [i32; 4],
}

impl Sound for BreadthSound {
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
        self.dsp.process(
            left,
            right,
            v[WIDTH] as f64 / 100.0,
            v[MID] as f64 / 100.0,
            v[PAN] as f64 / 100.0,
            v[MONO] as f64,
        );
    }
}

fn sound(rate: u32, v: &[i32]) -> Box<dyn Sound> {
    let mut s = BreadthSound { dsp: dsp::Breadth::new(rate as f64), v: [0; 4] };
    s.v = std::array::from_fn(|i| SETTINGS[i].start);
    s.set(v);
    Box::new(s)
}

/// 从 (x0, y0) 到 (x1, y1) 的箭头：一条线加一个实心三角头。
fn arrow(c: &mut Canvas, x0: f32, y0: f32, x1: f32, y1: f32, col: Color) {
    c.line(x0, y0, x1, y1, 2.0, col);
    let (dx, dy) = (x1 - x0, y1 - y0);
    let len = (dx * dx + dy * dy).sqrt().max(1.0);
    let (ux, uy) = (dx / len, dy / len);
    let (px, py) = (-uy, ux);
    let (bx, by) = (x1 - ux * 7.0, y1 - uy * 7.0);
    c.fill_polygon(&[(x1, y1), (bx + px * 4.0, by + py * 4.0), (bx - px * 4.0, by - py * 4.0)], col);
}

/// `Spec::paint`：标题、M/S 声场图、阅读行。
fn paint(c: &mut Canvas, _area: Rect, v: &[i32], _levels: Levels) {
    c.text(TITLE, 22.0, 2.0, INK, "DS MINI BREADTH");
    c.text(SUB, 22.0, 22.0, FAINT, "MINI SUITE · MID / SIDE FIELD");

    well(c, WELL);

    let width = v[WIDTH].clamp(0, 200) as f32 / 200.0;
    let mid = v[MID].clamp(0, 100) as f32 / 100.0;
    let pan = v[PAN].clamp(-100, 100) as f32 / 100.0;
    let (cx, cy) = MID_POINT;
    let radius = FIELD_R * (0.4 + 0.6 * width);

    // 声场圆 + 中置竖线 + 中心十字。
    c.stroke_circle(cx, cy, radius, 1.5, ACCENT.with_alpha(190));
    c.stroke_circle(cx, cy, radius * 0.45, 1.0, GRID_MID);
    c.line(cx - FIELD_R - 8.0, cy, cx + FIELD_R + 8.0, cy, 1.0, GRID_MID);
    c.line(cx, cy - FIELD_R - 8.0, cx, cy + FIELD_R + 8.0, 1.0, GRID_MID);

    // Side：两条水平箭头，长度跟 Width。
    let len = 6.0 + 26.0 * width;
    arrow(c, cx, cy - 12.0, cx - len, cy - 12.0, CURVE);
    arrow(c, cx, cy + 12.0, cx + len, cy + 12.0, CURVE);

    // Mid：中心点的向上箭头，长度跟 Mid。
    let mlen = 4.0 + 16.0 * mid;
    arrow(c, cx, cy, cx, cy - mlen, ACCENT);

    // Pan：中心点横向偏移。
    let px = cx + pan * (FIELD_R + 10.0);
    c.fill_rrect(Rect::new(px.round() - 2.0, cy.round() - 2.0, 5.0, 5.0), 2.0, INK);

    // Mono Below：井右侧的截止频率标记。
    if v[MONO] > 0 {
        let x = (WELL.right() - 12.0).round();
        c.fill_rect(Rect::new(x, WELL.y + 6.0, 2.0, WELL.h - 12.0), ACCENT_DIM);
        let note = format!("{} Hz", v[MONO]);
        let tw = c.text_width(TINY, &note);
        c.text(TINY, (x - tw - 4.0).round(), WELL.y + 5.0, ACCENT_DIM, &note);
    }

    c.text(TINY, WELL.x + 8.0, WELL.y + 6.0, INK, "L");
    c.text_right(TINY, WELL.right() - 8.0, WELL.y + 6.0, INK, "R");
    c.text_center(TINY, Rect::new(cx - 10.0, WELL.bottom() - 15.0, 20.0, 10.0), INK, "M");

    let read = format!("W {:.0}% · M {:.0}% · PAN {:.0}%", v[WIDTH] as f32, v[MID] as f32, v[PAN] as f32);
    let tw = c.text_width(TINY, &read);
    c.text(TINY, (WELL.right() - tw - 10.0).round(), WELL.bottom() - 14.0, FAINT, &read);
}

pub struct DsMiniBreadthKind;

impl Kind for DsMiniBreadthKind {
    const SPEC: &'static Spec = SPEC;
    const CLAP_ID: &'static str = "org.openstudio.ds-minibreadth";
    const CLAP_DESCRIPTION: &'static str = "DS Studio's mid/side width";
    const CLAP_FEATURES: &'static [ClapFeature] = &[ClapFeature::AudioEffect, ClapFeature::Stereo];
    const VST3_CLASS_ID: [u8; 16] = *b"DSMiniBreadth000";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] =
        &[Vst3SubCategory::Fx, Vst3SubCategory::Stereo];
}

pub type DsMiniBreadth = SmallFx<DsMiniBreadthKind>;

#[cfg(not(feature = "linked"))]
nih_export_clap!(DsMiniBreadth);
#[cfg(not(feature = "linked"))]
nih_export_vst3!(DsMiniBreadth);
os_plugkit::linked_clap_entry!(DsMiniBreadth);

#[cfg(test)]
mod tests {
    use super::*;

    /// 四个参数、四个旋钮，旋钮都在面板内。
    #[test]
    fn one_control_per_setting_and_the_knobs_have_room() {
        assert_eq!(SPEC.size, (420, 256));
        assert_eq!(SPEC.controls.len(), SETTINGS.len());
        for c in SPEC.controls {
            if let Control::Knob { id, cx, cy, r, .. } = c {
                assert!(cx - r - 3.0 >= 8.0 && cx + r + 3.0 <= 412.0, "{id}");
                assert!(cy - r - 3.0 >= 28.0 && cy + r + 3.0 <= 244.0, "{id}");
            }
        }
        for setting in SPEC.settings {
            assert!(SPEC.controls.iter().any(|c| c.id() == setting.id), "{} 没有对应控件", setting.id);
        }
        assert!(WELL.bottom() < 198.0 - 24.0 - 3.0, "井压到旋钮了");
    }

    #[test]
    fn value_texts_and_typed_values() {
        assert_eq!(text(WIDTH, 100), "100%");
        assert_eq!(text(PAN, 0), "Centred");
        assert_eq!(text(PAN, -50), "50.0% left");
        assert_eq!(text(MONO, 0), "Off");
        assert_eq!(text(MONO, 120), "120Hz");
        assert_eq!(parse(WIDTH, "150%"), Some(150));
        assert_eq!(parse(PAN, "C"), Some(0));
        assert_eq!(parse(PAN, "40 left"), Some(-40));
        assert_eq!(parse(MONO, "off"), Some(0));
    }
}
