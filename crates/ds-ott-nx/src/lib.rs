//! DS OTT：用 `ds-kit` 重写的 Xfer OTT 风格三段上/下行压缩器，界面照 OTT 原版的布局：
//! 上排 Depth / Time / In Gain / Out Gain，中间三行（高 / 中 / 低）各自的输入电平条、增益衰减条、
//! 压缩指示圆点和该段输出增益小旋钮，下排 Upward / Downward。
//!
//! 和旧的 `crates/ds-ott` 的区别：
//!
//! * 外壳全部换成 `ds-kit` 的 [`Spec`] / [`SmallFx`]，用上了它新加的三段电平通道
//!   （[`Meters::set_bands`] / [`Meters::bands`]）：`Sound::process` 每块把三段的 GR 与输入峰值写进
//!   `Shared::meters`，编辑器的 [`Spec::paint`] 每帧从 [`Levels`] 读出来画三条带表；
//! * 参数从 5 个扩到 11 个：多了输入 / 输出增益、Downward 和三段各自的输出增益；
//! * DSP 从 `crates/ds-ott/src/dsp.rs` 抄来，加了上述参数与「每块报告三段电平」；
//! * 外观改用 `ds-kit` 的外观定制：浅灰白的竖向渐变底（[`backdrop`]）、深灰蓝强调色（旋钮弧线）、
//!   不画 LEMON 水印（`brand: false`），一眼看过去不再是柠檬味。
//!
//! DSP 在 [`dsp`] 里。面板 480×300；坐标都写在下面的常量里，测试会检查它们不重叠。

mod dsp;

use std::sync::Arc;

use ds_kit::{Card, Control, Kind, Levels, Mark, Meters, Setting, SmallFx, Sound, Spec, SILENT};
use nih_plug::prelude::*;
use os_ui::kit::inst;
use os_ui::kit::lemon::plug;
use os_ui::{Canvas, Color, Font, Rect};

/// 压缩量，0..100%。
const DEPTH: usize = 0;
/// attack / release 的时间缩放，0..100%。
const TIME: usize = 1;
/// 输入增益，存 0.1 dB（±240 = ±24.0 dB）。
const IN_GAIN: usize = 2;
/// 输出增益，存 0.1 dB（±240 = ±24.0 dB）。
const OUT_GAIN: usize = 3;
/// 上行压缩量，0..100%。
const UPWARD: usize = 4;
/// 下行压缩量，0..100%。
const DOWNWARD: usize = 5;
/// 低/中分频点，100..1000 Hz；中/高固定在 3 倍处。
const SPLIT: usize = 6;
/// Mix，0..100%。
const MIX: usize = 7;
/// 高段输出增益，存 0.1 dB（±180 = ±18.0 dB）。
const BAND_H: usize = 8;
/// 中段输出增益，存 0.1 dB。
const BAND_M: usize = 9;
/// 低段输出增益，存 0.1 dB。
const BAND_L: usize = 10;

/// 十一个参数，顺序即预设顺序。
///
/// 比例尺：in_gain / out_gain / band_* 存 0.1 dB，depth / time / upward / downward / mix 是 0..100%，
/// split 是 Hz。
const SETTINGS: [Setting; 11] = [
    Setting { id: "depth", name: "Depth", range: (0, 100), start: 100, magnet: Some(100) },
    Setting { id: "time", name: "Time", range: (0, 100), start: 50, magnet: None },
    Setting { id: "in_gain", name: "In Gain", range: (-240, 240), start: 0, magnet: Some(0) },
    Setting { id: "out_gain", name: "Out Gain", range: (-240, 240), start: 0, magnet: Some(0) },
    Setting { id: "upward", name: "Upward", range: (0, 100), start: 100, magnet: Some(100) },
    Setting { id: "downward", name: "Downward", range: (0, 100), start: 100, magnet: Some(100) },
    Setting { id: "split", name: "Split", range: (100, 1000), start: 500, magnet: None },
    Setting { id: "mix", name: "Mix", range: (0, 100), start: 100, magnet: Some(100) },
    Setting { id: "band_h", name: "High Gain", range: (-180, 180), start: 0, magnet: Some(0) },
    Setting { id: "band_m", name: "Mid Gain", range: (-180, 180), start: 0, magnet: Some(0) },
    Setting { id: "band_l", name: "Low Gain", range: (-180, 180), start: 0, magnet: Some(0) },
];

