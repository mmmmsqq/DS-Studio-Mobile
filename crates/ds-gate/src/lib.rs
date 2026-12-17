//! DS Gate：DS Studio Mobile 的噪声门。DSP 内联在本 crate 的 [`dsp`]，不碰 `ds-dsp`。
//!
//! `hold` 不改进 [`dsp::Gate`]：它在 [`GateSound::process`] 里实现——信号高过阈值时记下保持时间，
//! 掉到阈值以下后这段时间内把传给 DSP 的阈值压到最低，门就会继续开着，等保持时间用完再正常关。
//!
//! 外观照 EPSM「DS LEVEL」分类里的 *Choongtai Gate*（截图 `电平/Screenshot_…12-31-38-678`）与同一族的
//! *Choongtai Latch*（`…12-31-40-220`）：近黑炭灰面板、琥珀强调色、顶上一套标题带，下面一块近黑的
//! 近黑曲线井——井里画门的传输曲线（阈值以下是井底的一条平线，阈值以上回到 1:1），井右上角一颗
//! 门开关指示点，最底下一块「GATE」组板放五个旋钮。参数 id / 范围 / 默认值都没动。
//!
//! `Sound` 每块把增益衰减与输入 / 输出峰值写进 `Shared::meters`，编辑器的 `paint` 每帧读出来画。

mod dsp;

use std::sync::Arc;

use ds_kit::{Card, Control, Kind, Levels, Mark, Meters, Setting, SmallFx, Sound, Spec, SILENT};
use nih_plug::prelude::*;
use os_ui::{Canvas, Color, Font, Rect};

/// 参数下标：前四个保持原来的顺序（保存状态按顺序读），`hold` 追加在最后。
const THRESHOLD: usize = 0;
const ATTACK: usize = 1;
const RELEASE: usize = 2;
const MIX: usize = 3;
const HOLD: usize = 4;

/// 五个设置：阈值（存 0.1 dB，即 -600..0 表示 -60.0..0.0 dB）、启动（毫秒）、
/// 释放（毫秒）、干湿比（%）、保持（毫秒）。
const SETTINGS: [Setting; 5] = [
    Setting { id: "threshold", name: "Threshold", range: (-600, 0), start: -300, magnet: Some(0) },
    Setting { id: "attack", name: "Attack", range: (1, 200), start: 10, magnet: None },
    Setting { id: "release", name: "Release", range: (10, 2000), start: 200, magnet: None },
    Setting { id: "mix", name: "Mix", range: (0, 100), start: 100, magnet: Some(100) },
    Setting { id: "hold", name: "Hold", range: (0, 500), start: 50, magnet: None },
];

/// 面板 480×300：标题带 0..24、预设条 28..54、曲线井 58..152、旋钮组板 166..292。
const SIZE: (u32, u32) = (480, 300);

/// 两张卡：顶部预设条（预设按钮画在它顶部）与底下的「GATE」旋钮组板。
const CARDS: [Card; 2] = [
    Card { x0: 8.0, x1: 472.0, y0: 28.0, y1: 54.0, heading: "" },
    Card { x0: 8.0, x1: 472.0, y0: 166.0, y1: 292.0, heading: "GATE" },
];

/// 五个旋钮排成一行：Threshold / Attack / Release / Hold / Mix。
const CONTROLS: [Control; 5] = [
    Control::Knob { id: "threshold", cx: 60.0, cy: 224.0, r: 20.0, caption: "", bipolar: false },
    Control::Knob { id: "attack", cx: 150.0, cy: 224.0, r: 20.0, caption: "", bipolar: false },
    Control::Knob { id: "release", cx: 240.0, cy: 224.0, r: 20.0, caption: "", bipolar: false },
    Control::Knob { id: "hold", cx: 330.0, cy: 224.0, r: 20.0, caption: "", bipolar: false },
    Control::Knob { id: "mix", cx: 420.0, cy: 224.0, r: 20.0, caption: "", bipolar: false },
];

