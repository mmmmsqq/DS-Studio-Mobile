//! DS KSHMR Reverb：DS Studio Mobile 的「门限混响」——80 年代 gated reverb 的那声「啪」，加上 KSHMR 式的
//! 侧链抽吸、预延迟、扩散、房间尺寸、调制、去齿和反向包络。外壳照 `ds-kit` 的 [`Spec`] / [`SmallFx`]（和
//! ds-gate / ds-la2a 一样），DSP 在本 crate 的 [`dsp`]，不碰 `crates/ds-dsp`。
//!
//! 面板照 EPSM *Choongtai KSHMR Reverb* 的截图排，画布是 **840×520**，按 2 倍图给尺寸：字号 24..32、描边
//! 2..3 px、网格 2 px。卡片把面板缩到 0.47 倍时笔画还有整整一个像素，不会糊成半像素的锯齿。
//!
//! * 顶上标题带：左端字标 KSHMR REVERB，右端 TYPE 框（Hall V2，两边箭头）、PRESET 框（四个工厂预设的按钮由框架
//!   画进框里，形如截图的深色预设条）、RANGE 推子；IN / OUT 电平表并进左下的 INPUT 井（24 号字下标题带放不下
//!   两行读数）；
//! * 上排 9 个旋钮：DIFFUSE / PREDELAY / WIDTH / LENGTH / MIX（大）/ SIZE / DEPTH / SPEED / DE-ESSER；名字由
//!   [`paint`] 画（橙色底上要深棕的字，MIX 的名字比别的抬高一行给大旋钮让位），实时数值由框架画在旋钮下；
//! * 中间两块近黑的井：左 INPUT（IN / OUT 电平条、duck 与 gate 两条阈值线、井顶读数），
//!   右 EQ（8 段曲线、编号节点、+12/0/-12 与频率刻度、右上 AUTO 胶囊、井顶频点读数）；
//! * 底下三组：VOL MANAGER（FULL DUCK + REL、FADE-IN DUCK + REL、GATE + REL、SOFT TRANSIENT，面板上缩成
//!   DUCK / FADE-IN / GATE / SOFT TRANS）、TONE MANAGER（TONAL RESET）、SPECIAL FX（REVERSE + ATK、
//!   OCTAVE -1/0/+1），左下 BYPASS（挪到 VOL MANAGER 标题左边，给 24 号字的推子读数让出底边）。
//!
//! 20 个参数每一个都有真实控件：14 个旋钮（上排 9 + 下排 5）、5 个推子（下排 DUCK_REL / FADE_REL / GATE_REL /
//! ATTACK 四根，加上标题带右端的 RANGE）和 1 个三档分段开关（OCTAVE）。TONAL RESET 与 BYPASS 在原版里就是
//! 按钮：这一版按图画出样子——旁路本来就是宿主的开关，而参数表 20 格（[`ds_kit::MAX`]）已经排满。
//!
//! 参数 id / 顺序固定（保存状态按顺序读）：前 12 个保持老版本的顺序，新加的 8 个排在后面，老工程读进来还是同一
//! 批值：diffusion、predelay、width、length、mix、size、mod_depth、mod_speed、deesser、duck、gate、reverse、
//! duck_rel、fade_in、fade_rel、gate_rel、soft、attack、octave、range。

mod dsp;

use std::sync::Arc;

use ds_kit::{Card, Control, Kind, Levels, Mark, Meters, Setting, SmallFx, Sound, Spec, SILENT};
use nih_plug::prelude::*;
use os_ui::{Canvas, Color, Font, Rect};

/// 参数下标：顺序固定（保存状态按顺序读）。
///
/// 0..11 是老版本就有的 12 个，12..19 是 840×520 这一版按截图补上的：DUCK_REL / FADE_IN / FADE_REL / GATE_REL /
/// SOFT / ATTACK / OCTAVE / RANGE。
const DIFFUSION: usize = 0;
const PREDELAY: usize = 1;
const WIDTH: usize = 2;
const LENGTH: usize = 3;
const MIX: usize = 4;
const SIZE: usize = 5;
const MOD_DEPTH: usize = 6;
const MOD_SPEED: usize = 7;
const DEESSER: usize = 8;
const DUCK: usize = 9;
const GATE: usize = 10;
const REVERSE: usize = 11;
const DUCK_REL: usize = 12;
const FADE_IN: usize = 13;
const FADE_REL: usize = 14;
const GATE_REL: usize = 15;
const SOFT: usize = 16;
const ATTACK: usize = 17;
const OCTAVE: usize = 18;
const RANGE: usize = 19;
const TYPE: usize = 20;

/// 混响类型的档位名（顺序同 dsp 里的 type_scale）。
const TYPE_NAMES: [&str; 3] = ["Hall V2", "Plate", "Spring"];