/// 面板 480×300。
const SIZE: (u32, u32) = (480, 300);

/// 只留一条预设条。**它必须是 `cards[0]`**：`ds-kit` 把预设按钮画在第一张卡片的顶部，所以它不能是顶上的
/// 旋钮区，而是放在中排与底排之间那条空带（218..244）里。
///
/// 三组控件不再套卡片：`lemon::plug_panel` 那层深色（`#333`）会盖住 [`backdrop`] 画的浅色渐变，面板就又不是
/// OTT 的浅灰白底了。浅底上的名字 / 数值改由 [`paint`] 用深色自己画。
const CARDS: [Card; 1] = [
    // 预设条：按钮在 226..243（`card.y0 + 8` 起，高 17）。
    Card { x0: 8.0, x1: 472.0, y0: 218.0, y1: 244.0, heading: "" },
];

/// 十一个旋钮。
///
/// * 上排大旋钮在 cy=70、r=24，cx=70/190/310/430；中间 130 / 370 是 Split / Mix 的小旋钮（r=12），
///   它们不挪动题目指定的四个大旋钮的位置；
/// * 中排三行在 cy=128/160/192，每行右端 cx=430、r=7 是该段输出增益（H/M/L）；
/// * 底排 cy=270、r=24，cx=170/310。
const CONTROLS: [Control; 11] = [
    Control::Knob { id: "depth", cx: 70.0, cy: 70.0, r: 24.0, caption: "", bipolar: false },
    Control::Knob { id: "time", cx: 190.0, cy: 70.0, r: 24.0, caption: "", bipolar: false },
    Control::Knob { id: "in_gain", cx: 310.0, cy: 70.0, r: 24.0, caption: "", bipolar: true },
    Control::Knob { id: "out_gain", cx: 430.0, cy: 70.0, r: 24.0, caption: "", bipolar: true },
    Control::Knob { id: "split", cx: 130.0, cy: 70.0, r: 12.0, caption: "", bipolar: false },
    Control::Knob { id: "mix", cx: 370.0, cy: 70.0, r: 12.0, caption: "", bipolar: false },
    Control::Knob { id: "band_h", cx: 430.0, cy: 128.0, r: 7.0, caption: "", bipolar: true },
    Control::Knob { id: "band_m", cx: 430.0, cy: 160.0, r: 7.0, caption: "", bipolar: true },
    Control::Knob { id: "band_l", cx: 430.0, cy: 192.0, r: 7.0, caption: "", bipolar: true },
    Control::Knob { id: "upward", cx: 170.0, cy: 270.0, r: 24.0, caption: "", bipolar: false },
    Control::Knob { id: "downward", cx: 310.0, cy: 270.0, r: 24.0, caption: "", bipolar: false },
];