/// 旋钮名字（旋钮的 caption 留空，好让框架把数值画在旋钮下面）。
const LABELS: [(f32, f32, &'static str); 5] = [
    (60.0, 194.0, "THRESHOLD"),
    (150.0, 194.0, "ATTACK"),
    (240.0, 194.0, "RELEASE"),
    (330.0, 194.0, "HOLD"),
    (420.0, 194.0, "MIX"),
];

/// 曲线井：整块面板宽的近黑井，画门的传输曲线与开关状态。
const WELL: Rect = Rect::new(8.0, 58.0, 464.0, 94.0);

/// 井里的坐标范围（dB）：横轴与纵轴都是 -60..0。
const FULL: f32 = 60.0;

/// 门状态指示点的位置与半径（井的右上角）。
const LED: (f32, f32, f32) = (452.0, 74.0, 4.0);

/// 门算「开着」的 GR 上限（dB）：刚关上时增益还在滑，留一点余量。
const OPEN_GR: f32 = 1.0;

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
/// 强调色：琥珀（旋钮弧线、数值、曲线、「门开着」的指示点）。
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

/// 五个工厂预设：名字 + 五个整数，顺序同 [`SETTINGS`]（threshold, attack, release, mix, hold）。
const PRESETS: &[(&str, &[i32])] = &[
    ("Default", &[-300, 10, 200, 100, 50]),
    ("Vocal", &[-400, 5, 150, 100, 100]),
    ("Drums", &[-240, 1, 100, 100, 10]),
    ("Hiss", &[-500, 20, 400, 100, 200]),
    ("Hard", &[-200, 1, 50, 100, 0]),
];

pub const SPEC: &Spec = &Spec {
    name: "DS Gate",
    word: "GATE",
    about: "DS Studio's noise gate",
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

/// 存进去的整数和给人看的文字的换算。
fn text(setting: usize, v: i32) -> String {
    match setting {
        THRESHOLD => format!("{:.1}dB", v as f32 / 10.0),
        ATTACK => format!("{v}ms"),
        RELEASE => format!("{v}ms"),
        MIX => format!("{v}%"),
        HOLD => format!("{v}ms"),
        _ => format!("{v}"),
    }
}

/// `text` 的逆：认 dB / ms / % 后缀（大小写都认），也认不带后缀的纯数字，最后夹回范围。
fn parse(setting: usize, s: &str) -> Option<i32> {
    let t = s.trim();
    // 把尾巴上的单位字母和百分号一起去掉，剩下的当数字
    let t = t.trim_end_matches(|c: char| c.is_ascii_alphabetic() || c == '%').trim();
    let f: f32 = t.parse().ok()?;
    // 只有阈值是 0.1 dB 一格，其余按原值存
    let scaled = if setting == THRESHOLD { f * 10.0 } else { f };
    let (lo, hi) = SETTINGS[setting].range;
    Some((scaled.round() as i32).clamp(lo, hi))
}

/// dB 换线性增益（判断本块峰值用）。
fn db_to_gain(db: f64) -> f64 {
    10f64.powf(db / 20.0)
}

/// 左右声道的峰值，换成 dBFS（静音用 [`SILENT`] 兜底）。
fn peak_db(left: &[f32], right: &[f32]) -> f32 {
    let peak = left.iter().chain(right.iter()).fold(0.0f32, |m, &s| m.max(s.abs()));
    if peak > 0.0 { (20.0 * peak.log10()).max(SILENT) } else { SILENT }
}

/// 这一块的增益衰减（dB，正数）：输入峰值减去门后的峰值，夹到表满刻度（0..60）。
fn reduction_db(input: f32, gated: f32) -> f32 {
    (input - gated).clamp(0.0, FULL)
}

/// hold 的检测粒度：每 32 个样点看一次峰值，保持时间的误差不超过 1 ms。
const HOLD_CHUNK: usize = 32;

struct GateSound {
    dsp: dsp::Gate,
    v: [i32; 5],
    /// 采样率，用来把 hold 的毫秒换成样点。
    rate: f64,
    /// 保持还剩多少样点：大于 0 时把阈值压到最低，让门继续开着。
    hold_left: f64,
    /// 音频线程写电平的通道（`SmallFx::initialize` 交进来）。
    meters: Option<Arc<Meters>>,
}

impl Sound for GateSound {
    fn set(&mut self, v: &[i32]) {
        for (i, slot) in self.v.iter_mut().enumerate() {
            if let Some(x) = v.get(i) {
                *slot = *x;
            }
        }
    }

    fn set_sample_rate(&mut self, rate: u32) {
        self.rate = (rate as f64).max(1.0);
        self.dsp.set_sample_rate(rate as f64);
    }

    fn reset(&mut self) {
        self.dsp.reset();
        self.hold_left = 0.0;
    }

    fn set_meters(&mut self, meters: Arc<Meters>) {
        self.meters = Some(meters);
    }

    fn process(&mut self, left: &mut [f32], right: &mut [f32]) {
        let v = self.v;
        let n = left.len().min(right.len());
        let input = peak_db(&left[..n], &right[..n]);
        let threshold_db = v[THRESHOLD] as f64 / 10.0;
        let threshold = db_to_gain(threshold_db.clamp(-60.0, 0.0));
        // 每小块重新看峰值：hold 只在最后一个高过阈值的小块之后才开始计时
        let hold_samples = v[HOLD] as f64 * 0.001 * self.rate;
        let mut start = 0;
        while start < n {
            let end = (start + HOLD_CHUNK).min(n);
            let peak = left[start..end]
                .iter()
                .chain(right[start..end].iter())
                .fold(0.0f64, |m, &x| m.max((x as f64).abs()));
            if peak > threshold {
                // 信号还在阈值以上：从这一刻起重新计 hold
                self.hold_left = hold_samples;
            }
            // hold 还没用完：把阈值压到最低（DSP 内部的下限 -60 dB），门就不会关
            let effective = if self.hold_left > 0.0 { -60.0 } else { threshold_db };
            self.dsp.process(
                &mut left[start..end],
                &mut right[start..end],
                effective,
                v[ATTACK] as f64,      // 本来就是毫秒
                v[RELEASE] as f64,     // 本来就是毫秒
                v[MIX] as f64 / 100.0, // % 换成 0..1
            );
            if peak <= threshold {
                // 这一小块全在阈值以下：保持时间被消耗掉一小块
                self.hold_left = (self.hold_left - (end - start) as f64).max(0.0);
            }
            start = end;
        }
        if let Some(meters) = &self.meters {
            let gated = peak_db(&left[..n], &right[..n]);
            meters.set(reduction_db(input, gated), input, gated);
        }
    }
}

fn sound(rate: u32, v: &[i32]) -> Box<dyn Sound> {
    let mut s = GateSound { dsp: dsp::Gate::default(), v: [0; 5], rate: 48_000.0, hold_left: 0.0, meters: None };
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
    c.text(TITLE, 18.0, 5.0, ACCENT, "GATE");
    let tw = c.text_width(TITLE, "GATE");
    c.text(SUB, (18.0 + tw + 8.0).round(), 9.0, FAINT, "DYNAMICS · NOISE GATE");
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

/// 井里留给曲线的那块：左右上各留一点，底下留出读数那一行。
fn plot(w: Rect) -> Rect {
    Rect::new(w.x + 14.0, w.y + 20.0, w.w - 28.0, w.h - 46.0)
}

/// 门在 dB 坐标（-60..0）里的一对坐标 → 井里的像素。
fn point(w: Rect, xin: f32, yout: f32) -> (f32, f32) {
    let a = plot(w);
    (
        a.x + (xin + FULL) / FULL * a.w,
        a.bottom() - (yout + FULL) / FULL * a.h,
    )
}

/// 门的传输曲线：阈值以下压在井底的一条平线上（门关着），阈值以上回到 1:1。
///
/// 和 *Choongtai Latch* 截图里那条带直角折线的曲线是一个画法：阈值处一段竖直的跳变。
fn curve(c: &mut Canvas, w: Rect, threshold: f32) {
    let a = plot(w);
    if a.w < 4.0 || a.h < 4.0 {
        return;
    }
    // 1:1 参考线（淡灰）。
    c.line(a.x, a.bottom(), a.right(), a.y, 1.0, GRID);
    let floor_db = -FULL;
    let p0 = point(w, floor_db, floor_db);
    let p1 = point(w, threshold, floor_db);
    let p2 = point(w, threshold, threshold);
    let p3 = point(w, 0.0, 0.0);
    c.polyline(&[p0, p1, p2, p3], 1.6, ACCENT);
    // 阈值处一道竖线，旁边写阈值。
    let tx = p2.0.round();
    c.fill_rect(Rect::new(tx, a.y, 1.0, a.h), Color::rgb(0x3A3A3A));
    c.text(TINY, tx + 3.0, a.y + 2.0, FAINT, &format!("THR {threshold:.1} dB"));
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

/// `Spec::paint`：井里的门曲线、阈值标记、开关指示点与读数，标题带右端的 IN / OUT 小表。
///
/// 门开着（这一块几乎没衰减、而且有信号）时指示点是琥珀色；关着或没信号时是暗灰。
fn paint(c: &mut Canvas, _area: Rect, v: &[i32], levels: Levels) {
    let w = WELL;
    let threshold = v[THRESHOLD] as f32 / 10.0;
    // 井顶一行小字：门的时间常数。
    let head = format!("ATTACK {} ms · HOLD {} ms · RELEASE {} ms", v[ATTACK], v[HOLD], v[RELEASE]);
    c.text(TINY, w.x + 9.0, w.y + 5.0, FAINT, &head);
    // 曲线与阈值。
    curve(c, w, threshold);
    // 开关指示点：有信号、而且这一块几乎没被衰减 = 门开着。
    let gr = if levels.gr.is_finite() { levels.gr.clamp(0.0, FULL) } else { 0.0 };
    let open = levels.input.is_finite() && levels.input > SILENT + 1.0 && gr < OPEN_GR;
    let (cx, cy, r) = LED;
    c.fill_circle(cx, cy, r, if open { ACCENT } else { TRACK });
    let label = if open { "OPEN" } else { "SHUT" };
    c.text_right(TINY, cx - r - 4.0, cy - 5.0, if open { ACCENT } else { DIM }, label);
    // 井左下角的读数。
    let read = format!("GR {gr:.1} dB · IN {:.1} dBFS · OUT {:.1} dBFS", levels.input, levels.output);
    c.text(TINY, w.x + 9.0, w.bottom() - 14.0, INK, &read);
    // 标题带右边的小表。
    head_meters(c, levels);
}

pub struct DsGateKind;

impl Kind for DsGateKind {
    const SPEC: &'static Spec = SPEC;
    const CLAP_ID: &'static str = "org.openstudio.ds-gate";
    const CLAP_DESCRIPTION: &'static str = "DS Studio's noise gate";
    const CLAP_FEATURES: &'static [ClapFeature] = &[ClapFeature::AudioEffect, ClapFeature::Gate];
    const VST3_CLASS_ID: [u8; 16] = *b"DSStudioGate0000";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] = &[Vst3SubCategory::Fx, Vst3SubCategory::Dynamics];
}

pub type DsGate = SmallFx<DsGateKind>;

#[cfg(not(feature = "linked"))]
nih_export_clap!(DsGate);
#[cfg(not(feature = "linked"))]
nih_export_vst3!(DsGate);
os_plugkit::linked_clap_entry!(DsGate);