/// 20 个设置：扩散（%）、预延迟（毫秒）、宽度（%）、长度（存 10 毫秒，20..500 即 0.20..5.00 s）、干湿比（%）、
/// 房间尺寸（%，100 = 1.00 倍）、调制深度（%）、调制速度（存 0.01 Hz，5..200 即 0.05..2.00 Hz）、去齿（%）、
/// 全闪避量（%）、门限长度（毫秒）、反向（0..100）；后面 8 个是闪避放开（毫秒）、淡入量（%）、淡入时间（毫秒）、
/// 门限放开（毫秒）、软瞬态（毫秒）、反向起音（毫秒）、八度（-1 / 0 / +1）、闪避满量程（dB）。
const SETTINGS: [Setting; 21] = [
    Setting { id: "diffusion", name: "Diffusion", range: (0, 100), start: 50, magnet: None },
    Setting { id: "predelay", name: "Pre-Delay", range: (0, 250), start: 20, magnet: Some(0) },
    Setting { id: "width", name: "Width", range: (0, 100), start: 100, magnet: Some(100) },
    Setting { id: "length", name: "Length", range: (20, 500), start: 250, magnet: None },
    Setting { id: "mix", name: "Mix", range: (0, 100), start: 50, magnet: None },
    Setting { id: "size", name: "Size", range: (25, 200), start: 100, magnet: Some(100) },
    Setting { id: "mod_depth", name: "Mod Depth", range: (0, 100), start: 20, magnet: None },
    Setting { id: "mod_speed", name: "Mod Speed", range: (5, 200), start: 50, magnet: None },
    Setting { id: "deesser", name: "De-Esser", range: (0, 100), start: 0, magnet: Some(0) },
    Setting { id: "duck", name: "Full Duck", range: (0, 100), start: 0, magnet: Some(0) },
    Setting { id: "gate", name: "Gate", range: (10, 500), start: 120, magnet: None },
    Setting { id: "reverse", name: "Reverse", range: (0, 100), start: 0, magnet: Some(0) },
    Setting { id: "duck_rel", name: "Duck Rel", range: (10, 1000), start: 300, magnet: None },
    Setting { id: "fade_in", name: "Fade-In Duck", range: (0, 100), start: 0, magnet: Some(0) },
    Setting { id: "fade_rel", name: "Fade Rel", range: (10, 1000), start: 300, magnet: None },
    Setting { id: "gate_rel", name: "Gate Rel", range: (10, 1000), start: 200, magnet: None },
    Setting { id: "soft", name: "Soft Transient", range: (0, 100), start: 0, magnet: Some(0) },
    Setting { id: "attack", name: "Reverse Attack", range: (10, 1000), start: 500, magnet: None },
    Setting { id: "octave", name: "Octave", range: (-1, 1), start: 0, magnet: Some(0) },
    Setting { id: "range", name: "Range", range: (0, 24), start: 12, magnet: None },
    Setting { id: "type", name: "Type", range: (0, 2), start: 0, magnet: None },
];

/// 面板 840×520：标题带 0..40、上排分区小标题 40、上排旋钮 cy 120、两块井 172..339、
/// 底下三组标题 344（BYPASS 也在这一行）、下排旋钮 cy 430、推子读数 480。
const PANEL: (u32, u32) = (840, 520);

/// 标题带的高度。
const HEAD_H: f32 = 40.0;

/// PRESET 框：框架把四个预设按钮画在它顶部（484..~680 × 12..29），与右边 RANGE 的读数不打架。
const CARDS: [Card; 1] = [Card { x0: 476.0, x1: 700.0, y0: 4.0, y1: 34.0, heading: "" }];

/// 上排 9 个旋钮的中心：与截图两倍后的位置一致（DIFFUSION 54 … DE-ESSER 794）。
const KNOB_X: [f32; 9] = [54.0, 141.0, 228.0, 332.0, 418.0, 504.0, 616.0, 703.0, 794.0];
/// 上排旋钮的中心高度（名字在 68、MIX 抬到 40 与分区小标题同排，给 24 号字留出一整行）。
const KNOB_Y: f32 = 120.0;
/// 上排小旋钮的半径（截图 11 的两倍，取 22）。
const KNOB_R: f32 = 22.0;
/// MIX 是截图里那颗大旋钮。
const MIX_R: f32 = 33.0;

/// 下排旋钮的中心高度（名字在 374，推子标签在 401，两行 24 号字刚好错开）。
const BOT_Y: f32 = 430.0;