/// 没有控件的文字（旋钮的 caption 都留空，好让框架把数值画在旋钮下面）：上排七个旋钮的名字和中排三行的
/// 行名。
///
/// 它们由 [`paint`] 自己画成深灰，不走框架的 `spec.labels`：框架的 `inst::caption` 用主题的浅灰
/// （`#a3a3a3`），压在浅色底上几乎看不见。
const LABELS: [(f32, f32, &'static str); 9] = [
    (70.0, 36.0, "DEPTH"),
    (130.0, 36.0, "SPLIT"),
    (190.0, 36.0, "TIME"),
    (310.0, 36.0, "IN GAIN"),
    (370.0, 36.0, "MIX"),
    (430.0, 36.0, "OUT GAIN"),
    (32.0, 124.0, "HIGH"),
    (32.0, 156.0, "MID"),
    (32.0, 188.0, "LOW"),
];

/// 提示行的那口井：标题行中间（副标题右边）。
const HINT: Rect = Rect::span(222.0, 342.0, 3.0, 23.0);

// ---------------------------------------------------------------------------------------------------------------
// 画表用的几何与颜色

/// 三行带表的行中心。
const BAND_Y: [f32; 3] = [128.0, 160.0, 192.0];
/// 输入 / GR 条的中心（输入从它往左、GR 从它往右）。
const BAR_CENTER: f32 = 200.0;
/// 一侧条的半宽：输入 60..200，GR 200..340。
const BAR_HALF: f32 = 140.0;
/// 条高。
const BAR_H: f32 = 8.0;
/// 输入电平表的下限（dBFS）；到 0 dBFS 画满。
const INPUT_FLOOR: f32 = -60.0;
/// GR 表满刻度（dB）。
const GR_FULL: f32 = 30.0;
/// 上行压缩的指示区：低于 -40 dB 的段算「在提升」。
const UP_DB: f32 = -40.0;

/// 面板底色（竖向渐变）：顶部 / 底部，OTT 原版那种浅灰白。
const BACKDROP_TOP: Color = Color::rgb(0xE4E9ED);
const BACKDROP_BOTTOM: Color = Color::rgb(0xC7D2DB);
/// 强调色：深灰蓝，旋钮弧线和数值用它。
const ACCENT: Color = Color::rgb(0x2B3440);
/// 输入电平条的米色。
const BEIGE: Color = Color::rgb(0xB7AC9C);
/// 增益衰减条的绿色。
const GREEN: Color = Color::rgb(0x4E9E5A);
/// 条的槽（背景条）深灰，放在浅底上。
const TRACK: Color = Color::rgb(0x2F3A3F);
/// 小名字（旋钮名、行名、底排名）的深灰。
const LABEL_INK: Color = Color::rgb(0x55606B);
/// 副标题 "MULTIBAND UP/DOWN COMPRESSOR" 的灰。
const SUBTITLE_INK: Color = Color::rgb(0x5A6570);
/// 上行压缩指示点的橙色。
const ORANGE: Color = Color::rgb(0xE8A33C);

/// 标题 "OTT"。
const TITLE: Font = Font::condensed(24, 0).bold();
/// 副标题 "MULTIBAND UP/DOWN COMPRESSOR"。
const SUBTITLE: Font = Font::condensed(8, 0).bold();
/// 底排旋钮的数值文字（和 `ds-kit` 画在旋钮下面的数值同一个字号）。
const VALUE: Font = Font::new(11).bold();

/// 五个工厂预设：名字 + 十一个整数，顺序同 [`SETTINGS`]。
///
/// 数值是手感调出来的粗调：depth 越大压得越狠，time 小 = 咬得紧、抽得快，in_gain / out_gain 补电平，
/// upward / downward 分别管提安静段和压响段，split 换分频点，band_* 修三段平衡。
const PRESETS: &[(&str, &[i32])] = &[
    //                  depth time in  out  up   down split mix  H   M   L
    ("Default", &[100, 50, 0, 0, 100, 100, 500, 100, 0, 0, 0]),
    ("Vocal", &[70, 30, 30, -20, 100, 60, 350, 100, -10, 0, 10]),
    ("Drums", &[100, 20, 60, -30, 40, 100, 700, 100, 20, 0, -20]),
    ("Master", &[50, 70, 0, 0, 100, 100, 500, 100, 0, 0, 0]),
    ("Aggressive", &[100, 0, 120, -60, 100, 100, 900, 100, 40, -10, -50]),
];

pub const SPEC: &Spec = &Spec {
    name: "DS OTT",
    word: "OTT",
    about: "DS Studio's three-band upward/downward compressor, rebuilt on ds-kit",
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
    mark: Mark { x: 472.0, y: 16.0, anchor: 1.0, stacked: false },
    hint: Some(HINT),
    labels: &[],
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
        IN_GAIN | OUT_GAIN | BAND_H | BAND_M | BAND_L => {
            let db = v as f32 / 10.0;
            if db == 0.0 { "0.0dB".to_string() } else { format!("{db:+.1}dB") }
        }
        SPLIT => format!("{v}Hz"),
        _ => format!("{v}%"),
    }
}

