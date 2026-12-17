//! DS Transient：用 `ds-kit` 重写的 SPL Transient Designer 式瞬态塑形插件。
//!
//! 四个参数没变：Attack（-100..100%，负=压制瞬态、正=增强）、Sustain（-100..100%，塑形“身体”）、
//! Output（-240..120，即 -24.0..12.0 dB，按 0.1 dB 存）、Mix（0..100%）。
//! DSP 内联在本 crate 的 [`dsp`] 里（双包络差分），不碰共享的 `ds-dsp`。
//!
//! 外观照 EPSM「DS LEVEL」分类里的 *Choongtai Transient Shaper*（截图 `电平/Screenshot_…12-32-08-806`）：
//! 近黑炭灰面板，强调色换成那一族里的黄绿（截图里旋钮弧线和发光点都是绿的）；顶上一条标题带，
//! 下面一整块近黑的井画包络——淡灰的原始包络 + 绿线塑形后的包络，井里标出起音位置；最底下一块
//! 「TRANSIENT DESIGNER」组板放四个旋钮。参数 id / 范围 / 默认值都没动。

mod dsp;

use std::sync::Arc;

use ds_kit::{Card, Control, Kind, Levels, Mark, Meters, Setting, SmallFx, Sound, Spec, SILENT};
use nih_plug::prelude::*;
use os_ui::{Canvas, Color, Font, Rect};

const ATTACK: usize = 0;
const SUSTAIN: usize = 1;
const OUTPUT: usize = 2;
const MIX: usize = 3;

/// 四个设置：瞬态增强/压制、延音增强/压制、输出（存 0.1 dB）、干湿比（%）。
const SETTINGS: [Setting; 4] = [
    Setting { id: "attack", name: "Attack", range: (-100, 100), start: 0, magnet: Some(0) },
    Setting { id: "sustain", name: "Sustain", range: (-100, 100), start: 0, magnet: Some(0) },
    Setting { id: "output", name: "Output", range: (-240, 120), start: 0, magnet: Some(0) },
    Setting { id: "mix", name: "Mix", range: (0, 100), start: 100, magnet: Some(100) },
];

/// 面板 480×300：标题带 0..24、预设条 28..54、包络井 58..170、组板 184..292。
const SIZE: (u32, u32) = (480, 300);

/// 两张卡：顶部预设条与底下的「TRANSIENT DESIGNER」旋钮组板。
const CARDS: [Card; 2] = [
    Card { x0: 8.0, x1: 472.0, y0: 28.0, y1: 54.0, heading: "" },
    Card { x0: 8.0, x1: 472.0, y0: 184.0, y1: 292.0, heading: "TRANSIENT DESIGNER" },
];

/// 四个旋钮排成一行：Attack / Sustain / Output / Mix。
///
/// Attack 与 Sustain 是双极的（0 在正中间），弧线从中线往两边长。
const CONTROLS: [Control; 4] = [
    Control::Knob { id: "attack", cx: 72.0, cy: 236.0, r: 23.0, caption: "", bipolar: true },
    Control::Knob { id: "sustain", cx: 184.0, cy: 236.0, r: 23.0, caption: "", bipolar: true },
    Control::Knob { id: "output", cx: 296.0, cy: 236.0, r: 23.0, caption: "", bipolar: false },
    Control::Knob { id: "mix", cx: 408.0, cy: 236.0, r: 23.0, caption: "", bipolar: false },
];

