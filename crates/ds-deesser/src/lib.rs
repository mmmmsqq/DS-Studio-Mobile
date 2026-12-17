//! DS De-esser：用 `ds-kit` 重写的齿音消除器。
//!
//! 信号链没变：二阶带通（Q≈1.5）从输入里取出 Frequency 附近的齿音频段；该频段的电平超过
//! Threshold 时，按超出量把这一段的增益压下去（最多 18 dB × Amount）；其余频段用
//! `输入 - 齿音段` 还原，最后和干声按 Mix 混合。DSP 在本 crate 的 [`dsp`] 里，不碰 `crates/ds-dsp`。
//!
//! 外观换成深灰面板（#3A3F45）+ 粉红强调色（#E86A92）：左边 2×2 四个旋钮，右边一条
//! 2..12 kHz 的齿音频段电平条（中心频率用竖线标出）和一条竖向 GR 条。GR 由 `dsp` 每块
//! 报出来，`Sound::process` 写进 [`ds_kit::Meters`]，[`paint`] 读 [`Levels::gr`] 画。

mod dsp;

use std::sync::Arc;

use ds_kit::{Card, Control, Kind, Levels, Mark, Meters, Setting, SmallFx, Sound, Spec, SILENT};
use nih_plug::prelude::*;
use os_ui::kit::lemon::plug;
use os_ui::{Canvas, Color, Font, Rect};

/// 检测频段中心，2000..12000 Hz。
const FREQUENCY: usize = 0;
/// 阈值，存 0.1 dB：-600..0 就是 -60.0..0.0 dB。
const THRESHOLD: usize = 1;
/// 衰减强度，0..100 %：最多 18 dB × Amount。
const AMOUNT: usize = 2;
/// 干湿比，0..100 %。
const MIX: usize = 3;

/// 四个参数：6 kHz、-30 dB、50%、全湿。
const SETTINGS: [Setting; 4] = [
    Setting { id: "frequency", name: "Frequency", range: (2000, 12000), start: 6000, magnet: None },
    Setting { id: "threshold", name: "Threshold", range: (-600, 0), start: -300, magnet: Some(0) },
    Setting { id: "amount", name: "Amount", range: (0, 100), start: 50, magnet: None },
    Setting { id: "mix", name: "Mix", range: (0, 100), start: 100, magnet: Some(100) },
];

/// 面板 420×256：左边参数卡，右边齿音频段 / GR 表。
const SIZE: (u32, u32) = (420, 256);

const CARDS: [Card; 2] = [
    Card { x0: 8.0, x1: 250.0, y0: 28.0, y1: 244.0, heading: "DE-ESSER" },
    Card { x0: 258.0, x1: 412.0, y0: 28.0, y1: 244.0, heading: "SIBILANCE" },
];

/// 2×2 四个旋钮：频率 / 阈值在上排，强度 / 干湿在下排。
const CONTROLS: [Control; 4] = [
    Control::Knob { id: "frequency", cx: 70.0, cy: 96.0, r: 26.0, caption: "", bipolar: false },
    Control::Knob { id: "threshold", cx: 180.0, cy: 96.0, r: 26.0, caption: "", bipolar: false },
    Control::Knob { id: "amount", cx: 70.0, cy: 196.0, r: 26.0, caption: "", bipolar: false },
    Control::Knob { id: "mix", cx: 180.0, cy: 196.0, r: 26.0, caption: "", bipolar: false },
];

/// 面板配色：深灰底 + 粉红强调色。
const PANEL: Color = Color::rgb(0x3A3F45);
const ACCENT: Color = Color::rgb(0xE86A92);
const INK: Color = Color::rgb(0xD6DBE0);
const SUB_INK: Color = Color::rgb(0x9AA1A9);

const TITLE: Font = Font::new(10).bold();
const TICKS: Font = Font::new(8);
const READ: Font = Font::new(10).bold();

