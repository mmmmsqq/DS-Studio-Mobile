//! DS Compressor：DS Studio Mobile 的压缩器，DSP 用 `ds-dsp::Compressor`；外壳和编辑器换成 `ds-kit`。
//!
//! 外观照 EPSM「DS LEVEL」分类里的 *Choongtai Compressor*（截图 `电平/Screenshot_…12-30-48-143`）：
//! 近黑炭灰面板、琥珀强调色、顶上一条带插件名的标题带、下面一块大曲线井、井底一排小旋钮、最底下一组
//! 分段组板；曲线井的画法借 *Choongtai Pack*（`…12-31-50-596`）那条斜线：井里先画 1:1 参考斜线，
//! 再画按阈值 / 比率 / 拐点算出来的压缩曲线，井右缘一根琥珀 GR 竖条，井底写这一块的读数。标题带右端
//! 是 IN / OUT 两条小电平，对应截图右上角那一对小表。
//!
//! 参数按 0.1 一格存：Threshold/Ratio/Attack/Release/Knee 都是十分之一单位，Mix 是百分比，
//! Output 是 0.1 dB（-240..120 表示 -24.0..+12.0 dB）。参数 id / 范围 / 默认值都没动。
//!
//! `Sound` 每块把增益衰减与输入 / 输出峰值写进 `Shared::meters`，编辑器每帧读出来画表。

use std::sync::Arc;

use ds_kit::{Card, Control, Kind, Levels, Mark, Meters, Setting, SmallFx, Sound, Spec, SILENT};
use nih_plug::prelude::*;
use os_ui::{Canvas, Color, Font, Rect};

/// 参数下标：前六个保持原来的顺序（保存状态按顺序读），`output` 追加在最后。
const THRESHOLD: usize = 0;
const RATIO: usize = 1;
const ATTACK: usize = 2;
const RELEASE: usize = 3;
const TYPE: usize = 4;
const MIX: usize = 5;
const OUTPUT: usize = 6;

const SETTINGS: [Setting; 7] = [
    Setting { id: "threshold", name: "Threshold", range: (-600, 0), start: -200, magnet: None },
    Setting { id: "ratio", name: "Ratio", range: (10, 200), start: 40, magnet: Some(10) },
    Setting { id: "attack", name: "Attack", range: (1, 1000), start: 100, magnet: None },
    Setting { id: "release", name: "Release", range: (10, 2000), start: 1000, magnet: None },
    Setting { id: "type", name: "Type", range: (0, 3), start: 2, magnet: None },
    Setting { id: "mix", name: "Mix", range: (0, 100), start: 100, magnet: None },
    Setting { id: "output", name: "Output", range: (-240, 120), start: 0, magnet: Some(0) },
];

/// 面板 480×300：标题带 0..24、预设条 28..54、曲线井 58..140、组板 156..292。
const SIZE: (u32, u32) = (480, 300);

/// 三张卡：顶部预设条（预设按钮画在它顶部），左下「DYNAMICS」五个旋钮，右下「OUTPUT」两个旋钮。
///
/// 组名交给框架画在卡片上方的细线上（强调色、字距拉开的小字），和截图里 MASTER / ENVELOPE 那种分段
/// 标题一个用法。曲线井不套卡片，好让近黑的面板整片露出来。
const CARDS: [Card; 3] = [
    Card { x0: 8.0, x1: 472.0, y0: 28.0, y1: 54.0, heading: "" },
    Card { x0: 8.0, x1: 352.0, y0: 156.0, y1: 292.0, heading: "DYNAMICS" },
    Card { x0: 360.0, x1: 472.0, y0: 156.0, y1: 292.0, heading: "OUTPUT" },
];

/// 七个旋钮：左边组 3+2（阈值 / 比率 / 拐点，启动 / 释放），右边组上下两个（Mix / Output）。
///
/// 半径 16：截图里的旋钮相对面板很小，这样一组两行也放得下「名字在上、数值在下」。
const CONTROLS: [Control; 7] = [
    Control::Knob { id: "threshold", cx: 64.0, cy: 184.0, r: 16.0, caption: "", bipolar: false },
    Control::Knob { id: "ratio", cx: 180.0, cy: 184.0, r: 16.0, caption: "", bipolar: false },
    Control::Segments { id: "type", x0: 228.0, x1: 344.0, y: 178.0, names: &TYPE_NAMES },
    Control::Knob { id: "attack", cx: 64.0, cy: 248.0, r: 16.0, caption: "", bipolar: false },
    Control::Knob { id: "release", cx: 180.0, cy: 248.0, r: 16.0, caption: "", bipolar: false },
    Control::Knob { id: "mix", cx: 416.0, cy: 184.0, r: 16.0, caption: "", bipolar: false },
    Control::Knob { id: "output", cx: 416.0, cy: 248.0, r: 16.0, caption: "", bipolar: true },
];