/// `text` 的逆：认 "Hz" / "dB" / "%" 后缀，也认不带单位的纯数字，最后夹回范围。
fn parse(setting: usize, s: &str) -> Option<i32> {
    let t = s.trim();
    if setting == SPLIT {
        let t = t.strip_suffix("Hz").map_or(t, |x| x.trim());
        let v: f32 = t.parse().ok()?;
        return Some((v.round() as i32).clamp(100, 1000));
    }
    if matches!(setting, IN_GAIN | OUT_GAIN | BAND_H | BAND_M | BAND_L) {
        let t = t.strip_suffix("dB").map_or(t, |x| x.trim());
        let db: f32 = t.parse().ok()?;
        let (lo, hi) = SETTINGS[setting].range;
        return Some((db * 10.0).round().clamp(lo as f32, hi as f32) as i32);
    }
    let t = t.strip_suffix('%').map_or(t, |x| x.trim());
    let v: f32 = t.parse().ok()?;
    let (lo, hi) = SETTINGS[setting].range;
    Some((v.round() as i32).clamp(lo, hi))
}

/// 左右声道的峰值，换成 dBFS（静音用 [`SILENT`] 兜底）。
fn peak_db(left: &[f32], right: &[f32]) -> f32 {
    let peak = left.iter().chain(right.iter()).fold(0.0f32, |m, &s| m.max(s.abs()));
    if peak > 0.0 { (20.0 * peak.log10()).max(SILENT) } else { SILENT }
}

struct OttSound {
    dsp: dsp::Ott,
    v: [i32; 11],
    /// 音频线程写电平的通道（`SmallFx::initialize` 交进来）。
    meters: Option<Arc<Meters>>,
}

impl OttSound {
    /// 把这一块的参数推给 DSP。
    fn push(&mut self) {
        let v = self.v;
        self.dsp.set(
            v[DEPTH] as f64 / 100.0,
            v[TIME] as f64 / 100.0,
            v[IN_GAIN] as f64 / 10.0,
            v[OUT_GAIN] as f64 / 10.0,
            v[UPWARD] as f64 / 100.0,
            v[DOWNWARD] as f64 / 100.0,
            v[SPLIT] as f64,
            v[MIX] as f64 / 100.0,
        );
        // DSP 的三段顺序是低 / 中 / 高。
        self.dsp.set_band_gains([v[BAND_L] as f64 / 10.0, v[BAND_M] as f64 / 10.0, v[BAND_H] as f64 / 10.0]);
    }
}

impl Sound for OttSound {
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
        let band_gr = self.dsp.band_reduction_db();
        let band_in = self.dsp.band_input_db();
        if let Some(meters) = &self.meters {
            // 单段表显示三段里最大的那个衰减。
            let gr = band_gr.iter().copied().fold(0.0f32, f32::max);
            meters.set(gr, input, peak_db(left, right));
            meters.set_bands(band_gr, band_in);
        }
    }
}

fn sound(rate: u32, v: &[i32]) -> Box<dyn Sound> {
    let mut s = OttSound { dsp: dsp::Ott::new(rate as f64), v: [0; 11], meters: None };
    s.v = std::array::from_fn(|i| SETTINGS[i].start);
    s.set_sample_rate(rate);
    s.set(v);
    // 第一块之前就把参数交给 DSP，别让第一块还按 `Ott::new` 的默认值压。
    s.push();
    Box::new(s)
}

/// `Spec::backdrop`：整个面板的浅灰竖向渐变（OTT 原版那种浅灰白底），卡片、控件、文字都画在它上面。
///
/// `os-ui` 本来就有竖向渐变（`Canvas::fill_rect_gradient`：每一行在顶色和底色之间插值），一条画完，不用拿几条
/// 横条拼。
fn backdrop(c: &mut Canvas, r: Rect) {
    // 顶部 `#E4E9ED` → 底部 `#C7D2DB`；radius 0 = 直角，铺满整块面板。
    c.fill_rect_gradient(r, BACKDROP_TOP, BACKDROP_BOTTOM, 0.0);
}