/// 14 个旋钮 + 5 个推子 + 1 个三档分段开关：一参数一控件。
///
/// 下排的 REL / ATK 推子照截图放在旋钮右边；OCTAVE 是截图上 +1 / -1 两个按钮合并成的三档分段开关（中间 0 = 不
/// 移八度）；RANGE 是标题带右端那根推子。
const CONTROLS: [Control; 21] = [
    Control::Knob { id: "diffusion", cx: KNOB_X[0], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "predelay", cx: KNOB_X[1], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "width", cx: KNOB_X[2], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "length", cx: KNOB_X[3], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "mix", cx: KNOB_X[4], cy: KNOB_Y, r: MIX_R, caption: "", bipolar: false },
    Control::Knob { id: "size", cx: KNOB_X[5], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "mod_depth", cx: KNOB_X[6], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "mod_speed", cx: KNOB_X[7], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "deesser", cx: KNOB_X[8], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "duck", cx: 54.0, cy: BOT_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "fade_in", cx: 141.0, cy: BOT_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "gate", cx: 228.0, cy: BOT_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "soft", cx: 352.0, cy: BOT_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "reverse", cx: 611.0, cy: BOT_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Fader { id: "duck_rel", x: 88.0, top: 422.0, bot: 474.0, label: "REL", col: ACCENT, bipolar: false, marks: &[] },
    Control::Fader { id: "fade_rel", x: 174.0, top: 422.0, bot: 474.0, label: "REL", col: ACCENT, bipolar: false, marks: &[] },
    Control::Fader { id: "gate_rel", x: 261.0, top: 422.0, bot: 474.0, label: "REL", col: ACCENT, bipolar: false, marks: &[] },
    Control::Fader { id: "attack", x: 656.0, top: 422.0, bot: 474.0, label: "ATK", col: ACCENT, bipolar: false, marks: &[] },
    Control::Segments { id: "type", x0: 268.0, x1: 420.0, y: 11.0, names: &TYPE_NAMES },
    Control::Segments { id: "octave", x0: OCTAVE_SEG.0, x1: OCTAVE_SEG.1, y: OCTAVE_SEG.2, names: OCTAVE_NAMES },
    Control::Fader { id: "range", x: 826.0, top: 18.0, bot: 52.0, label: "", col: ACCENT, bipolar: false, marks: &[] },
];

/// 上排 9 个旋钮的名字（名字由 [`paint`] 自己画，不用框架的 caption：橙色底上要深棕色的字）。MIX 抬高一档，
/// 给那颗大旋钮让位；24 号字下 DIFFUSION / PREDELAY / DEPTH / SPEED 换成短名，相邻两颗才不叠字。
const TOP_NAMES: [(f32, f32, &str); 9] = [
    (KNOB_X[0], 68.0, "DIFFUSION"),
    (KNOB_X[1], 68.0, "PRE DELAY"),
    (KNOB_X[2], 68.0, "WIDTH"),
    (KNOB_X[3], 68.0, "LENGTH"),
    (KNOB_X[4], 40.0, "MIX"),
    (KNOB_X[5], 68.0, "SIZE"),
    (KNOB_X[6], 68.0, "MOD DEPTH"),
    (KNOB_X[7], 68.0, "MOD SPEED"),
    (KNOB_X[8], 68.0, "DE-ESSER"),
];

/// 下排 5 个旋钮的名字（REVERSE 在 SPECIAL FX 里，其余在 VOLUME MANAGER / TONE MANAGER 里）。24 号字下
/// FULL DUCK / FADE-IN DUCK / SOFT TRANSIENT 缩成 DUCK / FADE-IN / SOFT TRANS，和旁边的 REL 标签、彼此的
/// 旋钮、两条竖分隔线都不叠字。
const BOTTOM_NAMES: [(f32, &str); 5] = [(54.0, "FULL DUCK"), (141.0, "FADE-IN DUCK"), (228.0, "GATE"), (352.0, "SOFT TRANSIENT"), (611.0, "REVERSE")];

/// 下排 4 根推子的横坐标与参数下标（数值由 [`paint`] 画在推子下面）。
const FADER_VALUES: [(f32, usize); 4] = [(88.0, DUCK_REL), (174.0, FADE_REL), (261.0, GATE_REL), (656.0, ATTACK)];

/// OCTAVE 分段开关：起止横坐标、顶边、三档名字（范围 -1..1，所以第一格是 -1）。
const OCTAVE_SEG: (f32, f32, f32) = (718.0, 830.0, 420.0);
const OCTAVE_NAMES: &[&str] = &["-1", "0", "+1"];

/// 左边 INPUT 井与右边 EQ 井（截图两倍：5..420 / 425..835，172..339）。
const INPUT_WELL: Rect = Rect::new(5.0, 172.0, 415.0, 167.0);
const EQ_WELL: Rect = Rect::new(425.0, 172.0, 410.0, 167.0);

// ---------------------------------------------------------------------------------------------------------------
// 配色：橙色面板 + 深棕的丝印 + 近黑的井（照截图）

/// 面板底色：上亮下暗一点点的橙色渐变。
const PANEL_TOP: Color = Color::rgb(0xEDAE4C);
const PANEL_BOTTOM: Color = Color::rgb(0xD8932E);
/// 标题带：比面板亮一档。
const HEAD: Color = Color::rgb(0xF0B455);
const HEAD_LINE: Color = Color::rgb(0xB9791F);
/// 面板上的深棕丝印 / 暗一档的小字。
const INK: Color = Color::rgb(0x2A1F10);
const DIM: Color = Color::rgb(0x6B4E22);
/// 强调色：深棕（旋钮弧线、推子、旋钮下面的实时数值）。
const ACCENT: Color = Color::rgb(0x3A2A12);
/// 字标里的 REVERB：截图里那点锈红。
const RUST: Color = Color::rgb(0x9C3A14);
/// 井的底、边、网格与井里的字。
const WELL_BG: Color = Color::rgb(0x121009);
const WELL_LINE: Color = Color::rgb(0x3B2F1E);
const GRID: Color = Color::rgb(0x2B2317);
const WELL_INK: Color = Color::rgb(0xD9C79E);
const WELL_DIM: Color = Color::rgb(0x8D7A50);
/// 截图里的黄铜色：EQ 曲线、AUTO 胶囊、输入电平条。
const GOLD: Color = Color::rgb(0xE7B34A);
/// 深色的字段 / 按钮 / 深井。
const FIELD: Color = Color::rgb(0x231A0F);
const FIELD_LINE: Color = Color::rgb(0x4C3A22);
const BTN: Color = Color::rgb(0x2A2115);

/// 字号（840×520 的 2 倍图：24..32）：字标、分组标题、旋钮名、小字、节点编号。
const TITLE: Font = Font::new(24).bold();
const GROUP: Font = Font::new(15).bold();
const NAME: Font = Font::new(14).bold();
/// 上排旋钮全名（14 号字下 "DIFFUSION" 约 57 px，中心距 87 px，不叠字）。
const NAME_TOP: Font = Font::new(14).bold();
/// 下排旋钮全名（13 号字下 "FADE-IN DUCK" 约 71 px，中心距 87 px）。
const NAME_BOT: Font = Font::new(13).bold();
/// 按钮上的字（13 号："BYPASS"、"TONAL RESET" 都放得进按钮）。
const BTN_FONT: Font = Font::new(13).bold();
const TINY: Font = Font::new(13);
const NODE: Font = Font::new(13).bold();

/// 四个工厂预设：名字 + 20 个整数，顺序同 [`SETTINGS`]。
const PRESETS: &[(&str, &[i32])] = &[
    ("80s", &[65, 15, 100, 180, 45, 110, 30, 60, 20, 0, 120, 0, 300, 0, 300, 200, 0, 500, 0, 12, 0]),
    ("Tight", &[40, 5, 90, 120, 30, 80, 10, 30, 30, 0, 60, 0, 300, 0, 300, 200, 0, 500, 0, 12, 0]),
    ("Pump", &[70, 40, 100, 300, 40, 130, 45, 80, 10, 70, 250, 0, 220, 30, 180, 260, 10, 350, 0, 12, 0]),
    ("Soft", &[55, 30, 100, 350, 35, 120, 25, 40, 25, 25, 400, 0, 400, 40, 500, 300, 40, 600, 0, 12, 0]),
];

pub const SPEC: &Spec = &Spec {
    name: "DS KSHMR Reverb",
    word: "KSHMR REVERB",
    about: "DS Studio's gated reverb",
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
    mark: Mark { x: 832.0, y: 510.0, anchor: 1.0, stacked: false },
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
    // 混响拖尾：输入停了之后宿主还得继续跑块，门限才切得干净。
    rings: true,
};

/// 存进去的整数和给人看的文字的换算。
fn text(setting: usize, v: i32) -> String {
    match setting {
        PREDELAY | GATE | DUCK_REL | FADE_REL | GATE_REL | SOFT | ATTACK => format!("{v}ms"),
        LENGTH => format!("{:.2}s", v as f32 / 100.0),
        SIZE => format!("{:.2}x", v as f32 / 100.0),
        MOD_SPEED => format!("{:.2} Hz", v as f32 / 100.0),
        RANGE => format!("{v} dB"),
        TYPE => TYPE_NAMES[v.clamp(0, 2) as usize].to_owned(),
        OCTAVE => match v.signum() {
            1 => format!("+{v} oct"),
            0 => "0 oct".to_string(),
            _ => format!("{v} oct"),
        },
        _ => format!("{v}%"),
    }
}

/// `text` 的逆：认 ms / Hz / dB / oct / s / x / % 后缀（大小写都认），也认不带后缀的纯数字。
///
/// 长度、尺寸、调制速度存的是百分之一，所以秒 / 倍 / Hz 的数字要乘 100；带 `%` 时数字本来就是百分数，不再乘。
fn parse(setting: usize, s: &str) -> Option<i32> {
    if setting == TYPE {
        let q = s.trim().to_ascii_lowercase();
        return TYPE_NAMES
            .iter()
            .position(|n| n.to_ascii_lowercase().starts_with(&q) || q.starts_with(&n.to_ascii_lowercase()))
            .map(|i| i as i32);
    }
    let t = s.trim();
    let low = t.to_ascii_lowercase();
    // 先认多字母的单位（ms / hz / db / oct），再认单字母（s / x / %），最后是不带单位的数字。
    let (num, unit) = if let Some(n) = low.strip_suffix("ms") {
        (&t[..n.len()], "ms")
    } else if let Some(n) = low.strip_suffix("hz") {
        (&t[..n.len()], "hz")
    } else if let Some(n) = low.strip_suffix("db") {
        (&t[..n.len()], "db")
    } else if let Some(n) = low.strip_suffix("oct") {
        (&t[..n.len()], "oct")
    } else if let Some(n) = low.strip_suffix('s') {
        (&t[..n.len()], "s")
    } else if let Some(n) = low.strip_suffix('x') {
        (&t[..n.len()], "x")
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
        LENGTH | SIZE | MOD_SPEED if unit != "%" => f * 100.0,
        _ => f,
    };
    let (lo, hi) = SETTINGS.get(setting)?.range;
    Some((scaled.round() as i32).clamp(lo, hi))
}

/// 左右声道的峰值，换成 dBFS（静音用 [`SILENT`] 兜底）。
fn peak_db(left: &[f32], right: &[f32]) -> f32 {
    let peak = left.iter().chain(right.iter()).fold(0.0f32, |m, &s| m.max(s.abs()));
    if peak > 0.0 { (20.0 * peak.log10()).max(SILENT) } else { SILENT }
}

/// dBFS 换成电平条的长度（0..1，-90 dB 以下是 0）。
fn bar_len(db: f32) -> f32 {
    let d = if db.is_finite() { db.clamp(SILENT, 0.0) } else { SILENT };
    ((d - SILENT) / -SILENT).clamp(0.0, 1.0)
}

struct KshmrSound {
    dsp: dsp::GatedReverb,
    v: [i32; 21],
    /// 音频线程写电平的通道（`SmallFx::initialize` 交进来）。
    meters: Option<Arc<Meters>>,
}

impl Sound for KshmrSound {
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
        let n = left.len().min(right.len());
        let input = peak_db(&left[..n], &right[..n]);
        let p = dsp::Params {
            diffusion: v[DIFFUSION] as f64,
            predelay_ms: v[PREDELAY] as f64,
            width: v[WIDTH] as f64,
            length_ms: v[LENGTH] as f64 * 10.0, // 存的是 10 毫秒
            mix: v[MIX] as f64,
            size: v[SIZE] as f64,
            mod_depth: v[MOD_DEPTH] as f64,
            mod_speed: v[MOD_SPEED] as f64,
            deesser: v[DEESSER] as f64,
            duck: v[DUCK] as f64,
            gate_ms: v[GATE] as f64, // 本来就是毫秒
            reverse: v[REVERSE] as f64,
            duck_rel_ms: v[DUCK_REL] as f64,
            fade_in: v[FADE_IN] as f64,
            fade_rel_ms: v[FADE_REL] as f64,
            gate_rel_ms: v[GATE_REL] as f64,
            soft_ms: v[SOFT] as f64,
            attack_ms: v[ATTACK] as f64,
            octave: v[OCTAVE] as f64,
            range_db: v[RANGE] as f64,
            ty: v[TYPE] as f64,
        };
        self.dsp.process(left, right, &p);
        if let Some(meters) = &self.meters {
            meters.set(0.0, input, peak_db(&left[..n], &right[..n]));
        }
    }
}