/// 旋钮名字（旋钮的 caption 留空，好让框架把数值画在旋钮下面）。
const LABELS: [(f32, f32, &'static str); 4] = [
    (72.0, 204.0, "ATTACK"),
    (184.0, 204.0, "SUSTAIN"),
    (296.0, 204.0, "OUTPUT"),
    (408.0, 204.0, "MIX"),
];

/// 包络井：整块面板宽的近黑井，画原始包络与塑形后的包络。
const WELL: Rect = Rect::new(8.0, 58.0, 464.0, 112.0);

/// 起音段在井里占的宽度比例（后面是指数衰减）。
const RISE: f32 = 0.16;

/// 标题带的高度。
const HEAD_H: f32 = 24.0;

// ---------------------------------------------------------------------------------------------------------------
// 配色（照截图：近黑炭灰底 + 黄绿强调）

/// 面板底色：近黑暖炭灰的竖向渐变。
const PANEL_TOP: Color = Color::rgb(0x262626);
const PANEL_BOTTOM: Color = Color::rgb(0x161616);
/// 标题带：比面板亮一档，下缘一条更亮的细线。
const HEAD: Color = Color::rgb(0x2D2D2D);
const HEAD_LINE: Color = Color::rgb(0x3A3A3A);
/// 包络井的底、边框与网格。
const WELL_BG: Color = Color::rgb(0x101010);
const WELL_LINE: Color = Color::rgb(0x2C2C2C);
const GRID: Color = Color::rgb(0x242424);
/// 强调色：黄绿（截图里 Transient Shaper 的旋钮弧线与发光点就是这个色）。
const ACCENT: Color = Color::rgb(0xA9D14E);
/// 井里的原始包络线。
const ORIG: Color = Color::rgb(0x4A4A4A);
/// 标题带小电平的槽。
const TRACK: Color = Color::rgb(0x1C1C1C);
/// 面板上的亮字 / 暗字 / 更暗的小字。
const INK: Color = Color::rgb(0xD9D9D9);
const DIM: Color = Color::rgb(0x8E8E8E);
const FAINT: Color = Color::rgb(0x5C5C5C);

/// 标题、标题带右边的小字、井里的字。
const TITLE: Font = Font::new(11).bold();
const SUB: Font = Font::new(7).bold();
const TINY: Font = Font::new(7);

/// 四个工厂预设：名字 + 四个整数，顺序同 [`SETTINGS`]。
const PRESETS: &[(&str, &[i32])] = &[
    ("Punch", &[60, -20, 0, 100]),
    ("Soften", &[-50, 30, 0, 100]),
    ("Sustain", &[-20, 60, 0, 100]),
    ("Gentle", &[30, 20, -10, 80]),
];

pub const SPEC: &Spec = &Spec {
    name: "DS Transient",
    word: "TRANSIENT",
    about: "DS Studio's transient shaper",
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
    mark: Mark { x: 472.0, y: 294.0, anchor: 1.0, stacked: false },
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

/// `Spec::backdrop`：整块面板的近黑炭灰渐变 + 顶上一条标题带 + 包络井的底与网格。
fn backdrop(c: &mut Canvas, r: Rect) {
    c.fill_rect_gradient(r, PANEL_TOP, PANEL_BOTTOM, 0.0);
    // 标题带：亮一档的横条，下缘一条细线收边。
    c.fill_rect(Rect::new(0.0, 0.0, r.w, HEAD_H), HEAD);
    c.fill_rect(Rect::new(0.0, HEAD_H - 1.0, r.w, 1.0), HEAD_LINE);
    // 插件名前面一道强调色竖条，名字本身也用强调色。
    c.fill_rrect(Rect::new(10.0, 7.0, 3.0, 10.0), 1.5, ACCENT);
    c.text(TITLE, 18.0, 5.0, ACCENT, "TRANSIENT");
    let tw = c.text_width(TITLE, "TRANSIENT");
    c.text(SUB, (18.0 + tw + 8.0).round(), 9.0, FAINT, "DYNAMICS · ATTACK / SUSTAIN");
    // 包络井。
    well(c, WELL);
}

/// 一块近黑的包络井：圆角底、一像素边、八竖四横的网格。
fn well(c: &mut Canvas, r: Rect) {
    c.fill_rrect(r, 6.0, WELL_BG);
    c.stroke_rrect(r.inset(0.5), 6.0, 1.0, WELL_LINE);
    for i in 1..8 {
        let x = (r.x + r.w * i as f32 / 8.0).round();
        c.fill_rect(Rect::new(x, r.y + 2.0, 1.0, r.h - 4.0), GRID);
    }
    for i in 1..4 {
        let y = (r.y + r.h * i as f32 / 4.0).round();
        c.fill_rect(Rect::new(r.x + 2.0, y, r.w - 4.0, 1.0), GRID);
    }
}

/// 存进去的整数和给人看的文字的换算。
fn text(setting: usize, v: i32) -> String {
    match setting {
        // 正数带个 +，一眼看出是在增强还是压制
        ATTACK | SUSTAIN => {
            if v > 0 {
                format!("+{v}%")
            } else {
                format!("{v}%")
            }
        }
        OUTPUT => format!("{:.1}dB", v as f32 / 10.0),
        MIX => format!("{v}%"),
        _ => format!("{v}"),
    }
}

/// `text` 的逆：认 dB / % 后缀，也认不带后缀的纯数字，最后夹回范围。
fn parse(setting: usize, s: &str) -> Option<i32> {
    let t = s.trim();
    let t = t.strip_suffix("dB").or_else(|| t.strip_suffix('%')).unwrap_or(t).trim();
    let f: f32 = t.parse().ok()?;
    // 只有输出是 0.1 dB 一格，其余按原值存
    let scaled = if setting == OUTPUT { f * 10.0 } else { f };
    let (lo, hi) = SETTINGS[setting].range;
    Some((scaled.round() as i32).clamp(lo, hi))
}

/// 左右声道的峰值，换成 dBFS（静音用 [`SILENT`] 兜底）。
fn peak_db(left: &[f32], right: &[f32]) -> f32 {
    let peak = left.iter().chain(right.iter()).fold(0.0f32, |m, &s| m.max(s.abs()));
    if peak > 0.0 { (20.0 * peak.log10()).max(SILENT) } else { SILENT }
}

struct TransientSound {
    dsp: dsp::Transient,
    v: [i32; 4],
    /// 音频线程写电平的通道（`SmallFx::initialize` 交进来），标题带的小表读它。
    meters: Option<Arc<Meters>>,
}

impl Sound for TransientSound {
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

    fn set_meters(&mut self, meters: Arc<Meters>) {
        self.meters = Some(meters);
    }

    fn process(&mut self, left: &mut [f32], right: &mut [f32]) {
        let v = self.v;
        let input = peak_db(left, right);
        self.dsp.process(
            left,
            right,
            v[ATTACK] as f64 / 100.0,  // % 换成 -1..1
            v[SUSTAIN] as f64 / 100.0, // % 换成 -1..1
            v[OUTPUT] as f64 / 10.0,   // 存 0.1 dB，换成 dB
            v[MIX] as f64 / 100.0,     // % 换成 0..1
        );
        // 瞬态塑形不改平均电平：GR 记 0，输入 / 输出照常写，供标题带的小表用。
        if let Some(meters) = &self.meters {
            meters.set(0.0, input, peak_db(left, right));
        }
    }
}

fn sound(rate: u32, v: &[i32]) -> Box<dyn Sound> {
    let mut s = TransientSound { dsp: dsp::Transient::default(), v: [0; 4], meters: None };
    s.set_sample_rate(rate);
    s.v = std::array::from_fn(|i| SETTINGS[i].start);
    s.set(v);
    Box::new(s)
}

/// 井里留给曲线的那块：左右上各留一点，底下留出读数那一行。
fn plot(w: Rect) -> Rect {
    Rect::new(w.x + 14.0, w.y + 20.0, w.w - 28.0, w.h - 46.0)
}

/// 井里的包络：淡灰是原始包络（先起音、后指数衰减），强调色是按 Attack / Sustain 塑形后的那条。
///
/// 起音段按 Attack 缩放（正数抬、负数压），衰减段按 Sustain 缩放，两头夹在 0..1 里。
fn envelope(c: &mut Canvas, w: Rect, attack: f32, sustain: f32) {
    let a = plot(w);
    if a.w < 4.0 || a.h < 4.0 {
        return;
    }
    let n = a.w.max(2.0) as usize;
    let rise = (a.w * RISE).max(4.0);
    let mut orig = Vec::with_capacity(n + 1);
    let mut shaped = Vec::with_capacity(n + 1);
    for i in 0..=n {
        let x = a.w * i as f32 / n as f32;
        // 原始包络：前 RISE 段线性起音，之后指数衰减。
        let env = (if x < rise { x / rise } else { (-(x - rise) / (a.w * 0.22)).exp() }).clamp(0.0, 1.0);
        // 起音段吃 Attack、尾部吃 Sustain（-100..100 % 换成 -1..1）。
        let head = (x / rise).clamp(0.0, 1.0);
        let gain = 1.0 + attack / 100.0 * 0.85 * head + sustain / 100.0 * 0.7 * (1.0 - head);
        orig.push((a.x + x, a.bottom() - env * a.h));
        shaped.push((a.x + x, a.bottom() - (env * gain).clamp(0.0, 1.0) * a.h));
    }
    c.polyline(&orig, 1.0, ORIG);
    c.polyline(&shaped, 1.8, ACCENT);
    // 起音结束的位置一道竖线。
    let tx = (a.x + rise).round();
    c.fill_rect(Rect::new(tx, a.y, 1.0, a.h), Color::rgb(0x333333));
    c.text(TINY, tx + 3.0, a.y + 2.0, FAINT, "TRANSIENT");
}

/// 标题带右端的 IN / OUT 小电平：-60..0 dBFS 映射成条长。
fn head_meters(c: &mut Canvas, levels: Levels) {
    let (x, w) = (392.0, 68.0);
    for (i, (name, db, col)) in [("IN", levels.input, DIM), ("OUT", levels.output, ACCENT)].into_iter().enumerate() {
        let y = 5.0 + i as f32 * 9.0;
        c.text(TINY, x - 17.0, y - 1.0, FAINT, name);
        c.fill_rrect(Rect::new(x, y, w, 5.0), 2.5, TRACK);
        let n = ((db + 60.0) / 60.0).clamp(0.0, 1.0);
        let bw = (w * n).round();
        if bw > 1.0 {
            c.fill_rrect(Rect::new(x, y, bw, 5.0), 2.5, col);
        }
    }
}

/// `Spec::paint`：包络井里的原始 / 塑形包络、起音标记与读数，标题带右端的小表。
///
/// 旋钮的名字由 [`LABELS`] 画在旋钮上方，数值由框架用强调色画在旋钮下面。
fn paint(c: &mut Canvas, _area: Rect, v: &[i32], levels: Levels) {
    let w = WELL;
    let attack = v[ATTACK] as f32;
    let sustain = v[SUSTAIN] as f32;
    // 井顶一行小字：这一块的塑形量。
    let head = format!("ATTACK {attack:+.0}% · SUSTAIN {sustain:+.0}%");
    c.text(TINY, w.x + 9.0, w.y + 5.0, FAINT, &head);
    envelope(c, w, attack, sustain);
    // 井左下角的读数。
    let read = format!("IN {:.1} dBFS · OUT {:.1} dBFS", levels.input, levels.output);
    c.text(TINY, w.x + 9.0, w.bottom() - 14.0, INK, &read);
    // 标题带右边的小表。
    head_meters(c, levels);
}

pub struct DsTransientKind;

impl Kind for DsTransientKind {
    const SPEC: &'static Spec = SPEC;
    const CLAP_ID: &'static str = "org.openstudio.ds-transient";
    const CLAP_DESCRIPTION: &'static str = "DS Studio's transient shaper";
    const CLAP_FEATURES: &'static [ClapFeature] =
        &[ClapFeature::AudioEffect, ClapFeature::TransientShaper];
    const VST3_CLASS_ID: [u8; 16] = *b"DSTransient00000";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] =
        &[Vst3SubCategory::Fx, Vst3SubCategory::Dynamics];
}

pub type DsTransient = SmallFx<DsTransientKind>;

#[cfg(not(feature = "linked"))]
nih_export_clap!(DsTransient);
#[cfg(not(feature = "linked"))]
nih_export_vst3!(DsTransient);
// 编进宿主里时用它（`linked`），和别的 ds 插件一样。
os_plugkit::linked_clap_entry!(DsTransient);

#[cfg(test)]
mod tests {
    use super::*;

    /// 四个参数、四个旋钮，旋钮都在面板的可用区里。
    #[test]
    fn one_control_per_setting_and_the_knobs_have_room() {
        assert_eq!(SPEC.size, (480, 300));
        assert_eq!(SPEC.controls.len(), SETTINGS.len());
        for c in SPEC.controls {
            if let Control::Knob { id, cx, cy, r, .. } = c {
                assert!(cx - r - 3.0 >= 8.0 && cx + r + 3.0 <= 472.0, "{id}");
                assert!(cy - r - 3.0 >= 28.0 && cy + r + 3.0 <= 292.0, "{id}");
            }
        }
        for setting in SPEC.settings {
            assert!(SPEC.controls.iter().any(|c| c.id() == setting.id), "{} 没有对应控件", setting.id);
        }
    }

    /// 值文字和打字输入能来回对上。
    #[test]
    fn value_texts_and_typed_values() {
        assert_eq!(text(ATTACK, 50), "+50%");
        assert_eq!(text(ATTACK, -50), "-50%");
        assert_eq!(text(SUSTAIN, 0), "0%");
        assert_eq!(text(OUTPUT, -240), "-24.0dB");
        assert_eq!(text(MIX, 100), "100%");
        assert_eq!(parse(ATTACK, "+30%"), Some(30));
        assert_eq!(parse(ATTACK, "-30"), Some(-30));
        assert_eq!(parse(OUTPUT, "12dB"), Some(120));
        assert_eq!(parse(MIX, "100%"), Some(100));
        assert_eq!(parse(ATTACK, "999"), Some(100));
    }
}
