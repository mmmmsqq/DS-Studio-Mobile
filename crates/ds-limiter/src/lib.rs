//! DS Limiter：DS Studio Mobile 的限幅器。DSP 内联在本 crate 的 [`dsp`]，不碰 `ds-dsp`。
//!
//! 外观照 EPSM「DS LEVEL」分类里的 *Choongtai Limiter*（截图 `电平/Screenshot_…12-31-41-806`）：
//! 近黑炭灰面板、琥珀强调色、顶上一条标题带（插件名 + 模式小字 + 右端 IN / OUT 小表）、下面一整块
//! 近黑的曲线井（井里一条横的 ceiling 线、左缘一根 GR 竖条、进出峰值各一条短线），最底下一块分段组板
//! 放五个小旋钮。参数 id / 范围 / 默认值都没动。
//!
//! `Sound` 每块把增益衰减与输入 / 输出峰值写进 `Shared::meters`，编辑器的 `paint` 每帧读出来画表。

mod dsp;

use std::sync::Arc;

use ds_kit::{Card, Control, Kind, Levels, Mark, Meters, Setting, SmallFx, Sound, Spec, SILENT};
use nih_plug::prelude::*;
use os_ui::{Canvas, Color, Font, Rect};

/// 参数下标：前四个保持原来的顺序（保存状态按顺序读），`output` 追加在最后。
const CEILING: usize = 0;
const RELEASE: usize = 1;
const LOOKAHEAD: usize = 2;
const ATTACK: usize = 3;
const MIX: usize = 4;
const OUTPUT: usize = 5;

/// 五个设置：上限（存 0.1 dB，即 -240..0 表示 -24.0..0.0 dB）、释放（直接毫秒）、
/// 前视（毫秒）、干湿比（%）、输出增益（存 0.1 dB，-240..120 表示 -24.0..+12.0 dB）。
const SETTINGS: [Setting; 6] = [
    Setting { id: "ceiling", name: "Ceiling", range: (-240, 0), start: -3, magnet: Some(0) },
    Setting { id: "release", name: "Release", range: (10, 2000), start: 100, magnet: None },
    Setting { id: "lookahead", name: "Lookahead", range: (0, 50), start: 5, magnet: Some(0) },
    Setting { id: "attack", name: "Attack", range: (1, 100), start: 1, magnet: Some(1) },
    Setting { id: "mix", name: "Mix", range: (0, 100), start: 100, magnet: Some(100) },
    Setting { id: "output", name: "Output", range: (-240, 120), start: 0, magnet: Some(0) },
];

/// 面板 480×300：标题带 0..24、预设条 28..54、电平井 58..152、旋钮组板 166..292。
const SIZE: (u32, u32) = (480, 300);

/// 两张卡：顶部预设条（预设按钮画在它顶部）与底下的「LIMITER」旋钮组板。
const CARDS: [Card; 2] = [
    Card { x0: 8.0, x1: 472.0, y0: 28.0, y1: 54.0, heading: "" },
    Card { x0: 8.0, x1: 472.0, y0: 166.0, y1: 292.0, heading: "LIMITER" },
];

/// 六个旋钮排成一行：Ceiling / Release / Lookahead / Attack / Mix / Output。
const CONTROLS: [Control; 6] = [
    Control::Knob { id: "ceiling", cx: 48.0, cy: 224.0, r: 20.0, caption: "", bipolar: false },
    Control::Knob { id: "release", cx: 124.0, cy: 224.0, r: 20.0, caption: "", bipolar: false },
    Control::Knob { id: "lookahead", cx: 200.0, cy: 224.0, r: 20.0, caption: "", bipolar: false },
    Control::Knob { id: "attack", cx: 276.0, cy: 224.0, r: 20.0, caption: "", bipolar: false },
    Control::Knob { id: "mix", cx: 352.0, cy: 224.0, r: 20.0, caption: "", bipolar: false },
    Control::Knob { id: "output", cx: 428.0, cy: 224.0, r: 20.0, caption: "", bipolar: true },
];