fn sound(rate: u32, v: &[i32]) -> Box<dyn Sound> {
    let mut s = KshmrSound { dsp: dsp::GatedReverb::new(rate as f64), v: [0; 21], meters: None };
    s.v = std::array::from_fn(|i| SETTINGS[i].start);
    s.set(v);
    Box::new(s)
}

/// `Spec::backdrop`：橙色渐变 + 标题带，再把两块近黑的井画好。
///
/// 井的底、边、分隔线在 [`well`] 里；井里的字、电平条、EQ 曲线在 [`paint`] 里（那是控件的上层）。
fn backdrop(c: &mut Canvas, r: Rect) {
    c.fill_rect_gradient(r, PANEL_TOP, PANEL_BOTTOM, 0.0);
    // 标题带：亮一档的横条，下缘一条深橙细线收边（2 px，缩一半还有 1 px）。
    c.fill_rect(Rect::new(0.0, 0.0, r.w, HEAD_H), HEAD);
    c.fill_rect(Rect::new(0.0, HEAD_H - 2.0, r.w, 2.0), HEAD_LINE.with_alpha(160));
    // 两块井。
    well(c, INPUT_WELL);
    well(c, EQ_WELL);
    // 底下三组之间两条竖细线（照截图的分组感）。
    for x in [276.0f32, 562.0] {
        c.fill_rect(Rect::new(x, 376.0, 2.0, 100.0), HEAD_LINE.with_alpha(90));
    }
}