/// 旋钮名字（旋钮的 caption 留空，好让框架把数值画在旋钮下面）。
const LABELS: [(f32, f32, &'static str); 6] = [
    (64.0, 158.0, "THRESHOLD"),
    (180.0, 158.0, "RATIO"),
    (64.0, 222.0, "ATTACK"),
    (180.0, 222.0, "RELEASE"),
    (416.0, 158.0, "MIX"),
    (416.0, 222.0, "OUTPUT"),
];

/// 压缩类型的档位名与各自的拐点（dB）：Fruity Compressor 的 Hard / Medium / Vintage / Soft。
const TYPE_NAMES: [&str; 4] = ["Hard", "Medium", "Vintage", "Soft"];
const TYPE_KNEE: [f64; 4] = [0.0, 6.0, 12.0, 24.0];

/// 曲线井：整块面板宽的近黑井，网格 + 传输曲线 + 右缘 GR 条。
const WELL: Rect = Rect::new(8.0, 58.0, 464.0, 82.0);

/// 井右缘的 GR 竖条：0..24 dB，条从井顶往下长。
const GR_BAR: Rect = Rect::new(452.0, 74.0, 8.0, 52.0);

/// GR 表的满刻度（dB）。
const GR_FULL: f32 = 24.0;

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
/// 曲线井的底、边框与网格。
const WELL_BG: Color = Color::rgb(0x101010);
const WELL_LINE: Color = Color::rgb(0x2C2C2C);
const GRID: Color = Color::rgb(0x242424);
/// 强调色：琥珀（旋钮弧线、数值、曲线、GR 条）。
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

/// 五个工厂预设：名字 + 七个整数，顺序同 [`SETTINGS`]（threshold, ratio, attack, release, type, mix, output）。
const PRESETS: &[(&str, &[i32])] = &[
    ("Default", &[-200, 40, 100, 1000, 2, 100, 0]),
    ("Vocal", &[-240, 30, 150, 600, 3, 100, 30]),
    ("Drums", &[-180, 80, 30, 200, 0, 100, -20]),
    ("Bass", &[-220, 60, 300, 1200, 1, 100, 20]),
    ("Glue", &[-140, 20, 300, 1500, 3, 100, -10]),
];

pub const SPEC: &Spec = &Spec {
    name: "DS Compressor",
    word: "COMP",
    about: "DS Studio's compressor",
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

/// Type 档位换拐点（dB）：越软的档拐点越宽。
fn type_knee(index: i32) -> f64 {
    TYPE_KNEE.get(index.clamp(0, 3) as usize).copied().unwrap_or(12.0)
}

fn text(setting: usize, v: i32) -> String {
    match setting {
        THRESHOLD => format!("{:.1}dB", v as f32 / 10.0),
        RATIO => format!("{:.1}:1", v as f32 / 10.0),
        ATTACK => format!("{:.1}ms", v as f32 / 10.0),
        RELEASE => format!("{:.1}ms", v as f32 / 10.0),
        TYPE => TYPE_NAMES[v.clamp(0, 3) as usize].to_owned(),
        OUTPUT => format!("{:+.1}dB", v as f32 / 10.0),
        MIX => format!("{v}%"),
        _ => format!("{v}"),
    }
}

/// 认 `dB` / `ms` / `:1` / `%` 后缀，也认不带后缀的纯数字，最后夹回范围。
fn parse(setting: usize, s: &str) -> Option<i32> {
    if setting == TYPE {
        let q = s.trim().to_ascii_lowercase();
        return TYPE_NAMES
            .iter()
            .position(|n| n.to_ascii_lowercase().starts_with(&q) || q.starts_with(&n.to_ascii_lowercase()))
            .map(|i| i as i32);
    }
    let t = s.trim();
    let t = t
        .strip_suffix("dB")
        .or_else(|| t.strip_suffix("db"))
        .or_else(|| t.strip_suffix("ms"))
        .or_else(|| t.strip_suffix(":1"))
        .or_else(|| t.strip_suffix('%'))
        .unwrap_or(t)
        .trim();
    let f: f32 = t.parse().ok()?;
    // Mix 按原值存，其余参数都按 0.1 一格存（dB 与 ratio 是 0.1，attack/release 是 0.1 ms）
    let scaled = if setting == MIX { f } else { f * 10.0 };
    let (lo, hi) = SETTINGS[setting].range;
    Some((scaled.round() as i32).clamp(lo, hi))
}

/// 左右声道的峰值，换成 dBFS（静音用 [`SILENT`] 兜底）。
fn peak_db(left: &[f32], right: &[f32]) -> f32 {
    let peak = left.iter().chain(right.iter()).fold(0.0f32, |m, &s| m.max(s.abs()));
    if peak > 0.0 { (20.0 * peak.log10()).max(SILENT) } else { SILENT }
}

/// 这一块的增益衰减（dB，正数）：输入峰值减去压缩后的峰值。
///
/// `ds-dsp::Compressor` 不回报它自己的 GR，所以按块前后峰值差算，画表够用。
fn reduction_db(input: f32, compressed: f32) -> f32 {
    (input - compressed).clamp(0.0, GR_FULL)
}

struct CompSound {
    dsp: ds_dsp::Compressor,
    v: [i32; 7],
    /// 音频线程写电平的通道（`SmallFx::initialize` 交进来）。
    meters: Option<Arc<Meters>>,
}

impl Sound for CompSound {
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
            v[THRESHOLD] as f64 / 10.0,
            v[RATIO] as f64 / 10.0,
            v[ATTACK] as f64 / 10.0,
            v[RELEASE] as f64 / 10.0,
            type_knee(v[TYPE]),
            0.0,
            v[MIX] as f64 / 100.0,
        );
        // 压缩之后的峰值（输出增益之前），用来算这一块的 GR。
        let compressed = peak_db(left, right);
        // Output：压缩之后再整体乘一次（默认 0 dB 即不改变）。
        let gain = db_to_gain(v[OUTPUT] as f64 / 10.0);
        for x in left.iter_mut().chain(right.iter_mut()) {
            *x = (*x as f64 * gain) as f32;
        }
        if let Some(meters) = &self.meters {
            meters.set(reduction_db(input, compressed), input, peak_db(left, right));
        }
    }
}