/// 旋钮名字（旋钮的 caption 留空，好让框架把数值画在旋钮下面）。
const LABELS: [(f32, f32, &'static str); 6] = [
    (48.0, 194.0, "CEILING"),
    (124.0, 194.0, "RELEASE"),
    (200.0, 194.0, "LOOKAHEAD"),
    (276.0, 194.0, "ATTACK"),
    (352.0, 194.0, "MIX"),
    (428.0, 194.0, "OUTPUT"),
];

/// 电平井：整块面板宽的近黑井，里面画 ceiling 线、GR 竖条与进出峰值。
const WELL: Rect = Rect::new(8.0, 58.0, 464.0, 94.0);

/// 井左缘的 GR 竖条：0..12 dB，条从井顶往下长。
const GR_BAR: Rect = Rect::new(18.0, 74.0, 8.0, 64.0);

/// GR 表的满刻度（dB）。
const GR_FULL: f32 = 12.0;

/// 电平井的纵轴下限（dBFS）：比这更小的电平一律画在井底。
const FLOOR: f32 = -30.0;

/// 标题带的高度。
const HEAD_H: f32 = 24.0;

// ---------------------------------------------------------------------------------------------------------------
// 配色（照截图：近黑炭灰底 + 琥珀强调）

/// 面板底色：近黑暖炭灰的竖向渐变。
const PANEL_TOP: Color = Color::rgb(0x262626);
const PANEL_BOTTOM: Color = Color::rgb(0x161616);
/// 标题带：比面板亮一档，下缘一条更亮的细线。
const HEAD: Color = Color::rgb(0x2D2D2D);
const HEAD_LINE: Color = Color::rgb(0x3A3A3A);
/// 电平井的底、边框与网格。
const WELL_BG: Color = Color::rgb(0x101010);
const WELL_LINE: Color = Color::rgb(0x2C2C2C);
const GRID: Color = Color::rgb(0x242424);
/// 强调色：琥珀（旋钮弧线、数值、ceiling 线、GR 条）。
const ACCENT: Color = Color::rgb(0xE7C25C);
/// 井里的槽。
const TRACK: Color = Color::rgb(0x1C1C1C);
/// 面板上的亮字 / 暗字 / 更暗的小字。
const INK: Color = Color::rgb(0xD9D9D9);
const DIM: Color = Color::rgb(0x8E8E8E);
const FAINT: Color = Color::rgb(0x5C5C5C);

/// 标题、标题带右边的小字、井里的字。
const TITLE: Font = Font::new(11).bold();
const SUB: Font = Font::new(7).bold();
const TINY: Font = Font::new(7);

/// 五个工厂预设：名字 + 六个整数，顺序同 [`SETTINGS`]（ceiling, release, lookahead, attack, mix, output）。
const PRESETS: &[(&str, &[i32])] = &[
    ("Default", &[-3, 100, 5, 1, 100, 0]),
    ("Gentle", &[-10, 300, 10, 3, 100, 0]),
    ("Loud", &[-3, 50, 2, 1, 100, 30]),
    ("Master", &[-6, 80, 5, 1, 100, 20]),
    ("DJ", &[-30, 30, 1, 1, 100, 60]),
];

pub const SPEC: &Spec = &Spec {
    name: "DS Limiter",
    word: "LIMITER",
    about: "DS Studio's limiter",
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

/// dB 换线性增益（output 用）。
fn db_to_gain(db: f64) -> f64 {
    10f64.powf(db / 20.0)
}

/// 存进去的整数和给人看的文字的换算。
fn text(setting: usize, v: i32) -> String {
    match setting {
        CEILING => format!("{:.1}dB", v as f32 / 10.0),
        RELEASE => format!("{v}ms"),
        LOOKAHEAD => format!("{v}ms"),
        ATTACK => format!("{:.1}ms", v as f32 / 10.0),
        MIX => format!("{v}%"),
        OUTPUT => format!("{:+.1}dB", v as f32 / 10.0),
        _ => format!("{v}"),
    }
}

/// `text` 的逆：认 dB / ms / % 后缀，也认不带后缀的纯数字，最后夹回范围。
fn parse(setting: usize, s: &str) -> Option<i32> {
    let t = s.trim();
    let t = t
        .strip_suffix("dB")
        .or_else(|| t.strip_suffix("db"))
        .or_else(|| t.strip_suffix("ms"))
        .or_else(|| t.strip_suffix('%'))
        .unwrap_or(t)
        .trim();
    let f: f32 = t.parse().ok()?;
    // 上限和输出增益是 0.1 dB 一格，其余按原值存
    let scaled = if setting == CEILING || setting == OUTPUT { f * 10.0 } else { f };
    let (lo, hi) = SETTINGS[setting].range;
    Some((scaled.round() as i32).clamp(lo, hi))
}

/// 左右声道的峰值，换成 dBFS（静音用 [`SILENT`] 兜底）。
fn peak_db(left: &[f32], right: &[f32]) -> f32 {
    let peak = left.iter().chain(right.iter()).fold(0.0f32, |m, &s| m.max(s.abs()));
    if peak > 0.0 { (20.0 * peak.log10()).max(SILENT) } else { SILENT }
}

/// 这一块的增益衰减（dB，正数）：输入峰值减去限幅后的峰值，夹到表满刻度。
fn reduction_db(input: f32, limited: f32) -> f32 {
    (input - limited).clamp(0.0, GR_FULL)
}

struct LimiterSound {
    dsp: dsp::Limiter,
    v: [i32; 6],
    /// 音频线程写电平的通道（`SmallFx::initialize` 交进来）。
    meters: Option<Arc<Meters>>,
}

impl Sound for LimiterSound {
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
            v[CEILING] as f64 / 10.0, // 存 0.1 dB，换成 dB
            v[RELEASE] as f64,        // 本来就是毫秒
            v[LOOKAHEAD] as f64,      // 本来就是毫秒
            v[ATTACK] as f64 / 10.0,  // 0.1 毫秒一格
            v[MIX] as f64 / 100.0,    // % 换成 0..1
        );
        // 限幅之后、输出增益之前的峰值，用来算这一块的 GR。
        let limited = peak_db(left, right);
        // Output：限幅之后再整体乘一次输出增益（默认 0 dB 即不改变）
        let gain = db_to_gain(v[OUTPUT] as f64 / 10.0);
        for x in left.iter_mut().chain(right.iter_mut()) {
            *x = (*x as f64 * gain) as f32;
        }
        if let Some(meters) = &self.meters {
            meters.set(reduction_db(input, limited), input, peak_db(left, right));
        }
    }
}