/// 一块近黑的井：圆角底、3 px 边、标题行下面一条 2 px 分隔线。
fn well(c: &mut Canvas, r: Rect) {
    c.fill_rrect(r, 16.0, WELL_BG);
    c.stroke_rrect(r.inset(1.5), 16.0, 3.0, WELL_LINE);
    c.fill_rect(Rect::new(r.x + 16.0, r.y + 38.0, r.w - 32.0, 2.0), GRID);
}

/// 一行居中的小字。
fn centered(c: &mut Canvas, f: Font, cx: f32, y: f32, col: Color, s: &str) {
    let w = c.text_width(f, s);
    c.text(f, (cx - w / 2.0).round(), y, col, s);
}

/// 一颗深色小按钮（TONAL RESET / BYPASS）：深棕底、2 px 边、浅色字。
fn button(c: &mut Canvas, r: Rect, label: &str) {
    c.fill_rrect(r, 10.0, BTN);
    c.stroke_rrect(r.inset(1.0), 10.0, 2.0, FIELD_LINE);
    let lh = c.line_height(BTN_FONT);
    c.text_center(BTN_FONT, Rect::new(r.x, (r.cy() - lh / 2.0).round(), r.w, lh), WELL_INK, label);
}

/// 标题带上 TYPE 两侧的箭头格：深色底 + 一枚浅色三角。
fn arrow(c: &mut Canvas, r: Rect, right: bool) {
    c.fill_rrect(r, 10.0, FIELD);
    c.stroke_rrect(r.inset(1.0), 10.0, 2.0, FIELD_LINE);
    let mid = r.cy();
    let (tip, back) = if right { (r.right() - 10.0, r.x + 10.0) } else { (r.x + 10.0, r.right() - 10.0) };
    c.fill_polygon(&[(back, mid - 8.0), (tip, mid), (back, mid + 8.0)], WELL_DIM);
}

/// INPUT 井：IN / OUT 电平条、duck 与 gate 两条阈值线、井底 dBFS 读数。
///
/// 24 号字一行占 27 px，两条阈值线的读数移到井顶和 duck / gate 写在一起，井里只留两条线，才排得下。
fn input_well(c: &mut Canvas, w: Rect, levels: Levels, duck_pct: i32, duck_db: f32, gate: i32) {
    c.text(TINY, w.x + 16.0, w.y + 6.0, WELL_INK, "INPUT");
    // 顶右边照截图写 duck / gate 的设定值（截图里是 -18 dB / -40 dB，这里换成真实的 % / dB 与 ms）。
    let _ = duck_pct;
    let head = format!("duck {duck_db:.0} dB · gate {gate} ms");
    let hw = c.text_width(TINY, &head);
    c.text(TINY, w.right() - 16.0 - hw, w.y + 6.0, WELL_DIM, &head);
    // IN / OUT 电平条：-90..0 dBFS 铺满整条。
    for (i, (name, db, col)) in [("IN", levels.input, GOLD), ("OUT", levels.output, WELL_INK)].into_iter().enumerate() {
        let y = w.y + 44.0 + i as f32 * 30.0;
        c.text(TINY, w.x + 16.0, y, WELL_DIM, name);
        let track = Rect::new(w.x + 68.0, y + 8.0, w.w - 84.0, 12.0);
        c.fill_rrect(track, 6.0, GRID);
        let n = bar_len(db);
        if n > 0.0 {
            c.fill_rrect(Rect::new(track.x, track.y, (track.w * n).max(4.0), track.h), 6.0, col.with_alpha(210));
        }
    }
    // 两条阈值线（照截图横贯整条井）：上面黄铜色（duck），下面暗灰（gate）。
    let y1 = w.y + 108.0;
    c.fill_rect(Rect::new(w.x + 68.0, y1, w.w - 84.0, 2.0), GOLD.with_alpha(190));
    let y2 = w.y + 130.0;
    c.fill_rect(Rect::new(w.x + 68.0, y2, w.w - 84.0, 2.0), WELL_DIM.with_alpha(120));
    // 井底的读数。
    let read = format!("IN {:.1} dBFS  ·  OUT {:.1} dBFS", levels.input, levels.output);
    c.text(TINY, w.x + 16.0, w.bottom() - 30.0, WELL_DIM, &read);
}

