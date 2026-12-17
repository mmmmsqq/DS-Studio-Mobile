//! DS Width：用 `ds-kit` 重写的立体声宽度器。
//!
//! 两个参数没变：Width（0..200%，100% = 原样）与 Mix（0..100%）；DSP 还是
//! `ds-dsp::Width`，不碰 `crates/ds-dsp`。
//!
//! 外观照 EPSM 参考截图 `DS MISC/…Choongtai Breadth`（同族的宽度 / 立体声工具，页面里也是一张
//! 深蓝黑的「声场井」加一排旋钮）：深蓝面板、石板灰井、冰蓝色（icy）强调色，标题是截图里那种淡黄色。
//! 井里保留原来的中侧图——一个声场圆、一条中置竖线、两条随 Width 伸缩的侧向箭头——再补上截图里的
//! 网格、中心十字、菱形边界和 L / R 标注；下面左右两个旋钮 WIDTH / MIX。

use ds_kit::{Card, Control, Kind, Levels, Mark, Setting, SmallFx, Sound, Spec};
use nih_plug::prelude::*;
use os_ui::{Canvas, Color, Font, Rect};

const WIDTH: usize = 0;
const MIX: usize = 1;

const SETTINGS: [Setting; 2] = [
    Setting { id: "width", name: "Width", range: (0, 200), start: 100, magnet: Some(100) },
    Setting { id: "mix", name: "Mix", range: (0, 100), start: 100, magnet: None },
];

/// 面板 420×256。
const SIZE: (u32, u32) = (420, 256);

/// 顶部一条窄卡片放预设按钮（和 ds-comp / ds-gate 一样），旋钮区不套卡片，好让深蓝面板整片露出来。
const CARDS: [Card; 1] = [Card { x0: 8.0, x1: 412.0, y0: 34.0, y1: 62.0, heading: "" }];

/// 声场井：宽 392、高 92。
const WELL: Rect = Rect::new(14.0, 68.0, 392.0, 88.0);

/// 左右两个旋钮，中间留空给井（井在旋钮上方，整幅宽度）。
const CONTROLS: [Control; 2] = [
    Control::Knob { id: "width", cx: 110.0, cy: 194.0, r: 24.0, caption: "", bipolar: false },
    Control::Knob { id: "mix", cx: 310.0, cy: 194.0, r: 24.0, caption: "", bipolar: false },
];