/// 四个工厂预设：名字 + 四个整数，顺序同 [`SETTINGS`]。
const PRESETS: &[(&str, &[i32])] = &[
    ("Vocal", &[6000, -300, 50, 100]),
    ("Sibilant", &[7500, -360, 80, 100]),
    ("Soft", &[5000, -240, 30, 60]),
    ("Tame", &[6500, -300, 70, 100]),
];

/// 齿音频段电平条（横）与 GR 条（竖）。
const BAND: Rect = Rect::new(268.0, 118.0, 100.0, 16.0);
const GR: Rect = Rect::new(382.0, 96.0, 18.0, 120.0);
/// GR 条的满刻度：18 dB（Amount = 100 % 时的最大衰减）。
const GR_FULL: f32 = 18.0;
/// 电平条的下限（dBFS）。
const FLOOR: f32 = -60.0;

pub const SPEC: &Spec = &Spec {
    name: "DS De-esser",
    word: "DE-ESSER",
    about: "DS Studio's de-esser",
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

/// 深灰面板：顶部略亮的竖向渐变。
fn backdrop(c: &mut Canvas, panel: Rect) {
    c.fill_rect_gradient(panel, PANEL.shade(0.05), PANEL.shade(-0.06), 0.0);
}

/// 存进去的整数和给人看的文字的换算。
fn text(setting: usize, v: i32) -> String {
    match setting {
        FREQUENCY => format!("{:.1}kHz", v as f32 / 1000.0),
        THRESHOLD => format!("{:.1}dB", v as f32 / 10.0),
        AMOUNT | MIX => format!("{v}%"),
        _ => format!("{v}"),
    }
}

/// `text` 的逆：认 kHz / Hz、dB、% 后缀（大小写都认），也认不带后缀的纯数字，最后夹回范围。
fn parse(setting: usize, s: &str) -> Option<i32> {
    let t = s.trim().to_ascii_lowercase();
    let (number, scale) = if setting == FREQUENCY {
        if let Some(head) = t.strip_suffix("khz") {
            (head.trim(), 1000.0)
        } else if let Some(head) = t.strip_suffix("hz") {
            (head.trim(), 1.0)
        } else {
            (t.as_str(), 1.0)
        }
    } else {
        // dB / % 一样：单位只用来好看，存的是数字本身（阈值另按 0.1 dB 放大）
        (t.trim_end_matches(|c: char| c.is_ascii_alphabetic() || c == '%').trim(), 1.0)
    };
    let f: f32 = number.parse().ok()?;
    // 只有阈值是 0.1 dB 一格，其余按原值存
    let scaled = if setting == THRESHOLD { f * 10.0 } else { f * scale };
    let (lo, hi) = SETTINGS[setting].range;
    Some((scaled.round() as i32).clamp(lo, hi))
}

/// 左右声道的峰值，换成 dBFS（静音用 [`SILENT`] 兜底）。
fn peak_db(left: &[f32], right: &[f32]) -> f32 {
    let peak = left.iter().chain(right.iter()).fold(0.0f32, |m, &s| m.max(s.abs()));
    if peak > 0.0 { (20.0 * peak.log10()).max(SILENT) } else { SILENT }
}

struct DeEsserSound {
    dsp: dsp::DeEsser,
    v: [i32; 4],
    /// 音频线程写电平的通道（`SmallFx::initialize` 交进来）。
    meters: Option<Arc<Meters>>,
}

impl Sound for DeEsserSound {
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
        let input_peak = peak_db(left, right);
        self.dsp.process(
            left,
            right,
            v[FREQUENCY] as f64,        // Hz
            v[THRESHOLD] as f64 / 10.0, // 存 0.1 dB，换成 dB
            v[AMOUNT] as f64 / 100.0,   // % 换成 0..1
            v[MIX] as f64 / 100.0,      // % 换成 0..1
        );
        if let Some(meters) = &self.meters {
            meters.set(self.dsp.reduction_db() as f32, input_peak, peak_db(left, right));
        }
    }
}