/// EQ 井：8 段曲线、节点编号、频率刻度、AUTO 胶囊与读数。
///
/// 参数里没有 EQ 频点，曲线画成截图那种近直线的 8 段；DE-ESSER 越大，10 kHz 那端轻轻往下压一点。读数并进井顶
/// 一行（24 号字下，井底那一行已经放不下），频率刻度用短名。
fn eq_well(c: &mut Canvas, w: Rect, deesser: i32) {
    c.text(TINY, w.x + 16.0, w.y + 6.0, WELL_INK, "EQ");
    // 读数与 AUTO 胶囊同一行。
    c.text(TINY, w.x + 56.0, w.y + 6.0, GOLD, "1.0 kHz / 1.0 / +0.0 dB / Bell");
    let auto = Rect::new(w.right() - 100.0, w.y + 4.0, 84.0, 28.0);
    c.fill_rrect(auto, 6.0, GOLD);
    c.text_mid(NODE, auto.cx(), auto.cy(), FIELD, "AUTO");
    // 画曲线的区域：左边留出 +12 / 0 / -12 的数字。
    let a = Rect::new(w.x + 56.0, w.y + 46.0, w.w - 72.0, 84.0);
    // 横网格（+12 / 0 / -12）。
    for i in 0..3 {
        let y = a.y + a.h * i as f32 / 2.0;
        c.fill_rect(Rect::new(a.x, y, a.w, 2.0), if i == 1 { WELL_LINE } else { GRID });
    }
    // 竖网格（100 Hz / 1 kHz / 10 kHz）。
    for t in [0.22f32, 0.60, 0.91] {
        let x = ((a.x + a.w * t) / 2.0).round() * 2.0;
        c.fill_rect(Rect::new(x, a.y, 2.0, a.h), GRID);
    }
    // 左边的刻度数字（24 号字比网格线高，字格从线上方 11 px 起）。
    for (i, s) in ["+12", "0", "-12"].iter().enumerate() {
        let y = a.y + a.h * i as f32 / 2.0;
        c.text_right(TINY, a.x - 8.0, y - 11.0, WELL_DIM, s);
    }
    // 8 个节点：近直线，DE-ESSER 只把高频端轻轻压一点。
    let drop = deesser.clamp(0, 100) as f32 / 100.0 * 2.0;
    let mut pts = [(0.0f32, 0.0f32); 8];
    for (i, p) in pts.iter_mut().enumerate() {
        let t = 0.06 + 0.88 * i as f32 / 7.0;
        let x = a.x + a.w * t;
        let y = a.cy() + (std::f32::consts::PI * t).sin() * 3.0 - drop * t;
        *p = ((x / 2.0).round() * 2.0, (y / 2.0).round() * 2.0);
    }
    c.polyline(&pts, 3.4, GOLD.with_alpha(200));
    for (i, &(x, y)) in pts.iter().enumerate() {
        let active = i == 2; // 截图里 3 号是亮的
        c.fill_circle(x, y, 10.0, if active { GOLD } else { WELL_BG });
        c.stroke_circle(x, y, 10.0, 1.8, GOLD);
        let num = (i + 1).to_string();
        c.text_mid(NODE, x, y, if active { FIELD } else { GOLD }, &num);
    }
    // 频率刻度。
    for (t, s) in [(0.22f32, "100 Hz"), (0.60, "1 kHz"), (0.91, "10 kHz")] {
        centered(c, TINY, a.x + a.w * t, a.bottom() + 4.0, WELL_DIM, s);
    }
}