fn sound(rate: u32, v: &[i32]) -> Box<dyn Sound> {
    let mut s = LimiterSound { dsp: dsp::Limiter::default(), v: [0; 6], meters: None };
    s.set_sample_rate(rate);
    s.v = std::array::from_fn(|i| SETTINGS[i].start);
    s.set(v);
    Box::new(s)
}

/// `Spec::backdrop`：整块面板的近黑炭灰渐变 + 顶上一条标题带 + 电平井的底与网格。
fn backdrop(c: &mut Canvas, r: Rect) {
    c.fill_rect_gradient(r, PANEL_TOP, PANEL_BOTTOM, 0.0);
    // 标题带：亮一档的横条，下缘一条细线收边。
    c.fill_rect(Rect::new(0.0, 0.0, r.w, HEAD_H), HEAD);
    c.fill_rect(Rect::new(0.0, HEAD_H - 1.0, r.w, 1.0), HEAD_LINE);
    // 插件名前面一道琥珀竖条，名字本身也用琥珀。
    c.fill_rrect(Rect::new(10.0, 7.0, 3.0, 10.0), 1.5, ACCENT);
    c.text(TITLE, 18.0, 5.0, ACCENT, "LIMITER");
    let tw = c.text_width(TITLE, "LIMITER");
    c.text(SUB, (18.0 + tw + 8.0).round(), 9.0, FAINT, "MASTERING · SAFETY");
    // 电平井。
    well(c, WELL, 4, 6);
}

/// 一块近黑的电平井：圆角底、一像素边、若干竖线和横线做的网格。
fn well(c: &mut Canvas, r: Rect, cols: u32, rows: u32) {
    c.fill_rrect(r, 6.0, WELL_BG);
    c.stroke_rrect(r.inset(0.5), 6.0, 1.0, WELL_LINE);
    for i in 1..cols {
        let x = (r.x + r.w * i as f32 / cols as f32).round();
        c.fill_rect(Rect::new(x, r.y + 2.0, 1.0, r.h - 4.0), GRID);
    }
    for i in 1..rows {
        let y = (r.y + r.h * i as f32 / rows as f32).round();
        c.fill_rect(Rect::new(r.x + 2.0, y, r.w - 4.0, 1.0), GRID);
    }
}

