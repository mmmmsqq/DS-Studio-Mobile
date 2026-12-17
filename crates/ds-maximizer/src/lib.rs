//! DS Maximizer：类似 FL Maximus 单段模式的母带最大化器。
//!
//! 参数存储为整数：dB 类参数以 0.1 dB 为单位，Ratio 以 0.1 为单位，Release 以毫秒为单位。
//! DSP 内联在本 crate 的 [`dsp`] 模块里（前瞻 + 软拐点压缩 + 硬限幅），不依赖 `ds-dsp`。
//!
//! 外观照 EPSM「DS LEVEL」分类里的 *Choongtai Maximizer*（截图 `电平/Screenshot_…12-31-45-113`）：
//! 近黑炭灰面板、琥珀强调色、顶上一套标题带，下面一整块近黑的大曲线井——左边是 1:1 参考线与按
//! 阈值 / 比率算出来的斜线，斜线底下压着一大片半透明的琥珀（截图里那块大色块），井右缘一根 GR 竖条；
//! 最底下两块分段组板「LOUDNESS」「ENVELOPE」。参数 id / 范围 / 默认值都没动。
//!
//! `Sound` 每块把增益衰减与输入 / 输出峰值写进 `Shared::meters`，编辑器的 `paint` 每帧读出来画。

mod dsp;

use std::sync::Arc;

use ds_kit::{Card, Control, Kind, Levels, Mark, Meters, Setting, SmallFx, Sound, Spec, SILENT};
use nih_plug::prelude::*;
use os_ui::{Canvas, Color, Font, Rect};

/// 参数下标：前五个保持原来的顺序（保存状态按顺序读），`output` 追加在最后。
const THRESHOLD: usize = 0;
const RATIO: usize = 1;
const RELEASE: usize = 2;
const CEILING: usize = 3;
const MIX: usize = 4;
const OUTPUT: usize = 5;

/// 参数：Threshold -40..0 dB、Ratio 1:1..20:1、Release 10..2000 ms、
/// Ceiling -24..0 dB、Mix 0..100%、Output -24..+12 dB。
const SETTINGS: [Setting; 6] = [
    Setting { id: "threshold", name: "Threshold", range: (-400, 0), start: -120, magnet: None },
    Setting { id: "ratio", name: "Ratio", range: (10, 200), start: 40, magnet: Some(10) },
    Setting { id: "release", name: "Release", range: (10, 2000), start: 200, magnet: None },
    Setting { id: "ceiling", name: "Ceiling", range: (-240, 0), start: -3, magnet: Some(0) },
    Setting { id: "mix", name: "Mix", range: (0, 100), start: 100, magnet: None },
    Setting { id: "output", name: "Output", range: (-240, 120), start: 0, magnet: Some(0) },
];

/// 面板 480×300：标题带 0..24、预设条 28..54、曲线井 58..170、组板 184..292。
const SIZE: (u32, u32) = (480, 300);

/// 三张卡：顶部预设条、左下「LOUDNESS」、右下「ENVELOPE」。
const CARDS: [Card; 3] = [
    Card { x0: 8.0, x1: 472.0, y0: 28.0, y1: 54.0, heading: "" },
    Card { x0: 8.0, x1: 252.0, y0: 184.0, y1: 292.0, heading: "LOUDNESS" },
    Card { x0: 260.0, x1: 472.0, y0: 184.0, y1: 292.0, heading: "ENVELOPE" },
];

/// 六个旋钮：左边组 阈值 / 比率 / 上限，右边组 释放 / 干湿 / 输出。
const CONTROLS: [Control; 6] = [
    Control::Knob { id: "threshold", cx: 46.0, cy: 234.0, r: 18.0, caption: "", bipolar: false },
    Control::Knob { id: "ratio", cx: 130.0, cy: 234.0, r: 18.0, caption: "", bipolar: false },
    Control::Knob { id: "ceiling", cx: 214.0, cy: 234.0, r: 18.0, caption: "", bipolar: false },
    Control::Knob { id: "release", cx: 296.0, cy: 234.0, r: 18.0, caption: "", bipolar: false },
    Control::Knob { id: "mix", cx: 368.0, cy: 234.0, r: 18.0, caption: "", bipolar: false },
    Control::Knob { id: "output", cx: 440.0, cy: 234.0, r: 18.0, caption: "", bipolar: true },
];