fn sound(rate: u32, v: &[i32]) -> Box<dyn Sound> {
    let mut s = DeEsserSound { dsp: dsp::DeEsser::default(), v: [0; 4], meters: None };
    s.set_sample_rate(rate);
    s.v = std::array::from_fn(|i| SETTINGS[i].start);
    s.set(v);
    Box::new(s)
}

/// `Spec::paint`：旋钮名字、齿音频段电平条（中心频率竖线）、右侧 GR 条。
fn paint(c: &mut Canvas, _area: Rect, v: &[i32], levels: Levels) {
    // 四个旋钮的名字（数值由框架画在旋钮下面）。
    for (cx, y, name) in [
        (70.0f32, 56.0f32, "FREQUENCY"),
        (180.0, 56.0, "THRESHOLD"),
        (70.0, 156.0, "AMOUNT"),
        (180.0, 156.0, "MIX"),
    ] {
        let w = c.text_width(TITLE, name);
        c.text(TITLE, cx - w / 2.0, y, SUB_INK, name);
    }

    let freq = v.get(FREQUENCY).copied().unwrap_or(6000);
    let input = if levels.input.is_finite() { levels.input } else { SILENT };
    let gr = if levels.gr.is_finite() { levels.gr.clamp(0.0, GR_FULL) } else { 0.0 };

    // 频段电平条：底槽 + 按输入电平从左往右填的粉红条。
    c.text_center(TICKS, Rect::new(BAND.x, BAND.y - 20.0, BAND.w, 10.0), SUB_INK, "BAND LEVEL");
    c.fill_rrect(BAND, 4.0, plug::TRACK);
    let level = ((input - FLOOR) / -FLOOR).clamp(0.0, 1.0);
    let w = (BAND.w * level).round();
    if w > 1.0 {
        c.fill_rrect(Rect::new(BAND.x, BAND.y, w, BAND.h), 4.0, ACCENT.with_alpha(180));
    }
    // 2..12 kHz 的刻度（对数是听感，但这条只是示意，用等分）。
    for (i, label) in [(0.0f32, "2k"), (0.5, "6k"), (1.0, "12k")] {
        let x = BAND.x + BAND.w * i;
        c.fill_rect(Rect::new(x - 0.5, BAND.bottom(), 1.0, 4.0), plug::TICK);
        let tw = c.text_width(TICKS, label);
        let tx = (x - tw / 2.0).clamp(BAND.x, BAND.right() - tw);
        c.text(TICKS, tx, BAND.bottom() + 5.0, SUB_INK, label);
    }
    // 中心频率：一条贯穿电平条的竖线。
    let n = ((freq - 2000) as f32 / 10000.0).clamp(0.0, 1.0);
    let mx = (BAND.x + BAND.w * n).round();
    c.line(mx, BAND.y - 6.0, mx, BAND.bottom() + 4.0, 2.0, ACCENT);
    c.text_center(TICKS, Rect::new(BAND.x, BAND.bottom() + 20.0, BAND.w, 10.0), INK, &text(FREQUENCY, freq));

    // 右侧 GR 条：从顶往下长。
    c.text_center(TICKS, Rect::new(GR.x - 10.0, GR.y - 18.0, GR.w + 20.0, 10.0), ACCENT, "GR");
    c.fill_rrect(GR, 3.0, plug::TRACK);
    let h = (GR.h * gr / GR_FULL).round();
    if h > 0.5 {
        c.fill_rrect(Rect::new(GR.x, GR.y, GR.w, h), 3.0, ACCENT);
    }
    for (i, db) in [0.0f32, 9.0, 18.0].into_iter().enumerate() {
        let y = (GR.y + GR.h * db / GR_FULL).round();
        c.fill_rect(Rect::new(GR.x - 4.0, y, 3.0, 1.0), plug::TICK);
        if i > 0 {
            let label = format!("-{db:.0}");
            c.text_right(TICKS, GR.x - 7.0, (y - 5.0).round(), plug::DIM, &label);
        }
    }
    let reading = if gr < 0.05 { "0.0 dB".to_string() } else { format!("-{gr:.1} dB") };
    c.text_center(READ, Rect::new(GR.x - 20.0, GR.bottom() + 4.0, GR.w + 40.0, 12.0), INK, &reading);
}

