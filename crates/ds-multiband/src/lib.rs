//! DS Multiband：DS Studio Mobile 的三段压缩器（对齐 Fruity Multiband Compressor）。
//!
//! 信号链：Linkwitz-Riley 分频（低/中、中/高两个分频点）→ 每段压缩（阈值 / 比率 / 起音 / 释音）+ 增益 →
//! 相加 → 与干声按 Mix 混合。三段各一套压缩状态，压缩是峰值包络跟随 + 软拐点（超过阈值按比率压）。
//!
//! 外观照 EPSM「DS LEVEL」分类里的 *Choongtai Multiband Compressor*：近黑炭灰面板、琥珀强调色、顶上一套
//! 标题带，下面一整块近黑曲线井——井里画三个频段拼出来的频率响应（每段一条水平增益线，分频点处竖直
//! 连起来），顶部 Low/Mid、Mid/High 两个分频点与 Mix 三个旋钮，最底下一排 LOW / MID / HIGH 三张组板，
//! 每张五个旋钮（阈值 / 比率 / 增益 / 起音 / 释音）。
//!
//! `Spec::backdrop` 画面板与标题带，`Spec::paint` 画井里的曲线与文字；参数 id / 范围 / 默认值见 [`SETTINGS`]。

mod dsp;

use std::sync::Arc;

use ds_kit::{Card, Control, Kind, Levels, Mark, Meters, Setting, SmallFx, Sound, Spec, SILENT};
use nih_plug::prelude::*;
use os_ui::{Canvas, Color, Font, Rect};

/// 参数下标：三段各五（阈值 / 比率 / 增益 / 起音 / 释音），再加两个分频点与 Mix。
const LOW_TH: usize = 0;
const LOW_RATIO: usize = 1;
const LOW_GAIN: usize = 2;
const LOW_ATK: usize = 3;
const LOW_REL: usize = 4;
const MID_TH: usize = 5;
const MID_RATIO: usize = 6;
const MID_GAIN: usize = 7;
const MID_ATK: usize = 8;
const MID_REL: usize = 9;
const HIGH_TH: usize = 10;
const HIGH_RATIO: usize = 11;
const HIGH_GAIN: usize = 12;
const HIGH_ATK: usize = 13;
const HIGH_REL: usize = 14;
const SPLIT_LOW: usize = 15;
const SPLIT_HIGH: usize = 16;
const MIX: usize = 17;

/// 十八个设置：三段各五个压缩参数 + 两个分频点 + 干湿比。阈值 / 比率 / 增益 / 起音按 0.1 一格存。
const SETTINGS: [Setting; 18] = [
    Setting { id: "low_th", name: "Thresh", range: (-600, 0), start: 0, magnet: Some(0) },
    Setting { id: "low_ratio", name: "Ratio", range: (10, 200), start: 20, magnet: Some(10) },
    Setting { id: "low_gain", name: "Gain", range: (-240, 240), start: 0, magnet: Some(0) },
    Setting { id: "low_atk", name: "Attack", range: (1, 1000), start: 100, magnet: None },
    Setting { id: "low_rel", name: "Release", range: (10, 2000), start: 500, magnet: None },
    Setting { id: "mid_th", name: "Thresh", range: (-600, 0), start: 0, magnet: Some(0) },
    Setting { id: "mid_ratio", name: "Ratio", range: (10, 200), start: 20, magnet: Some(10) },
    Setting { id: "mid_gain", name: "Gain", range: (-240, 240), start: 0, magnet: Some(0) },
    Setting { id: "mid_atk", name: "Attack", range: (1, 1000), start: 100, magnet: None },
    Setting { id: "mid_rel", name: "Release", range: (10, 2000), start: 500, magnet: None },
    Setting { id: "high_th", name: "Thresh", range: (-600, 0), start: 0, magnet: Some(0) },
    Setting { id: "high_ratio", name: "Ratio", range: (10, 200), start: 20, magnet: Some(10) },
    Setting { id: "high_gain", name: "Gain", range: (-240, 240), start: 0, magnet: Some(0) },
    Setting { id: "high_atk", name: "Attack", range: (1, 1000), start: 100, magnet: None },
    Setting { id: "high_rel", name: "Release", range: (10, 2000), start: 500, magnet: None },
    Setting { id: "split_low", name: "Low/Mid", range: (300, 3000), start: 500, magnet: None },
    Setting { id: "split_high", name: "Mid/High", range: (900, 9000), start: 1500, magnet: None },
    Setting { id: "mix", name: "Mix", range: (0, 100), start: 100, magnet: Some(100) },
];