/// `Spec::paint`：标题、旋钮名、底排旋钮的数值、三行带表。
///
/// 面板是浅底，所以名字和数值都由这里画成深色：框架的 `inst::caption` 用的是主题的浅灰，压在浅底上看不见。
/// 旋钮本身仍由 `Control::Knob` 画（弧线用 `Spec::accent` 的深灰蓝，数值也由框架画在旋钮下面）。
///
/// 每条带表从左往右：
///
/// * 该段输入电平条（中心往左，米色 [`BEIGE`]，[`INPUT_FLOOR`]..0 dBFS）；
/// * 该段增益衰减条（中心往右，绿色 [`GREEN`]，0..[`GR_FULL`] dB）；
/// * 两个小圆点：绿点 = 这段在往下压（GR > 0.05 dB），橙点 = 这段在往上提（输入低于 -40 dB）；
/// * 右端的小旋钮（该段输出增益）由 `ds-kit` 的 `Control::Knob` 画，数值在它下面。
fn paint(c: &mut Canvas, _area: Rect, v: &[i32], levels: Levels) {
    // 标题：大 "OTT"（深灰蓝）+ 一行小号灰副标题。面板上面 30 px 是留出来的标题行。
    c.text(TITLE, 16.0, 1.0, ACCENT, "OTT");
    let tw = c.text_width(TITLE, "OTT");
    c.text(SUBTITLE, 16.0 + tw + 12.0, 15.0, SUBTITLE_INK, "MULTIBAND UP/DOWN COMPRESSOR");

    // 上排七个旋钮的名字（四个大旋钮 + Split / Mix）和中排三行的行名：深灰小字，字距同 `inst::caption`。
    for &(cx, top, name) in &LABELS {
        let w = inst::caption_width(c, name, 1.0);
        inst::caption_at(c, (cx - w / 2.0).round(), top, LABEL_INK, name, 1.0);
    }

    // 底排：旋钮的 caption 留空（它的数值会画到面板外），名字在左、数值在右。
    for (cx, k, name, label_right) in [(170.0f32, UPWARD, "UPWARD", 140.0f32), (310.0, DOWNWARD, "DOWNWARD", 280.0)] {
        c.text_right(inst::CAPTION, label_right, 266.0, LABEL_INK, name);
        let s = text(k, v.get(k).copied().unwrap_or(SETTINGS[k].start));
        c.text(VALUE, cx + 28.0, 265.0, ACCENT, &s);
    }

    // 三行带表：从上到下是高、中、低（DSP 的三段是低 / 中 / 高，所以从 2 数到 0）。
    for (row, band) in [2usize, 1, 0].into_iter().enumerate() {
        let cy = BAND_Y[row];
        let gr = if levels.band_gr[band].is_finite() { levels.band_gr[band].max(0.0) } else { 0.0 };
        let input = if levels.band_in[band].is_finite() { levels.band_in[band] } else { SILENT };

        // 两条槽：输入（中心往左）与 GR（中心往右），原版的深灰背景条。
        c.fill_rrect(Rect::new(BAR_CENTER - BAR_HALF, cy - BAR_H / 2.0, BAR_HALF, BAR_H), 2.0, TRACK);
        c.fill_rrect(Rect::new(BAR_CENTER, cy - BAR_H / 2.0, BAR_HALF, BAR_H), 2.0, TRACK);

        // 输入从中心往左长，米色。
        let in_w = (BAR_HALF * ((input - INPUT_FLOOR) / -INPUT_FLOOR).clamp(0.0, 1.0)).round();
        if in_w > 0.5 {
            c.fill_rrect(Rect::new(BAR_CENTER - in_w, cy - BAR_H / 2.0, in_w, BAR_H), 2.0, BEIGE);
        }
        // GR 从中心往右长，绿色。
        let gr_w = (BAR_HALF * (gr / GR_FULL).clamp(0.0, 1.0)).round();
        if gr_w > 0.5 {
            c.fill_rrect(Rect::new(BAR_CENTER, cy - BAR_H / 2.0, gr_w, BAR_H), 2.0, GREEN);
        }
        // 中心线。
        c.fill_rect(Rect::new(BAR_CENTER - 1.0, cy - BAR_H / 2.0 - 2.0, 1.0, BAR_H + 4.0), plug::TICK);

        // 圆点：绿 = 在下压，橙 = 在提升。
        let down = gr > 0.05;
        let up = input < UP_DB && input > SILENT + 1.0;
        c.fill_circle(354.0, cy, 3.0, if down { GREEN } else { TRACK });
        c.fill_circle(370.0, cy, 3.0, if up { ORANGE } else { TRACK });
    }
}