pub struct DsDeesserKind;

impl Kind for DsDeesserKind {
    const SPEC: &'static Spec = SPEC;
    const CLAP_ID: &'static str = "org.openstudio.ds-deesser";
    const CLAP_DESCRIPTION: &'static str = "DS Studio's de-esser";
    const CLAP_FEATURES: &'static [ClapFeature] = &[ClapFeature::AudioEffect, ClapFeature::Deesser];
    const VST3_CLASS_ID: [u8; 16] = *b"DSStudioDeess000";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] =
        &[Vst3SubCategory::Fx, Vst3SubCategory::Dynamics];
}

pub type DsDeesser = SmallFx<DsDeesserKind>;

#[cfg(not(feature = "linked"))]
nih_export_clap!(DsDeesser);
#[cfg(not(feature = "linked"))]
nih_export_vst3!(DsDeesser);
// 编进宿主里时用它（`linked`），和别的 ds 插件一样。
os_plugkit::linked_clap_entry!(DsDeesser);

#[cfg(test)]
mod tests {
    use super::*;

    /// 每个参数都有一个控件，控件都在左边卡片里，彼此不重叠。
    #[test]
    fn a_control_per_setting_all_inside_the_card() {
        assert_eq!(SPEC.size, (420, 256));
        assert_eq!(CONTROLS.len(), SETTINGS.len());
        for set in &SETTINGS {
            assert_eq!(CONTROLS.iter().filter(|c| c.id() == set.id).count(), 1, "{}", set.id);
        }
        for c in &CONTROLS {
            if let Control::Knob { cx, cy, r, id, .. } = c {
                assert!(cx - r - 3.0 >= 8.0 && cx + r + 3.0 <= 250.0, "{id}");
                assert!(cy - r - 3.0 >= 28.0 && cy + r + 3.0 <= 244.0, "{id}");
            }
        }
    }

    /// 值文字和打字输入能来回对上。
    #[test]
    fn value_texts_and_typed_values() {
        assert_eq!(text(FREQUENCY, 2000), "2.0kHz");
        assert_eq!(text(FREQUENCY, 6000), "6.0kHz");
        assert_eq!(text(FREQUENCY, 12000), "12.0kHz");
        assert_eq!(text(THRESHOLD, -600), "-60.0dB");
        assert_eq!(text(THRESHOLD, -300), "-30.0dB");
        assert_eq!(text(THRESHOLD, 0), "0.0dB");
        assert_eq!(text(AMOUNT, 50), "50%");
        assert_eq!(text(MIX, 100), "100%");

        assert_eq!(parse(FREQUENCY, "6kHz"), Some(6000));
        assert_eq!(parse(FREQUENCY, "6.0 kHz"), Some(6000));
        assert_eq!(parse(FREQUENCY, "6000"), Some(6000));
        assert_eq!(parse(FREQUENCY, "3500Hz"), Some(3500));
        assert_eq!(parse(FREQUENCY, "99999"), Some(12000));
        assert_eq!(parse(THRESHOLD, "-30 dB"), Some(-300));
        assert_eq!(parse(THRESHOLD, "-20.0dB"), Some(-200));
        assert_eq!(parse(THRESHOLD, "-9999"), Some(-600));
        assert_eq!(parse(AMOUNT, "50%"), Some(50));
        assert_eq!(parse(MIX, "100"), Some(100));
    }

    /// 中心频率的竖线位置：2 kHz 在最左、12 kHz 在最右、6 kHz 在中间。
    #[test]
    fn the_band_marker_spans_the_bar() {
        let at = |f: i32| BAND.x + BAND.w * ((f - 2000) as f32 / 10000.0).clamp(0.0, 1.0);
        assert!((at(2000) - BAND.x).abs() < 0.01);
        assert!((at(12000) - BAND.right()).abs() < 0.01);
        assert!((at(6000) - (BAND.x + 0.4 * BAND.w)).abs() < 0.01);
    }
}