/// 面板 480×420：标题带 0..24、预设条 28..54、频响井 58..128、顶部三个旋钮 cy=150、三张段板 168..412。
const SIZE: (u32, u32) = (480, 420);

/// 四张卡：顶部预设条，底下 LOW / MID / HIGH 三张组板。
const CARDS: [Card; 4] = [
    Card { x0: 8.0, x1: 472.0, y0: 28.0, y1: 54.0, heading: "" },
    Card { x0: 8.0, x1: 160.0, y0: 168.0, y1: 412.0, heading: "LOW" },
    Card { x0: 168.0, x1: 320.0, y0: 168.0, y1: 412.0, heading: "MID" },
    Card { x0: 328.0, x1: 472.0, y0: 168.0, y1: 412.0, heading: "HIGH" },
];

/// 每张段板的五个旋钮：竖排，cy 从 200 起每 48 一个。
const BAND_CY: [f32; 5] = [200.0, 248.0, 296.0, 344.0, 392.0];
const BAND_X: [f32; 3] = [84.0, 244.0, 400.0];
const KNOB_R: f32 = 14.0;

/// 顶部三个旋钮：Low/Mid、Mid/High、Mix。
const TOP_Y: f32 = 150.0;
const TOP_R: f32 = 13.0;

/// 十八个控件：三张段板各五个旋钮 + 顶部三个旋钮。
const CONTROLS: [Control; 18] = [
    // LOW
    Control::Knob { id: "low_th", cx: BAND_X[0], cy: BAND_CY[0], r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "low_ratio", cx: BAND_X[0], cy: BAND_CY[1], r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "low_gain", cx: BAND_X[0], cy: BAND_CY[2], r: KNOB_R, caption: "", bipolar: true },
    Control::Knob { id: "low_atk", cx: BAND_X[0], cy: BAND_CY[3], r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "low_rel", cx: BAND_X[0], cy: BAND_CY[4], r: KNOB_R, caption: "", bipolar: false },
    // MID
    Control::Knob { id: "mid_th", cx: BAND_X[1], cy: BAND_CY[0], r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "mid_ratio", cx: BAND_X[1], cy: BAND_CY[1], r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "mid_gain", cx: BAND_X[1], cy: BAND_CY[2], r: KNOB_R, caption: "", bipolar: true },
    Control::Knob { id: "mid_atk", cx: BAND_X[1], cy: BAND_CY[3], r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "mid_rel", cx: BAND_X[1], cy: BAND_CY[4], r: KNOB_R, caption: "", bipolar: false },
    // HIGH
    Control::Knob { id: "high_th", cx: BAND_X[2], cy: BAND_CY[0], r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "high_ratio", cx: BAND_X[2], cy: BAND_CY[1], r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "high_gain", cx: BAND_X[2], cy: BAND_CY[2], r: KNOB_R, caption: "", bipolar: true },
    Control::Knob { id: "high_atk", cx: BAND_X[2], cy: BAND_CY[3], r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "high_rel", cx: BAND_X[2], cy: BAND_CY[4], r: KNOB_R, caption: "", bipolar: false },
    // 顶部
    Control::Knob { id: "split_low", cx: 84.0, cy: TOP_Y, r: TOP_R, caption: "", bipolar: false },
    Control::Knob { id: "split_high", cx: 240.0, cy: TOP_Y, r: TOP_R, caption: "", bipolar: false },
    Control::Knob { id: "mix", cx: 400.0, cy: TOP_Y, r: TOP_R, caption: "", bipolar: false },
];