pub struct DsOttNxKind;

impl Kind for DsOttNxKind {
    const SPEC: &'static Spec = SPEC;
    const CLAP_ID: &'static str = "org.openstudio.ds-ott-nx";
    const CLAP_DESCRIPTION: &'static str = "DS Studio's three-band upward/downward compressor, rebuilt on ds-kit";
    const CLAP_FEATURES: &'static [ClapFeature] = &[ClapFeature::AudioEffect, ClapFeature::Compressor, ClapFeature::Filter];
    const VST3_CLASS_ID: [u8; 16] = *b"DSStudioOttNX000";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] = &[Vst3SubCategory::Fx, Vst3SubCategory::Dynamics];
}

pub type DsOttNx = SmallFx<DsOttNxKind>;

#[cfg(not(feature = "linked"))]
nih_export_clap!(DsOttNx);
#[cfg(not(feature = "linked"))]
nih_export_vst3!(DsOttNx);
// 编进宿主里时用它（`linked`），和别的 ds 插件一样。
os_plugkit::linked_clap_entry!(DsOttNx);

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "editor")]
    fn logic() -> ds_kit::editor::Logic {
        use ds_kit::params::FxParams;
        use ds_kit::Shared;
        let mut l = ds_kit::editor::Logic::new(SPEC, Arc::new(FxParams::new(SPEC)), Arc::new(Shared::default()), None);
        paint_editor(&mut l);
        l
    }

    #[cfg(feature = "editor")]
    fn paint_editor(l: &mut ds_kit::editor::Logic) {
        let mut c = Canvas::new(SPEC.size.0, SPEC.size.1, 1.0).unwrap();
        l.paint(&mut c, &os_plugkit::palette());
    }

    /// 面板 480×300；十一个参数、十一个控件、每个参数都有控件；范围与默认值合法。
    #[test]
    fn one_control_per_setting_and_the_panel_is_480_by_300() {
        assert_eq!(SPEC.size, (480, 300));
        assert_eq!(SPEC.settings.len(), 11);
        assert_eq!(SPEC.controls.len(), SPEC.settings.len(), "控件数必须等于参数数");
        for (k, setting) in SETTINGS.iter().enumerate() {
            assert!((setting.range.0..=setting.range.1).contains(&setting.start), "{}", setting.id);
            assert_eq!(SPEC.index(setting.id), Some(k));
            assert_eq!(SPEC.controls.iter().filter(|c| c.id() == setting.id).count(), 1, "{}", setting.id);
        }
    }

    /// 每个参数的上下限和默认值，显示成文字后都能解析回原值。
    #[test]
    fn values_round_trip_through_text() {
        for (k, setting) in SETTINGS.iter().enumerate() {
            for v in [setting.range.0, setting.start, setting.range.1] {
                let shown = text(k, v);
                assert_eq!(parse(k, &shown), Some(v), "参数 {k} 的值 {v} 显示为 {shown} 后解析不回来");
            }
        }
    }

    /// 五个预设、每个十一个值、全在范围内，名字和顺序对。
    #[test]
    fn the_presets_are_complete_and_in_range() {
        assert_eq!(SPEC.presets.len(), 5);
        let names: Vec<&str> = SPEC.presets.iter().map(|(n, _)| *n).collect();
        assert_eq!(names, ["Default", "Vocal", "Drums", "Master", "Aggressive"]);
        for (name, values) in SPEC.presets {
            assert_eq!(values.len(), SPEC.settings.len(), "{name} 的值个数不对");
            for (k, &v) in values.iter().enumerate() {
                let (lo, hi) = SPEC.settings[k].range;
                assert!((lo..=hi).contains(&v), "{name}: {} = {v}", SPEC.settings[k].id);
            }
        }
        let start = SPEC.start();
        assert_eq!(SPEC.presets[0].1, &start[..]);
    }

    /// 点预设按钮：十一个设置全变成预设里的值，提示行说清点的是哪个。
    #[cfg(feature = "editor")]
    #[test]
    fn preset_buttons_apply_their_values() {
        use ds_kit::editor::{Act, Btn, Mods};
        use ds_kit::view::Target;
        let mut l = logic();
        let h = l.hits.iter().find(|h| h.t == Target::Preset(2)).expect("Drums 的按钮").r;
        let acts = l.down(h.cx(), h.cy(), Btn::Left, Mods::default(), false);
        assert!(acts.contains(&Act::Repaint));
        for (k, &want) in PRESETS[2].1.iter().enumerate() {
            assert_eq!(l.params.v(k), want, "{}", SETTINGS[k].id);
        }
        assert_eq!(l.hint, "Preset: Drums");
    }

    /// 所有命中区（预设按钮、旋钮）都在面板里、彼此不重叠，且不压到带表。
    #[cfg(feature = "editor")]
    #[test]
    fn the_hit_regions_do_not_overlap() {
        let l = logic();
        let (w, h) = (SPEC.size.0 as f32, SPEC.size.1 as f32);
        for (i, a) in l.hits.iter().enumerate() {
            assert!(a.r.x >= 0.0 && a.r.y >= 0.0 && a.r.right() <= w && a.r.bottom() <= h, "{:?} 出了面板", a.t);
            for b in &l.hits[i + 1..] {
                let apart = a.r.right() <= b.r.x || b.r.right() <= a.r.x || a.r.bottom() <= b.r.y || b.r.bottom() <= a.r.y;
                assert!(apart, "{:?} 和 {:?} 重叠", a.t, b.t);
            }
            // 带表只画不点：命中区不能落到输入 / GR 条和圆点上。
            let clear = a.r.right() <= BAR_CENTER - BAR_HALF
                || a.r.x >= 380.0
                || a.r.bottom() <= BAND_Y[0] - BAR_H / 2.0 - 2.0
                || a.r.y >= BAND_Y[2] + BAR_H / 2.0 + 2.0;
            assert!(clear, "{:?} 压到带表", a.t);
        }
    }

    /// 带表：输入条从中心往左、GR 条从中心往右；绿 / 橙圆点按「在压 / 在提」点亮。
    #[test]
    fn the_band_rows_paint_their_bars_and_dots() {
        let mut c = Canvas::new(SPEC.size.0, SPEC.size.1, 1.0).unwrap();
        c.begin_frame(None);
        c.clear(plug::BG);
        let v: Vec<i32> = SPEC.start();
        let levels = Levels {
            band_gr: [0.0, 0.0, 20.0],
            band_in: [SILENT, -50.0, -6.0],
            ..Levels::default()
        };
        paint(&mut c, Rect::new(0.0, 0.0, SIZE.0 as f32, SIZE.1 as f32), &v, levels);
        let mut px = vec![0u32; (SIZE.0 * SIZE.1) as usize];
        c.copy_to_xrgb(&mut px);
        let at = |x: f32, y: f32| px[y as usize * SIZE.0 as usize + x as usize] & 0xff_ffff;
        let rgb = |c: Color| ((c.r as u32) << 16) | ((c.g as u32) << 8) | c.b as u32;

        // 高段（第一行）：-6 dBFS 的输入条在中心左边、20 dB 的 GR 条在中心右边。
        assert_eq!(at(180.0, BAND_Y[0]), rgb(BEIGE), "输入条没画成米色");
        assert_eq!(at(240.0, BAND_Y[0]), rgb(GREEN), "GR 条没画成绿色");
        assert_eq!(at(330.0, BAND_Y[0]), rgb(TRACK), "GR 条画过了 20 dB");
        assert_eq!(at(354.0, BAND_Y[0]), rgb(GREEN), "在下压时绿点应亮");
        // 中段（第二行）：-50 dBFS 在提升区，橙点亮，没有 GR 衰减。
        assert_eq!(at(354.0, BAND_Y[1]), rgb(TRACK), "没在压时绿点应灭");
        assert_eq!(at(370.0, BAND_Y[1]), rgb(ORANGE), "在提升时橙点应亮");
        // 低段（第三行）：静音，两条都是槽，两个点都灭。
        assert_eq!(at(180.0, BAND_Y[2]), rgb(TRACK));
        assert_eq!(at(354.0, BAND_Y[2]), rgb(TRACK));
        assert_eq!(at(370.0, BAND_Y[2]), rgb(TRACK));
    }

    /// 外观：浅色竖向渐变铺满面板（顶亮底暗）、不画 LEMON 水印、强调色是深灰蓝。
    #[test]
    fn the_panel_is_the_light_look() {
        assert_eq!(SPEC.accent, Some(ACCENT), "强调色应是深灰蓝");
        assert!(!SPEC.brand, "不该画 LEMON 水印");
        let draw = SPEC.backdrop.expect("应有自定义底色");
        let mut c = Canvas::new(SPEC.size.0, SPEC.size.1, 1.0).unwrap();
        c.begin_frame(None);
        c.clear(plug::BG);
        draw(&mut c, Rect::new(0.0, 0.0, SIZE.0 as f32, SIZE.1 as f32));
        let mut px = vec![0u32; (SIZE.0 * SIZE.1) as usize];
        c.copy_to_xrgb(&mut px);
        let at = |x: f32, y: f32| px[y as usize * SIZE.0 as usize + x as usize] & 0xff_ffff;
        let rgb = |c: Color| ((c.r as u32) << 16) | ((c.g as u32) << 8) | c.b as u32;
        // 渐变的两端（最上一行是顶色，最下一行离底色只差插值的一点点）。
        let near = |a: u32, b: u32| (0..3).all(|s| (a >> (8 * s) & 0xff).abs_diff(b >> (8 * s) & 0xff) <= 2);
        assert!(near(at(240.0, 0.0), rgb(BACKDROP_TOP)), "面板顶部应是浅灰 {:06x}", at(240.0, 0.0));
        assert!(near(at(240.0, 299.0), rgb(BACKDROP_BOTTOM)), "面板底部应是浅灰 {:06x}", at(240.0, 299.0));
        let light = |v: u32| (v >> 16) & 0xff;
        assert!(light(at(240.0, 20.0)) > light(at(240.0, 280.0)), "渐变应从上往下变暗");
    }

    /// 声音每块把三段的 GR 与输入峰值写进 `Meters`；单段三值也写上。
    #[test]
    fn the_sound_reports_its_three_bands() {
        let mut s = sound(48_000, &SPEC.start());
        let meters = Arc::new(Meters::new());
        s.set_meters(meters.clone());
        let n = 4_800;
        let mut left: Vec<f32> = (0..n).map(|i| (0.5 * (std::f32::consts::TAU * 900.0 * i as f32 / 48_000.0).sin()) as f32).collect();
        let mut right = left.clone();
        s.process(&mut left, &mut right);

        let (band_gr, band_in) = meters.bands();
        assert!(band_gr.iter().all(|g| g.is_finite() && *g >= 0.0), "三段的 GR 应是有限的正数：{band_gr:?}");
        assert!(band_in[1] > -30.0, "900 Hz 的中段输入峰值应在 -30 dBFS 以上：{band_in:?}");
        let (gr, input, output) = meters.get();
        assert!(gr > 0.0 && input > -20.0 && output.is_finite(), "单段表：{gr} {input} {output}");
    }
}