fn sound(rate: u32, v: &[i32]) -> Box<dyn Sound> {
    let mut s = CompSound { dsp: ds_dsp::Compressor::default(), v: [0; 7], meters: None };
    s.set_sample_rate(rate);
    s.v = std::array::from_fn(|i| SETTINGS[i].start);
    s.set(v);
    Box::new(s)
}

/// `Spec::backdrop`：整块面板的近黑炭灰渐变 + 顶上一条标题带 + 曲线井的底与网格。
///
/// 静态的东西（标题、井、网格）都画在这里，旋钮与曲线压在它上面。
fn backdrop(c: &mut Canvas, r: Rect) {
    c.fill_rect_gradient(r, PANEL_TOP, PANEL_BOTTOM, 0.0);
    // 标题带：亮一档的横条，下缘一条细线收边（截图里插件名那一行）。
    c.fill_rect(Rect::new(0.0, 0.0, r.w, HEAD_H), HEAD);
    c.fill_rect(Rect::new(0.0, HEAD_H - 1.0, r.w, 1.0), HEAD_LINE);
    // 插件名前面一道琥珀竖条，名字本身也用琥珀（截图里就是这种「▍Limiter」）。
    c.fill_rrect(Rect::new(10.0, 7.0, 3.0, 10.0), 1.5, ACCENT);
    c.text(TITLE, 18.0, 5.0, ACCENT, "COMPRESSOR");
    let tw = c.text_width(TITLE, "COMPRESSOR");
    c.text(SUB, (18.0 + tw + 8.0).round(), 9.0, FAINT, "FET GLUE · GR 0-24 dB");
    // 曲线井。
    well(c, WELL);
}

/// 一块近黑的曲线井：圆角底、一像素边、八竖四横的网格。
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