/// 把 dBFS 换成井里的纵坐标：`FLOOR` 在井底，0 dBFS 在井顶（上下各留 8 px）。
fn db_y(w: Rect, db: f32) -> f32 {
    let db = if db.is_finite() { db.clamp(FLOOR, 0.0) } else { FLOOR };
    let t = (db - FLOOR) / -FLOOR;
    (w.bottom() - 8.0 - t * (w.h - 16.0)).round()
}

/// 井左缘的竖直 GR 条：槽 + 从顶往下长的琥珀条。
fn gr_bar(c: &mut Canvas, r: Rect, gr: f32) {
    c.fill_rrect(r, 2.0, TRACK);
    let n = (gr / GR_FULL).clamp(0.0, 1.0);
    let h = (r.h * n).round();
    if h > 1.0 {
        c.fill_rrect(Rect::new(r.x, r.y, r.w, h), 2.0, ACCENT);
    }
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

/// `Spec::paint`：井里的 ceiling 线、进出峰值、GR 条与读数，标题带右端的小表。
///
/// 旋钮的名字由 [`LABELS`] 画在旋钮上方，数值由框架用强调色画在旋钮下面。
fn paint(c: &mut Canvas, _area: Rect, v: &[i32], levels: Levels) {
    let w = WELL;
    let ceil = v[CEILING] as f32 / 10.0;
    // 0 dBFS 的顶线与每 6 dB 一道的刻度线。
    let top = db_y(w, 0.0);
    c.fill_rect(Rect::new(w.x + 34.0, top, w.w - 42.0, 1.0), GRID);
    // ceiling 线：一条琥珀横线，右边标出数值。
    let cy = db_y(w, ceil);
    c.fill_rect(Rect::new(w.x + 34.0, cy, w.w - 42.0, 1.0), ACCENT);
    c.text(TINY, w.x + 38.0, (cy - 10.0).max(w.y + 4.0).round(), ACCENT, &format!("CEILING {ceil:.1} dB"));
    // 输入峰值（暗）与输出峰值（亮）各一条短线，画在井的左右两端。
    let iy = db_y(w, levels.input);
    c.fill_rect(Rect::new(w.x + 34.0, iy, 46.0, 2.0), DIM);
    let oy = db_y(w, levels.output);
    c.fill_rect(Rect::new(w.right() - 54.0, oy, 46.0, 2.0), INK);
    // GR 竖条与它的名字。
    let gr = if levels.gr.is_finite() { levels.gr.clamp(0.0, GR_FULL) } else { 0.0 };
    gr_bar(c, GR_BAR, gr);
    c.text_center(TINY, Rect::new(GR_BAR.x - 12.0, GR_BAR.y - 11.0, GR_BAR.w + 24.0, 9.0), FAINT, "GR");
    // 井底左角的读数。
    let read = format!("GR {gr:.1} dB · IN {:.1} dBFS · OUT {:.1} dBFS", levels.input, levels.output);
    c.text(TINY, w.x + 34.0, w.bottom() - 14.0, INK, &read);
    // 标题带右边的小表。
    head_meters(c, levels);
}

pub struct DsLimiterKind;

impl Kind for DsLimiterKind {
    const SPEC: &'static Spec = SPEC;
    const CLAP_ID: &'static str = "org.openstudio.ds-limiter";
    const CLAP_DESCRIPTION: &'static str = "DS Studio's limiter";
    const CLAP_FEATURES: &'static [ClapFeature] = &[ClapFeature::AudioEffect, ClapFeature::Limiter];
    const VST3_CLASS_ID: [u8; 16] = *b"DSStudioLimiter0";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] =
        &[Vst3SubCategory::Fx, Vst3SubCategory::Dynamics];
}

pub type DsLimiter = SmallFx<DsLimiterKind>;

#[cfg(not(feature = "linked"))]
nih_export_clap!(DsLimiter);
#[cfg(not(feature = "linked"))]
nih_export_vst3!(DsLimiter);
os_plugkit::linked_clap_entry!(DsLimiter);