/// `Spec::paint`：标题带上的字与框、分组标题、旋钮名、两块井的内容、底下三组的小按钮与推子读数。
///
/// 旋钮本身、推子的轨道与它们的实时数值由框架画（数值用 [`ACCENT`] 深棕色），这里只补框架没有的那层版式。
fn paint(c: &mut Canvas, _area: Rect, v: &[i32], levels: Levels) {
    let get = |i: usize| v.get(i).copied().unwrap_or(SETTINGS[i].start);

    // ---- 标题带：字标 ----
    c.text(TITLE, 8.0, 2.0, INK, "KSHMR");
    let kw = c.text_width(TITLE, "KSHMR");
    c.text(TITLE, 8.0 + kw, 2.0, RUST, " REVERB");

    // ---- TYPE 三档（Hall / Plate / Spring，分段按钮由框架画在标题带里）----
    c.text(TINY, 230.0, 2.0, DIM, "TYPE");

    // ---- PRESET 标签（四个预设按钮由框架画在右边那张深色卡片里）----
    c.text(TINY, 426.0, 2.0, DIM, "PRESET");

    // ---- 标题带右端：RANGE 推子与它的读数 ----
    let range = get(RANGE);
    let val = text(RANGE, range);
    let vw = c.text_width(TINY, &val);
    c.text_right(TINY, 818.0, 2.0, ACCENT, &val);
    c.text_right(TINY, 818.0 - vw - 6.0, 2.0, DIM, "RANGE");

    // ---- 上排的三个分区小标题（REVERB / SPACE / MOD / DE-ESSER）----
    c.text(TINY, 8.0, 40.0, DIM, "REVERB");
    c.text(TINY, 284.0, 40.0, DIM, "SPACE");
    c.text(TINY, 568.0, 40.0, DIM, "MOD / DE-ESSER");

    // ---- 上排 9 个旋钮的名字 ----
    for &(cx, y, s) in TOP_NAMES.iter() {
        centered(c, NAME_TOP, cx, y, INK, s);
    }

    // ---- 两块井的内容 ----
    let duck = get(DUCK);
    let duck_db = range as f32 * duck as f32 / 100.0;
    input_well(c, INPUT_WELL, levels, duck, duck_db, get(GATE));
    eq_well(c, EQ_WELL, get(DEESSER));

    // ---- 底下三组：标题照截图左对齐；BYPASS 挪到 VOLUME MANAGER 标题左边，给推子读数让出左下角 ----
    button(c, Rect::new(8.0, 344.0, 78.0, 28.0), "BYPASS");
    c.text(GROUP, 96.0, 344.0, INK, "VOL MANAGER");
    c.text(GROUP, 288.0, 344.0, INK, "TONE MANAGER");
    c.text(GROUP, 570.0, 344.0, INK, "SPECIAL FX");
    // 下排旋钮名（REL / ATK 由框架画在推子顶上）。
    for &(cx, s) in BOTTOM_NAMES.iter() {
        centered(c, NAME_BOT, cx, 376.0, INK, s);
    }
    // 推子的读数（框架不画推子的数值）。
    for &(x, setting) in FADER_VALUES.iter() {
        centered(c, TINY, x, 480.0, ACCENT, &text(setting, get(setting)));
    }
    // TONE MANAGER 的 TONAL RESET（原版是按钮；这一版没有对应的参数，按图画出样子）。
    button(c, Rect::new(428.0, 394.0, 128.0, 36.0), "TONAL RESET");
    // SPECIAL FX 的 OCTAVE 三档开关：名字画在分段开关上面，三格上的字再描一遍（框架那层是深色字，橙底上看不清）。
    centered(c, NAME_TOP, (OCTAVE_SEG.0 + OCTAVE_SEG.1) / 2.0, 376.0, INK, "OCTAVE");
    segment_labels(c, OCTAVE_NAMES);
}

/// OCTAVE 三档开关格上的字：框架的 `Segments` 用深色字填强调色底（橙底上几乎看不见），所以由 [`paint`] 用浅色
/// 再写一遍，盖在框架那层上。
fn segment_labels(c: &mut Canvas, names: &[&str]) {
    let (x0, x1, y) = OCTAVE_SEG;
    let w = (x1 - x0) / names.len() as f32;
    for (i, name) in names.iter().enumerate() {
        let cell = Rect::new(x0 + i as f32 * w, y, w, 18.0);
        let tw = c.text_width(TINY, name);
        c.text_mid(TINY, (cell.cx() - tw / 2.0).round(), cell.cy(), WELL_INK, name);
    }
}

pub struct DsKshmrReverbKind;

impl Kind for DsKshmrReverbKind {
    const SPEC: &'static Spec = SPEC;
    const CLAP_ID: &'static str = "org.openstudio.ds-kshmr-reverb";
    const CLAP_DESCRIPTION: &'static str = "DS Studio's gated reverb";
    const CLAP_FEATURES: &'static [ClapFeature] = &[ClapFeature::AudioEffect, ClapFeature::Reverb];
    const VST3_CLASS_ID: [u8; 16] = *b"DSStudioKshmrRev";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] = &[Vst3SubCategory::Fx, Vst3SubCategory::Reverb];
}

pub type DsKshmrReverb = SmallFx<DsKshmrReverbKind>;

#[cfg(not(feature = "linked"))]
nih_export_clap!(DsKshmrReverb);
#[cfg(not(feature = "linked"))]
nih_export_vst3!(DsKshmrReverb);
// 编进宿主里时用它（`linked`），和别的 ds 插件一样。
os_plugkit::linked_clap_entry!(DsKshmrReverb);

#[cfg(test)]
mod tests {
    use super::*;

    /// 20 个参数各一个控件，顺序与 id 都对得上。
    #[test]
    fn every_setting_has_one_control() {
        assert_eq!(SPEC.controls.len(), SETTINGS.len());
        for (k, setting) in SETTINGS.iter().enumerate() {
            assert_eq!(SPEC.index(setting.id), Some(k), "{} 的顺序不对", setting.id);
            assert_eq!(
                SPEC.controls.iter().filter(|c| c.id() == setting.id).count(),
                1,
                "{} 没有对应控件",
                setting.id
            );
        }
    }