/// 传输曲线：横轴输入 -60..0 dB，纵轴输出 -60..0 dB。
///
/// 先画 1:1 的参考斜线，再按阈值 / 比率 / 拐点算一遍：拐点里用二次过渡，两头各是 1:1 与 1:ratio。
fn transfer(c: &mut Canvas, w: Rect, threshold: f32, ratio: f32, knee: f32) {
    let a = plot(w);
    if a.w < 4.0 || a.h < 4.0 {
        return;
    }
    // 1:1 参考线（淡灰，被压下去多少一眼就看出来）。
    c.line(a.x, a.bottom(), a.right(), a.y, 1.0, GRID);
    let full = 60.0f32;
    let n = a.w.max(2.0) as usize;
    let mut pts = Vec::with_capacity(n + 1);
    for i in 0..=n {
        let xin = -full + full * i as f32 / n as f32;
        let over = xin - threshold;
        let half = (knee / 2.0).max(0.001);
        // 拐点里的过渡系数：0 = 还没开始压，1 = 完全按 ratio 压。
        let t = ((over + half) / (2.0 * half)).clamp(0.0, 1.0);
        let gr_full = over.max(0.0) * (1.0 - 1.0 / ratio.max(1.0));
        let yout = (xin - gr_full * t * t).clamp(-full, 0.0);
        pts.push((a.x + (xin + full) / full * a.w, a.bottom() - (yout + full) / full * a.h));
    }
    c.polyline(&pts, 1.6, ACCENT);
    // 阈值处一道竖线，旁边小小一个 THR 标记。
    let tx = (a.x + (threshold + full) / full * a.w).round();
    c.fill_rect(Rect::new(tx, a.y, 1.0, a.h), Color::rgb(0x3A3A3A));
    c.text(TINY, tx + 3.0, a.bottom() - 10.0, FAINT, "THR");
}

/// 井里留给曲线的那块：左右上各留一点，底下留出读数那一行。
fn plot(w: Rect) -> Rect {
    Rect::new(w.x + 14.0, w.y + 20.0, w.w - 28.0, w.h - 46.0)
}

/// 井右缘的竖直 GR 条：槽 + 从顶往下长的琥珀条。
fn gr_bar(c: &mut Canvas, r: Rect, gr: f32) {
    c.fill_rrect(r, 2.0, TRACK);
    let n = (gr / GR_FULL).clamp(0.0, 1.0);
    let h = (r.h * n).round();
    if h > 1.0 {
        c.fill_rrect(Rect::new(r.x, r.y, r.w, h), 2.0, ACCENT);
    }
}

/// 标题带右端的 IN / OUT 小电平（和截图右上角那对横条一样）：-60..0 dBFS 映射成条长。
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

/// `Spec::paint`：曲线井里的传输曲线、GR 条与读数，标题带右端的 IN / OUT 小电平。
///
/// 旋钮的名字由 [`LABELS`] 画在旋钮上方，数值由框架用强调色画在旋钮下面。
fn paint(c: &mut Canvas, _area: Rect, v: &[i32], levels: Levels) {
    let w = WELL;
    let threshold = v[THRESHOLD] as f32 / 10.0;
    let ratio = v[RATIO] as f32 / 10.0;
    let knee = type_knee(v[TYPE]) as f32;
    // 井顶一行小字：这一块按什么在压。
    let head = format!(
        "THRESH {threshold:.1} dB · RATIO {ratio:.1}:1 · {}",
        TYPE_NAMES[v[TYPE].clamp(0, 3) as usize].to_uppercase()
    );
    c.text(TINY, w.x + 9.0, w.y + 5.0, FAINT, &head);
    // 曲线与 GR 条。
    transfer(c, w, threshold, ratio, knee);
    let gr = if levels.gr.is_finite() { levels.gr.clamp(0.0, GR_FULL) } else { 0.0 };
    gr_bar(c, GR_BAR, gr);
    c.text_center(TINY, Rect::new(GR_BAR.x - 8.0, GR_BAR.y - 11.0, GR_BAR.w + 16.0, 9.0), FAINT, "GR");
    // 井左下角：这一块的衰减与进出电平（亮一点，和井里的小字分开）。
    let read = format!("GR {gr:.1} dB · IN {:.1} dBFS · OUT {:.1} dBFS", levels.input, levels.output);
    c.text(TINY, w.x + 9.0, w.bottom() - 14.0, INK, &read);
    // 标题带右边的小表。
    head_meters(c, levels);
}

pub struct DsCompKind;

impl Kind for DsCompKind {
    const SPEC: &'static Spec = SPEC;
    const CLAP_ID: &'static str = "org.openstudio.ds-comp";
    const CLAP_DESCRIPTION: &'static str = "DS Studio's compressor";
    const CLAP_FEATURES: &'static [ClapFeature] = &[ClapFeature::AudioEffect, ClapFeature::Distortion];
    const VST3_CLASS_ID: [u8; 16] = *b"DSStudioComp0000";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] = &[Vst3SubCategory::Fx, Vst3SubCategory::Distortion];
}

pub type DsComp = SmallFx<DsCompKind>;

#[cfg(not(feature = "linked"))]
nih_export_clap!(DsComp);
#[cfg(not(feature = "linked"))]
nih_export_vst3!(DsComp);
os_plugkit::linked_clap_entry!(DsComp);