/// 旋钮名字（caption 留空，好让框架把实时数值画在旋钮下面）。
const LABELS: [(f32, f32, &'static str); 2] = [(110.0, 156.0, "WIDTH"), (310.0, 156.0, "MIX")];

/// 四个工厂预设：名字 + 两个整数，顺序同 [`SETTINGS`]。
const PRESETS: &[(&str, &[i32])] = &[
    ("Mono", &[0, 100]),
    ("Normal", &[100, 100]),
    ("Wide", &[140, 100]),
    ("Extra", &[180, 100]),
];

// ---------------------------------------------------------------------------------------------------------------
// 配色（照 Choongtai Breadth 截图：深蓝黑面板 + 石板灰井 + 冰蓝强调色 + 淡黄标题）

const PANEL_TOP: Color = Color::rgb(0x1F2731);
const PANEL_BOTTOM: Color = Color::rgb(0x171D24);
const HEADER: Color = Color::rgb(0x242D37);
const WELL_FILL: Color = Color::rgb(0x10161D);
const WELL_LINE: Color = Color::rgb(0x2E3A46);
const GRID: Color = Color::rgb(0x22303C);
const GRID_MID: Color = Color::rgb(0x35434F);
const ACCENT: Color = Color::rgb(0xA8D8EE);
const ACCENT_DIM: Color = Color::rgb(0x6F97A9);
const CURVE: Color = Color::rgb(0xC3E6F5);
const TITLE_INK: Color = Color::rgb(0xEFE6A8);
const INK: Color = Color::rgb(0xD8E2EA);
const DIM: Color = Color::rgb(0x8C98A4);
const FAINT: Color = Color::rgb(0x66727D);

const TITLE: Font = Font::condensed(18, 0).bold();
const SUBTITLE: Font = Font::new(8).bold();
const SMALL: Font = Font::new(9).bold();
const TINY: Font = Font::new(8);

/// 中侧图的中心与声场圆的最大半径（Width = 200% 时到边）。
const MID: (f32, f32) = (210.0, 112.0);
const FIELD_R: f32 = 32.0;

pub const SPEC: &Spec = &Spec {
    name: "DS Width",
    word: "WIDTH",
    about: "DS Studio's stereo width",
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

/// 深蓝面板：顶部略亮的竖向渐变，加一条略亮的标题带和淡冰蓝分隔线。
fn backdrop(c: &mut Canvas, panel: Rect) {
    c.fill_rect_gradient(panel, PANEL_TOP, PANEL_BOTTOM, 0.0);
    c.fill_rect(Rect::new(0.0, 0.0, panel.w, 34.0), HEADER);
    c.fill_rect(Rect::new(0.0, 34.0, panel.w, 1.0), ACCENT.with_alpha(60));
}

fn text(_setting: usize, v: i32) -> String {
    format!("{v}%")
}

fn parse(setting: usize, s: &str) -> Option<i32> {
    let t = s.trim().trim_end_matches('%');
    let f: f32 = t.parse().ok()?;
    let (lo, hi) = SETTINGS[setting].range;
    Some((f.round() as i32).clamp(lo, hi))
}

struct WidthSound {
    dsp: ds_dsp::Width,
    v: [i32; 2],
}

impl Sound for WidthSound {
    fn set(&mut self, v: &[i32]) {
        for (i, slot) in self.v.iter_mut().enumerate() {
            if let Some(x) = v.get(i) {
                *slot = *x;
            }
        }
    }

    fn set_sample_rate(&mut self, _rate: u32) {}

    fn reset(&mut self) {}

    fn process(&mut self, left: &mut [f32], right: &mut [f32]) {
        let v = self.v;
        self.dsp.process(left, right, v[WIDTH] as f64 / 100.0, v[MIX] as f64 / 100.0);
    }
}

fn sound(rate: u32, v: &[i32]) -> Box<dyn Sound> {
    let mut s = WidthSound { dsp: ds_dsp::Width, v: [0; 2] };
    s.set_sample_rate(rate);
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

/// 井的底：圆角深色底 + 1 px 边框 + 四等分的网格和中心十字。
fn well_frame(c: &mut Canvas, well: Rect) {
    c.fill_rrect(well, 6.0, WELL_FILL);
    c.stroke_rrect(well.inset(0.5), 6.0, 1.0, WELL_LINE);
    for q in 1..4 {
        let x = (well.x + well.w * q as f32 / 4.0).round();
        c.fill_rect(Rect::new(x, well.y + 5.0, 1.0, well.h - 10.0), GRID);
    }
    let y = well.cy().round();
    c.fill_rect(Rect::new(well.x + 5.0, y, well.w - 10.0, 1.0), GRID_MID);
}

/// `Spec::paint`：标题、声场井（网格 + 菱形边界 + 声场圆 + 中侧箭头 + L / R 标注）、底部一行图例。
fn paint(c: &mut Canvas, _area: Rect, v: &[i32], _levels: Levels) {
    // 标题：淡黄，和截图里的「Breadth」一样。
    c.text(TITLE, 14.0, 2.0, TITLE_INK, "STEREO WIDTH");
    c.text(SUBTITLE, 14.0, 21.0, FAINT, "MID / SIDE FIELD · 0-200 %");

    well_frame(c, WELL);

    let width = v.get(WIDTH).copied().unwrap_or(100).clamp(0, 200);
    let (cx, cy) = MID;
    let t = width as f32 / 200.0;
    let radius = FIELD_R * (0.35 + 0.65 * t);

    // 声场菱形（截图里的斜方块）：把左右和上下的边界连起来。
    let d = FIELD_R + 6.0;
    c.polyline(&[(cx, cy - d), (cx + d, cy), (cx, cy + d), (cx - d, cy), (cx, cy - d)], 1.0, ACCENT.with_alpha(90));

    // 中侧图：声场圆、中心十字、中置竖线。
    c.stroke_circle(cx, cy, radius, 1.5, ACCENT.with_alpha(190));
    c.stroke_circle(cx, cy, radius * 0.42, 1.0, GRID_MID);
    c.line(cx - FIELD_R - 6.0, cy, cx + FIELD_R + 6.0, cy, 1.0, GRID_MID);
    c.line(cx, cy - FIELD_R - 6.0, cx, cy + FIELD_R + 6.0, 1.0, GRID_MID.with_alpha(160));
    c.line(cx, cy - 9.0, cx, cy + 9.0, 2.0, ACCENT);

    // Side：两条水平箭头，长度跟着 Width（0% 只剩一点，200% 顶到圆边）。
    let len = 6.0 + 26.0 * t;
    arrow(c, cx, cy - 13.0, cx - len, cy - 13.0, CURVE);
    arrow(c, cx, cy + 13.0, cx + len, cy + 13.0, CURVE);

    // 标注：中间 M，井的左右上角 L / R，下面一行 SIDE。
    let lh = c.line_height(TINY);
    c.text_center(TINY, Rect::new(cx - 8.0, cy - 5.0, 16.0, 10.0), INK, "M");
    c.text(TINY, WELL.x + 8.0, WELL.y + 6.0, INK, "L");
    c.text_right(TINY, WELL.right() - 8.0, WELL.y + 6.0, INK, "R");
    c.text(TINY, WELL.x + 8.0, WELL.bottom() - lh - 5.0, ACCENT_DIM, "SIDE");

    // 底部图例：单声道 → 正常 → 超宽。
    let note = format!("MONO   ·   WIDTH {width}%   ·   WIDE");
    let w = c.text_width(SMALL, &note);
    c.text(SMALL, ((420.0 - w) / 2.0).round(), 242.0, DIM, &note);
}

pub struct DsWidthKind;

impl Kind for DsWidthKind {
    const SPEC: &'static Spec = SPEC;
    const CLAP_ID: &'static str = "org.openstudio.ds-width";
    const CLAP_DESCRIPTION: &'static str = "DS Studio's stereo width";
    const CLAP_FEATURES: &'static [ClapFeature] = &[ClapFeature::AudioEffect, ClapFeature::Stereo];
    const VST3_CLASS_ID: [u8; 16] = *b"DSStudioWidth000";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] = &[Vst3SubCategory::Fx, Vst3SubCategory::Stereo];
}

pub type DsWidth = SmallFx<DsWidthKind>;

#[cfg(not(feature = "linked"))]
nih_export_clap!(DsWidth);
#[cfg(not(feature = "linked"))]
nih_export_vst3!(DsWidth);
// 编进宿主里时用它（`linked`），和别的 ds 插件一样。
os_plugkit::linked_clap_entry!(DsWidth);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_control_per_setting_and_the_diagram_fits_between_them() {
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
        // 井在旋钮上方，声场图整个落在井里。
        assert!(WELL.bottom() < 194.0 - 24.0 - 3.0, "井不该压到旋钮的命中区");
        assert!(MID.1 - FIELD_R - 12.0 >= WELL.y, "声场图的上沿出了井");
        assert!(MID.1 + FIELD_R + 12.0 <= WELL.bottom(), "声场图的下沿出了井");
        assert_eq!(WELL.x, 14.0);
        assert_eq!(WELL.right(), 406.0);
    }

    #[test]
    fn values_round_trip() {
        assert_eq!(text(WIDTH, 100), "100%");
        assert_eq!(parse(WIDTH, "150%"), Some(150));
        assert_eq!(parse(WIDTH, "999"), Some(200));
        assert_eq!(parse(MIX, "0"), Some(0));
    }
}