/// 旋钮名字（旋钮的 caption 留空，好让框架把数值画在旋钮下面）。
const LABELS: [(f32, f32, &'static str); 6] = [
    (46.0, 206.0, "THRESHOLD"),
    (130.0, 206.0, "RATIO"),
    (214.0, 206.0, "CEILING"),
    (296.0, 206.0, "RELEASE"),
    (368.0, 206.0, "MIX"),
    (440.0, 206.0, "OUTPUT"),
];

/// 曲线井：整块面板宽的近黑井，画传输曲线、琥珀色块与 GR 条。
const WELL: Rect = Rect::new(8.0, 58.0, 464.0, 112.0);

/// 井右缘的 GR 竖条：0..18 dB，条从井顶往下长。
const GR_BAR: Rect = Rect::new(452.0, 76.0, 8.0, 80.0);

/// GR 表的满刻度（dB）。
const GR_FULL: f32 = 18.0;

/// 传输曲线的坐标范围（dB）：横轴与纵轴都是 -48..0。
const FULL: f32 = 48.0;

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
/// 强调色：琥珀（旋钮弧线、数值、曲线、色块、GR 条）。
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

/// 五个工厂预设：名字 + 六个整数，顺序同 [`SETTINGS`]（threshold, ratio, release, ceiling, mix, output）。
const PRESETS: &[(&str, &[i32])] = &[
    ("Default", &[-120, 40, 200, -3, 100, 0]),
    ("Loud", &[-200, 80, 120, -10, 100, 20]),
    ("Streaming", &[-160, 60, 250, -10, 100, 10]),
    ("Transparent", &[-60, 20, 400, -30, 100, 0]),
    ("Crush", &[-300, 150, 600, -3, 100, 40]),
];

pub const SPEC: &Spec = &Spec {
    name: "DS Maximizer",
    word: "MAXIMIZER",
    about: "DS Studio's master maximizer",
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

/// 每个参数的显示文字。
fn text(setting: usize, v: i32) -> String {
    match setting {
        THRESHOLD | CEILING => format!("{:.1}dB", v as f32 / 10.0),
        RATIO => format!("{:.1}:1", v as f32 / 10.0),
        RELEASE => format!("{v}ms"),
        MIX => format!("{v}%"),
        OUTPUT => format!("{:+.1}dB", v as f32 / 10.0),
        _ => format!("{v}"),
    }
}

/// 把用户输入的文字解析回存储值。
fn parse(setting: usize, s: &str) -> Option<i32> {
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
    // Threshold、Ratio、Ceiling、Output 存的是十分之一单位，Release 和 Mix 是原值。
    let scaled = match setting {
        THRESHOLD | RATIO | CEILING | OUTPUT => f * 10.0,
        _ => f,
    };
    let (lo, hi) = SETTINGS[setting].range;
    Some((scaled.round() as i32).clamp(lo, hi))
}

/// 左右声道的峰值，换成 dBFS（静音用 [`SILENT`] 兜底）。
fn peak_db(left: &[f32], right: &[f32]) -> f32 {
    let peak = left.iter().chain(right.iter()).fold(0.0f32, |m, &s| m.max(s.abs()));
    if peak > 0.0 { (20.0 * peak.log10()).max(SILENT) } else { SILENT }
}

/// 这一块的增益衰减（dB，正数）：输入峰值减去最大化后的峰值，夹到表满刻度。
fn reduction_db(input: f32, maximized: f32) -> f32 {
    (input - maximized).clamp(0.0, GR_FULL)
}

struct MaximizerSound {
    dsp: dsp::Maximizer,
    v: [i32; 6],
    /// 音频线程写电平的通道（`SmallFx::initialize` 交进来）。
    meters: Option<Arc<Meters>>,
}

impl Sound for MaximizerSound {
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
            v[RELEASE] as f64,
            v[CEILING] as f64 / 10.0,
            v[MIX] as f64 / 100.0,
        );
        // 最大化之后、输出增益之前的峰值，用来算这一块的 GR。
        let maximized = peak_db(left, right);
        // Output：最大化之后再整体乘一次输出增益（默认 0 dB 即不改变）
        let gain = db_to_gain(v[OUTPUT] as f64 / 10.0);
        for x in left.iter_mut().chain(right.iter_mut()) {
            *x = (*x as f64 * gain) as f32;
        }
        if let Some(meters) = &self.meters {
            meters.set(reduction_db(input, maximized), input, peak_db(left, right));
        }
    }
}

fn sound(rate: u32, v: &[i32]) -> Box<dyn Sound> {
    let mut s = MaximizerSound { dsp: dsp::Maximizer::default(), v: [0; 6], meters: None };
    s.set_sample_rate(rate);
    s.v = std::array::from_fn(|i| SETTINGS[i].start);
    s.set(v);
    Box::new(s)
}