/// 旋钮名字（caption 留空，让框架把实时数值画在旋钮下面）。段板里的名字用简写，段名在卡片 heading 上。
const LABELS: [(f32, f32, &'static str); 18] = [
    (BAND_X[0], BAND_CY[0] - KNOB_R - 11.0, "THRESH"),
    (BAND_X[0], BAND_CY[1] - KNOB_R - 11.0, "RATIO"),
    (BAND_X[0], BAND_CY[2] - KNOB_R - 11.0, "GAIN"),
    (BAND_X[0], BAND_CY[3] - KNOB_R - 11.0, "ATTACK"),
    (BAND_X[0], BAND_CY[4] - KNOB_R - 11.0, "RELEASE"),
    (BAND_X[1], BAND_CY[0] - KNOB_R - 11.0, "THRESH"),
    (BAND_X[1], BAND_CY[1] - KNOB_R - 11.0, "RATIO"),
    (BAND_X[1], BAND_CY[2] - KNOB_R - 11.0, "GAIN"),
    (BAND_X[1], BAND_CY[3] - KNOB_R - 11.0, "ATTACK"),
    (BAND_X[1], BAND_CY[4] - KNOB_R - 11.0, "RELEASE"),
    (BAND_X[2], BAND_CY[0] - KNOB_R - 11.0, "THRESH"),
    (BAND_X[2], BAND_CY[1] - KNOB_R - 11.0, "RATIO"),
    (BAND_X[2], BAND_CY[2] - KNOB_R - 11.0, "GAIN"),
    (BAND_X[2], BAND_CY[3] - KNOB_R - 11.0, "ATTACK"),
    (BAND_X[2], BAND_CY[4] - KNOB_R - 11.0, "RELEASE"),
    (84.0, TOP_Y - TOP_R - 11.0, "LOW/MID"),
    (240.0, TOP_Y - TOP_R - 11.0, "MID/HIGH"),
    (400.0, TOP_Y - TOP_R - 11.0, "MIX"),
];

/// 频响井：整块面板宽的近黑井，画三个频段拼出来的频率响应。
const WELL: Rect = Rect::new(8.0, 58.0, 464.0, 70.0);

/// 频响井的横轴范围（Hz）与纵轴的满刻度（dB）。
const F_LOW: f32 = 20.0;
const F_HIGH: f32 = 20_000.0;
const FULL: f32 = 24.0;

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
/// 频响井的底、边框与网格。
const WELL_BG: Color = Color::rgb(0x101010);
const WELL_LINE: Color = Color::rgb(0x2C2C2C);
const GRID: Color = Color::rgb(0x242424);
/// 强调色：琥珀（旋钮弧线、数值、频响曲线）。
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

/// 三个工厂预设：名字 + 十八个整数，顺序同 [`SETTINGS`]。
const PRESETS: &[(&str, &[i32])] = &[
    ("Default", &[0, 20, 0, 100, 500, 0, 20, 0, 100, 500, 0, 20, 0, 100, 500, 500, 1500, 100]),
    ("Bass", &[-200, 40, 40, 100, 800, -100, 20, 0, 100, 500, -100, 20, -20, 100, 500, 400, 1200, 100]),
    ("Air", &[-100, 20, -20, 100, 500, 0, 20, 0, 100, 500, -200, 40, 40, 100, 800, 800, 2400, 100]),
];

pub const SPEC: &Spec = &Spec {
    name: "DS Multiband",
    word: "MULTIBAND",
    about: "DS Studio's three-band compressor",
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
    mark: Mark { x: 472.0, y: 414.0, anchor: 1.0, stacked: false },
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

/// 该下标是不是「阈值 / 比率 / 增益 / 起音」那种按 0.1 一格存的参数。
fn tenths(setting: usize) -> bool {
    matches!(
        setting,
        LOW_TH | LOW_RATIO | LOW_GAIN | LOW_ATK
            | MID_TH | MID_RATIO | MID_GAIN | MID_ATK
            | HIGH_TH | HIGH_RATIO | HIGH_GAIN | HIGH_ATK
    )
}

fn text(setting: usize, v: i32) -> String {
    match setting {
        LOW_TH | MID_TH | HIGH_TH => format!("{:.1}dB", v as f32 / 10.0),
        LOW_RATIO | MID_RATIO | HIGH_RATIO => format!("{:.1}:1", v as f32 / 10.0),
        LOW_GAIN | MID_GAIN | HIGH_GAIN => format!("{:+.1}dB", v as f32 / 10.0),
        LOW_ATK | MID_ATK | HIGH_ATK => format!("{:.1}ms", v as f32 / 10.0),
        LOW_REL | MID_REL | HIGH_REL => format!("{v}ms"),
        SPLIT_LOW | SPLIT_HIGH => format!("{v}Hz"),
        MIX => format!("{v}%"),
        _ => format!("{v}"),
    }
}

/// 只留数字、小数点和正负号，其余（"dB"、"Hz"、"%"、"ms"、":1"）都丢掉。
fn number(s: &str) -> Option<f32> {
    let t: String =
        s.chars().filter(|c| c.is_ascii_digit() || *c == '.' || *c == '-' || *c == '+').collect();
    t.parse().ok()
}

fn parse(setting: usize, s: &str) -> Option<i32> {
    let f = number(s)?;
    let scaled = if tenths(setting) { f * 10.0 } else { f };
    let (lo, hi) = SETTINGS[setting].range;
    Some((scaled.round() as i32).clamp(lo, hi))
}

/// 左右声道的峰值，换成 dBFS（静音用 [`SILENT`] 兜底）。
fn peak_db(left: &[f32], right: &[f32]) -> f32 {
    let peak = left.iter().chain(right.iter()).fold(0.0f32, |m, &s| m.max(s.abs()));
    if peak > 0.0 { (20.0 * peak.log10()).max(SILENT) } else { SILENT }
}

/// 某一段的压缩参数（从存着的整数里取）。
fn band_params(v: &[i32], base: usize) -> dsp::BandParams {
    dsp::BandParams {
        threshold_db: v[base] as f64 / 10.0,
        ratio: v[base + 1] as f64 / 10.0,
        gain_db: v[base + 2] as f64 / 10.0,
        attack_ms: v[base + 3] as f64 / 10.0,
        release_ms: v[base + 4] as f64,
    }
}

struct MultibandSound {
    dsp: dsp::Multiband,
    v: [i32; 18],
    meters: Option<Arc<Meters>>,
}

impl MultibandSound {
    fn push(&mut self) {
        let v = self.v;
        let p = [band_params(&v, LOW_TH), band_params(&v, MID_TH), band_params(&v, HIGH_TH)];
        self.dsp.set(p, v[SPLIT_LOW] as f64, v[SPLIT_HIGH] as f64, v[MIX] as f64 / 100.0);
    }
}

impl Sound for MultibandSound {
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
        let input = peak_db(left, right);
        self.push();
        self.dsp.process(left, right);
        if let Some(meters) = &self.meters {
            meters.set(0.0, input, peak_db(left, right));
        }
    }
}

fn sound(rate: u32, v: &[i32]) -> Box<dyn Sound> {
    let mut s = MultibandSound { dsp: dsp::Multiband::new(rate as f64), v: [0; 18], meters: None };
    s.set_sample_rate(rate);
    s.v = std::array::from_fn(|i| SETTINGS[i].start);
    s.set(v);
    s.push();
    Box::new(s)
}

/// `Spec::backdrop`：整块面板的近黑炭灰渐变 + 顶上一条标题带 + 频响井的底与网格。
fn backdrop(c: &mut Canvas, r: Rect) {
    c.fill_rect_gradient(r, PANEL_TOP, PANEL_BOTTOM, 0.0);
    c.fill_rect(Rect::new(0.0, 0.0, r.w, HEAD_H), HEAD);
    c.fill_rect(Rect::new(0.0, HEAD_H - 1.0, r.w, 1.0), HEAD_LINE);
    c.fill_rrect(Rect::new(10.0, 7.0, 3.0, 10.0), 1.5, ACCENT);
    c.text(TITLE, 18.0, 5.0, ACCENT, "MULTIBAND");
    let tw = c.text_width(TITLE, "MULTIBAND");
    c.text(SUB, (18.0 + tw + 8.0).round(), 9.0, FAINT, "THREE-BAND COMPRESSOR");
    well(c, WELL);
}

/// 一块近黑的频响井：圆角底、一像素边、八竖四横的网格。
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

/// 井里留给曲线的那块。
fn plot(w: Rect) -> Rect {
    Rect::new(w.x + 14.0, w.y + 18.0, w.w - 28.0, w.h - 34.0)
}

/// 三个频段拼出来的频率响应：横轴 20 Hz..20 kHz 对数，纵轴 -24..+24 dB。
fn response(c: &mut Canvas, w: Rect, split_low: f32, split_high: f32, gains: [f32; 3]) {
    let a = plot(w);
    if a.w < 4.0 || a.h < 4.0 {
        return;
    }
    let mid = a.bottom() - a.h / 2.0;
    c.fill_rect(Rect::new(a.x, mid.round(), a.w, 1.0), GRID);
    let ln = (F_HIGH / F_LOW).ln();
    let x_at = |f: f32| a.x + (f.clamp(F_LOW, F_HIGH) / F_LOW).ln() / ln * a.w;
    let y_at = |db: f32| mid - (db / FULL).clamp(-1.0, 1.0) * (a.h / 2.0 - 4.0);
    let (x1, x2) = (x_at(split_low), x_at(split_high));
    let (y0, y1, y2) = (y_at(gains[0]), y_at(gains[1]), y_at(gains[2]));
    for (x, f) in [(x1, split_low), (x2, split_high)] {
        let xr = x.round();
        c.fill_rect(Rect::new(xr, a.y, 1.0, a.h), Color::rgb(0x333333));
        c.text(TINY, xr + 3.0, a.y + 2.0, FAINT, &format!("{f:.0} Hz"));
    }
    let pts = [(a.x, y0), (x1, y0), (x1, y1), (x2, y1), (x2, y2), (a.right(), y2)];
    c.polyline(&pts, 1.8, ACCENT);
    c.text(TINY, a.x + 5.0, (y0 - 11.0).max(a.y + 2.0).round(), FAINT, "LOW");
    c.text(TINY, (x1 + 5.0).round(), (y1 - 11.0).max(a.y + 2.0).round(), FAINT, "MID");
    c.text_right(TINY, a.right() - 5.0, (y2 - 11.0).max(a.y + 2.0).round(), FAINT, "HIGH");
}

/// 标题带右端的 IN / OUT 小电平。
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

/// `Spec::paint`：井里的三段频响曲线、分频标记与读数，标题带右端的小表。
fn paint(c: &mut Canvas, _area: Rect, v: &[i32], levels: Levels) {
    let w = WELL;
    let gains = [v[LOW_GAIN] as f32 / 10.0, v[MID_GAIN] as f32 / 10.0, v[HIGH_GAIN] as f32 / 10.0];
    let split_low = v[SPLIT_LOW] as f32;
    let split_high = v[SPLIT_HIGH] as f32;
    let head = format!("SPLIT {split_low:.0} Hz → {split_high:.0} Hz");
    c.text(TINY, w.x + 9.0, w.y + 5.0, FAINT, &head);
    response(c, w, split_low, split_high, gains);
    let read = format!("LOW {:+.1} dB · MID {:+.1} dB · HIGH {:+.1} dB", gains[0], gains[1], gains[2]);
    c.text(TINY, w.x + 9.0, w.bottom() - 14.0, INK, &read);
    head_meters(c, levels);
}

pub struct DsMultibandKind;

impl Kind for DsMultibandKind {
    const SPEC: &'static Spec = SPEC;
    const CLAP_ID: &'static str = "org.openstudio.ds-multiband";
    const CLAP_DESCRIPTION: &'static str = "DS Studio's three-band compressor";
    const CLAP_FEATURES: &'static [ClapFeature] = &[ClapFeature::AudioEffect, ClapFeature::Compressor];
    const VST3_CLASS_ID: [u8; 16] = *b"DSStudioMultibnd";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] = &[Vst3SubCategory::Fx, Vst3SubCategory::Dynamics];
}

pub type DsMultiband = SmallFx<DsMultibandKind>;

#[cfg(not(feature = "linked"))]
nih_export_clap!(DsMultiband);
#[cfg(not(feature = "linked"))]
nih_export_vst3!(DsMultiband);
os_plugkit::linked_clap_entry!(DsMultiband);