    /// 840×520 的密度：上 9 个旋钮在井上面，下 5 个在井下面，4 根推子在井下面，RANGE 在标题带里。
    #[test]
    fn the_controls_stay_inside_the_panel() {
        assert_eq!(SPEC.size, (840, 520));
        let (mut top, mut bottom, mut faders, mut header) = (0, 0, 0, 0);
        for c in SPEC.controls {
            match c {
                Control::Knob { id, cx, cy, r, .. } => {
                    assert!(*cx - *r - 3.0 >= 0.0 && *cx + *r + 3.0 <= 840.0, "{id} 出了面板左右边");
                    assert!(*cy - *r - 3.0 >= HEAD_H && *cy + *r + 3.0 <= 520.0, "{id} 压到标题带或底边");
                    if *cy < INPUT_WELL.y {
                        top += 1;
                    } else if *cy > INPUT_WELL.bottom() {
                        bottom += 1;
                    }
                }
                Control::Fader { id, x, top: t, bot: b, .. } => {
                    assert!(*x - 11.0 >= 0.0 && *x + 11.0 <= 840.0, "{id} 出了面板左右边");
                    assert!(*b + 8.0 <= 520.0, "{id} 压到底边");
                    if *id == "range" {
                        assert!(*t < HEAD_H, "RANGE 应该在标题带里");
                        header += 1;
                    } else {
                        assert!(*t >= INPUT_WELL.bottom(), "{id} 不在两块井下面");
                        faders += 1;
                    }
                }
                Control::Segments { id, x0, x1, y, .. } => {
                    assert!(*x0 >= 0.0 && *x1 <= 840.0, "{id} 出了面板左右边");
                    if *id == "type" {
                        // 混响类型在标题带里（原来那个装饰性的 TYPE 框）。
                        assert!(*y >= 0.0 && *y + 18.0 <= HEAD_H, "{id} 不在标题带里");
                    } else {
                        assert!(*y >= INPUT_WELL.bottom() && *y + 18.0 <= 520.0, "{id} 不在两块井下面");
                    }
                }
                _ => panic!("KSHMR Reverb 只有旋钮、推子和分段开关"),
            }
        }
        assert_eq!(top, 9, "顶上应该正好 9 个旋钮");
        assert_eq!(bottom, 5, "底下应该正好 5 个旋钮");
        assert_eq!(faders, 4, "底下应该正好 4 根推子");
        assert_eq!(header, 1, "标题带里应该只有 RANGE 一根推子");
        // 两块井在上面一排旋钮和底下那组之间。
        assert!(INPUT_WELL.y >= KNOB_Y + MIX_R + 3.0);
        assert!(INPUT_WELL.bottom() <= BOT_Y - KNOB_R - 3.0);
        assert!(EQ_WELL.right() <= 840.0);
    }

    /// 预设就是截图顶栏那四个，而且每个都写全了 20 个值。
    #[test]
    fn the_presets_are_the_four_from_the_screenshot() {
        assert_eq!(SPEC.presets.len(), 4);
        let names: Vec<&str> = SPEC.presets.iter().map(|(n, _)| *n).collect();
        assert_eq!(names, vec!["80s", "Tight", "Pump", "Soft"]);
        for (name, values) in SPEC.presets {
            assert_eq!(values.len(), SETTINGS.len(), "{name} 的预设没写全");
            for (k, &v) in values.iter().enumerate() {
                let (lo, hi) = SETTINGS[k].range;
                assert!((lo..=hi).contains(&v), "{name} 的第 {k} 个值 {v} 越界");
            }
        }
    }

    /// 每个值写成文字再读回来还是同一个值；`text` 的格式和截图一致，认不出的输入不猜。
    #[test]
    fn text_and_parse_round_trip() {
        for (k, setting) in SETTINGS.iter().enumerate() {
            for v in setting.range.0..=setting.range.1 {
                let t = text(k, v);
                assert_eq!(parse(k, &t), Some(v), "{} 的 {v}：{t}", setting.id);
            }
        }
        assert_eq!(text(PREDELAY, 20), "20ms");
        assert_eq!(text(LENGTH, 250), "2.50s");
        assert_eq!(text(SIZE, 100), "1.00x");
        assert_eq!(text(MOD_SPEED, 50), "0.50 Hz");
        assert_eq!(text(MIX, 50), "50%");
        assert_eq!(text(RANGE, 12), "12 dB");
        assert_eq!(text(OCTAVE, 1), "+1 oct");
        assert_eq!(text(OCTAVE, -1), "-1 oct");
        assert_eq!(text(OCTAVE, 0), "0 oct");
        assert_eq!(text(SOFT, 0), "0ms");
        // 带单位、不带单位、大写都认；越界夹回范围。
        assert_eq!(parse(GATE, "120"), Some(120));
        assert_eq!(parse(GATE, "120MS"), Some(120));
        assert_eq!(parse(LENGTH, "2.5"), Some(250));
        assert_eq!(parse(SIZE, "1.5"), Some(150));
        assert_eq!(parse(SIZE, "150%"), Some(150));
        assert_eq!(parse(MOD_SPEED, "0.50 Hz"), Some(50));
        assert_eq!(parse(RANGE, "18 dB"), Some(18));
        assert_eq!(parse(OCTAVE, "-1"), Some(-1));
        assert_eq!(parse(OCTAVE, "-1 oct"), Some(-1));
        assert_eq!(parse(MIX, "150%"), Some(100));
        assert_eq!(parse(SIZE, "350%"), Some(200));
        assert_eq!(parse(GATE, "0"), Some(10));
        assert_eq!(parse(OCTAVE, "5"), Some(1));
        // 认不出的输入不猜。
        assert_eq!(parse(MIX, ""), None);
        assert_eq!(parse(MIX, "abc"), None);
    }

}