/// `Spec::backdrop`：整块面板的近黑炭灰渐变 + 顶上一条标题带 + 曲线井的底与网格。
fn backdrop(c: &mut Canvas, r: Rect) {
    c.fill_rect_gradient(r, PANEL_TOP, PANEL_BOTTOM, 0.0);
    // 标题带：亮一档的横条，下缘一条细线收边。
    c.fill_rect(Rect::new(0.0, 0.0, r.w, HEAD_H), HEAD);
    c.fill_rect(Rect::new(0.0, HEAD_H - 1.0, r.w, 1.0), HEAD_LINE);
    // 插件名前面一道琥珀竖条，名字本身也用琥珀。
    c.fill_rrect(Rect::new(10.0, 7.0, 3.0, 10.0), 1.5, ACCENT);
    c.text(TITLE, 18.0, 5.0, ACCENT, "MAXIMIZER");
    let tw = c.text_width(TITLE, "MAXIMIZER");
    c.text(SUB, (18.0 + tw + 8.0).round(), 9.0, FAINT, "MASTERING · GR 0-18 dB");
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

/// 传输曲线与它底下的琥珀色块：横轴输入 -48..0 dB，纵轴输出 -48..0 dB。
///
/// 斜线按阈值 / 比率算（超过阈值按 1:ratio 走），斜线到井底之间铺一层半透明琥珀——截图里那块大色块。
fn curve(c: &mut Canvas, w: Rect, threshold: f32, ratio: f32) {
    let a = plot(w);
    if a.w < 4.0 || a.h < 4.0 {
        return;
    }
    // 1:1 参考线（淡灰）。
    c.line(a.x, a.bottom(), a.right(), a.y, 1.0, GRID);
    let n = a.w.max(2.0) as usize;
    let mut pts = Vec::with_capacity(n + 1);
    for i in 0..=n {
        let xin = -FULL + FULL * i as f32 / n as f32;
        let over = (xin - threshold).max(0.0);
        let yout = (xin - over * (1.0 - 1.0 / ratio.max(1.0))).clamp(-FULL, 0.0);
        pts.push((a.x + (xin + FULL) / FULL * a.w, a.bottom() - (yout + FULL) / FULL * a.h));
    }
    // 先铺色块（曲线 → 右下角 → 左下角），再画线，线才不会被色块盖住。
    let mut area = pts.clone();
    area.push((a.right(), a.bottom()));
    area.push((a.x, a.bottom()));
    c.fill_polygon(&area, ACCENT.with_alpha(38));
    c.polyline(&pts, 1.6, ACCENT);
    // 阈值处一道竖线，旁边写阈值。
    let tx = (a.x + (threshold + FULL) / FULL * a.w).round();
    c.fill_rect(Rect::new(tx, a.y, 1.0, a.h), Color::rgb(0x3A3A3A));
    c.text(TINY, tx + 3.0, a.y + 2.0, FAINT, &format!("THR {threshold:.1} dB"));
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

/// `Spec::paint`：井里的传输曲线、色块、GR 条与读数，标题带右端的 IN / OUT 小表。
///
/// 旋钮的名字由 [`LABELS`] 画在旋钮上方，数值由框架用强调色画在旋钮下面。
fn paint(c: &mut Canvas, _area: Rect, v: &[i32], levels: Levels) {
    let w = WELL;
    let threshold = v[THRESHOLD] as f32 / 10.0;
    let ratio = v[RATIO] as f32 / 10.0;
    let ceiling = v[CEILING] as f32 / 10.0;
    // 井顶一行小字：这一块按什么在最大化。
    let head = format!("THRESH {threshold:.1} dB · RATIO {ratio:.1}:1 · CEILING {ceiling:.1} dB");
    c.text(TINY, w.x + 9.0, w.y + 5.0, FAINT, &head);
    // 曲线与 GR 条。
    curve(c, w, threshold, ratio);
    let gr = if levels.gr.is_finite() { levels.gr.clamp(0.0, GR_FULL) } else { 0.0 };
    gr_bar(c, GR_BAR, gr);
    c.text_center(TINY, Rect::new(GR_BAR.x - 8.0, GR_BAR.y - 11.0, GR_BAR.w + 16.0, 9.0), FAINT, "GR");
    // 井左下角的读数。
    let read = format!("GR {gr:.1} dB · IN {:.1} dBFS · OUT {:.1} dBFS", levels.input, levels.output);
    c.text(TINY, w.x + 9.0, w.bottom() - 14.0, INK, &read);
    // 标题带右边的小表。
    head_meters(c, levels);
}

pub struct DsMaximizerKind;

impl Kind for DsMaximizerKind {
    const SPEC: &'static Spec = SPEC;
    const CLAP_ID: &'static str = "org.openstudio.ds-maximizer";
    const CLAP_DESCRIPTION: &'static str = "DS Studio's master maximizer";
    const CLAP_FEATURES: &'static [ClapFeature] = &[
        ClapFeature::AudioEffect,
        ClapFeature::Compressor,
        ClapFeature::Limiter,
        ClapFeature::Mastering,
    ];
    const VST3_CLASS_ID: [u8; 16] = *b"DSMaximizer00000";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] = &[
        Vst3SubCategory::Fx,
        Vst3SubCategory::Dynamics,
        Vst3SubCategory::Mastering,
    ];
}

pub type DsMaximizer = SmallFx<DsMaximizerKind>;

#[cfg(not(feature = "linked"))]
nih_export_clap!(DsMaximizer);
#[cfg(not(feature = "linked"))]
nih_export_vst3!(DsMaximizer);
os_plugkit::linked_clap_entry!(DsMaximizer);
