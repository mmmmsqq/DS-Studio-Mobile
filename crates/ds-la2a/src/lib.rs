//! DS LA-2A：用 `ds-kit` 重写的 Teletronix LA-2A 风格光电压缩器。
//!
//! 外观照 LA-2A 原版走：米色面板（#D9CBA8）、深棕色的刻度和字，左边两只大旋钮
//! （Peak Reduction / Gain），右边一只指针式 VU 表；DS 加出来的 Emphasis / Mix 收成
//! 底下一排小旋钮。面板 420×256，不套卡片——卡片的深灰会把米色底盖掉。
//!
//! 压缩器自己报 `reduction_db()`：`Sound::process` 每块把它和输入 / 输出峰值写进
//! [`ds_kit::Meters`]，[`paint`] 里按 [`Levels::gr`]（0..20 dB）转 VU 表的指针。
//!
//! DSP 在本 crate 的 [`dsp`] 里，没有改；参数 id / 范围 / 默认值与原插件一致。

mod dsp;

use std::sync::Arc;

use ds_kit::{Card, Control, Kind, Levels, Mark, Meters, Setting, SmallFx, Sound, Spec, SILENT};
use nih_plug::prelude::*;
use os_ui::{Canvas, Color, Font, Rect};

/// 压缩量（Peak Reduction），0..100 %。
const PEAK: usize = 0;
/// 输出补偿，存 0.1 dB，即 -240..240 表示 -24.0..24.0 dB。
const GAIN: usize = 1;
/// 侧链高频加重，0..100 %。
const EMPHASIS: usize = 2;
/// 干湿比，0..100 %。
const MIX: usize = 3;

/// 四个设置，顺序就是参数顺序。
const SETTINGS: [Setting; 4] = [
    Setting { id: "peak", name: "Peak Reduction", range: (0, 100), start: 50, magnet: Some(0) },
    Setting { id: "gain", name: "Gain", range: (-240, 240), start: 0, magnet: Some(0) },
    Setting { id: "emphasis", name: "Emphasis", range: (0, 100), start: 30, magnet: None },
    Setting { id: "mix", name: "Mix", range: (0, 100), start: 100, magnet: Some(100) },
];

/// 面板 420×256。
const SIZE: (u32, u32) = (420, 256);

/// 不套卡片：`plug_panel` 的深灰会把米色底盖掉，分组靠 [`paint`] 画的字和腰线。
const CARDS: [Card; 0] = [];

/// 两只大旋钮（Peak Reduction / Gain）与底下一排小旋钮（Emphasis / Mix）。
///
/// 命中区是 cx ± (r + 3)：大旋钮 51..141 / 169..259，小旋钮 56..92 / 132..168，互不重叠。
const CONTROLS: [Control; 4] = [
    Control::Knob { id: "peak", cx: 96.0, cy: 108.0, r: 42.0, caption: "", bipolar: false },
    Control::Knob { id: "gain", cx: 214.0, cy: 108.0, r: 42.0, caption: "", bipolar: true },
    Control::Knob { id: "emphasis", cx: 74.0, cy: 210.0, r: 15.0, caption: "", bipolar: false },
    Control::Knob { id: "mix", cx: 150.0, cy: 210.0, r: 15.0, caption: "", bipolar: false },
];

/// 面板配色：米色底 + 深棕的强调色（原版 LA-2A 的喷漆与丝印）。
const PANEL: Color = Color::rgb(0xD9CBA8);
const ACCENT: Color = Color::rgb(0x6B4F2A);
const INK: Color = Color::rgb(0x3E2F1D);
const SUB_INK: Color = Color::rgb(0x7A6446);
const RULE: Color = Color::rgb(0xB49F78);
const VU_FACE: Color = Color::rgb(0xEFE6CB);
const VU_TICK: Color = Color::rgb(0x8A7150);

const TITLE: Font = Font::condensed(22, 0).bold();
const SUBTITLE: Font = Font::new(8).bold();
const NAMES: Font = Font::new(10).bold();
const TICKS: Font = Font::new(8);
const READ: Font = Font::new(10).bold();

/// VU 表的外框、指针轴与刻度半径。
const VU: Rect = Rect::new(292.0, 76.0, 110.0, 112.0);
const VU_PIVOT: (f32, f32) = (347.0, 174.0);
const VU_R: f32 = 56.0;
/// VU 的满刻度：20 dB 的增益衰减。
const VU_DB: f32 = 20.0;

pub const SPEC: &Spec = &Spec {
    name: "DS LA-2A",
    word: "LA-2A",
    about: "DS Studio's opto compressor",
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
    mark: Mark { x: 412.0, y: 244.0, anchor: 1.0, stacked: false },
    hint: None,
    labels: &[],
    text,
    parse,
    sound,
    paint: Some(paint),
    backdrop: Some(backdrop),
    accent: Some(ACCENT),
    brand: false,
    presets: &[],
    rings: false,
};

/// 米色面板：上亮下暗一点点的竖向渐变，底部一道深棕腰线。
fn backdrop(c: &mut Canvas, panel: Rect) {
    c.fill_rect_gradient(panel, PANEL.shade(0.05), PANEL.shade(-0.06), 0.0);
    c.fill_rect(Rect::new(0.0, panel.h - 3.0, panel.w, 3.0), PANEL.mix(ACCENT, 0.35));
}

/// 存进去的整数和给人看的文字的换算。
fn text(setting: usize, v: i32) -> String {
    match setting {
        GAIN => format!("{:.1}dB", v as f32 / 10.0),
        _ => format!("{v}%"),
    }
}

/// `text` 的逆：认 dB / % 后缀（大小写都认），也认不带后缀的纯数字，最后夹回范围。
fn parse(setting: usize, s: &str) -> Option<i32> {
    let t = s.trim();
    // 把尾巴上的单位字母和百分号一起去掉，剩下的当数字
    let t = t.trim_end_matches(|c: char| c.is_ascii_alphabetic() || c == '%').trim();
    let f: f32 = t.parse().ok()?;
    // 只有 Gain 是 0.1 dB 一格，其余按原值存
    let scaled = if setting == GAIN { f * 10.0 } else { f };
    let (lo, hi) = SETTINGS[setting].range;
    Some((scaled.round() as i32).clamp(lo, hi))
}

/// VU 指针的角度：0 dB 在最左（-50°），20 dB 在最右（+50°），0° 是正上方。
fn vu_angle(gr: f32) -> f32 {
    let n = (gr / VU_DB).clamp(0.0, 1.0);
    (n * 2.0 - 1.0) * 50f32.to_radians()
}

/// 左右声道的峰值，换成 dBFS（静音用 [`SILENT`] 兜底）。
fn peak_db(left: &[f32], right: &[f32]) -> f32 {
    let peak = left.iter().chain(right.iter()).fold(0.0f32, |m, &s| m.max(s.abs()));
    if peak > 0.0 { (20.0 * peak.log10()).max(SILENT) } else { SILENT }
}

struct La2aSound {
    dsp: dsp::Opto,
    v: [i32; 4],
    /// 音频线程写电平的通道（`SmallFx::initialize` 交进来）。
    meters: Option<Arc<Meters>>,
}

impl Sound for La2aSound {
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
            v[PEAK] as f64 / 100.0,     // % 换成 0..1
            v[GAIN] as f64 / 10.0,      // 存 0.1 dB，换成 dB
            v[EMPHASIS] as f64 / 100.0, // % 换成 0..1
            v[MIX] as f64 / 100.0,      // % 换成 0..1
        );
        if let Some(meters) = &self.meters {
            meters.set(self.dsp.reduction_db() as f32, input_peak, peak_db(left, right));
        }
    }
}

fn sound(rate: u32, v: &[i32]) -> Box<dyn Sound> {
    let mut s = La2aSound { dsp: dsp::Opto::new(rate as f64), v: [0; 4], meters: None };
    s.set_sample_rate(rate);
    s.v = std::array::from_fn(|i| SETTINGS[i].start);
    s.set(v);
    Box::new(s)
}

/// `Spec::paint`：标题、旋钮名字、右边的指针式 VU 表（0..20 dB 的 GR）。
fn paint(c: &mut Canvas, _area: Rect, _v: &[i32], levels: Levels) {
    // 标题：LA-2A + 原版那行小字。
    c.text(TITLE, 18.0, 8.0, ACCENT, "LA-2A");
    let tw = c.text_width(TITLE, "LA-2A");
    c.text(SUBTITLE, 18.0 + tw + 10.0, 18.0, SUB_INK, "LEVELING AMPLIFIER");
    c.fill_rect(Rect::new(18.0, 36.0, 254.0, 1.0), RULE);

    // 大旋钮的名字。
    for (cx, name) in [(96.0f32, "PEAK REDUCTION"), (214.0, "GAIN")] {
        let w = c.text_width(NAMES, name);
        c.text(NAMES, cx - w / 2.0, 46.0, SUB_INK, name);
    }
    // 小旋钮的名字。
    for (cx, name) in [(74.0f32, "EMPHASIS"), (150.0, "MIX")] {
        let w = c.text_width(TICKS, name);
        c.text(TICKS, cx - w / 2.0, 180.0, SUB_INK, name);
    }

    // VU 表名与表盘。
    c.text_center(TICKS, Rect::new(VU.x - 30.0, VU.y - 20.0, VU.w + 60.0, 12.0), ACCENT, "GAIN REDUCTION");
    c.fill_rrect(VU, 8.0, VU_FACE);
    c.stroke_rrect(VU, 8.0, 1.5, ACCENT);
    let (px, py) = VU_PIVOT;
    let gr = if levels.gr.is_finite() { levels.gr.clamp(0.0, VU_DB) } else { 0.0 };

    // 刻度：0..20 dB，每 1 dB 一小格，每 5 dB 写数字。
    for i in 0..=20 {
        let a = vu_angle(i as f32);
        let (s, k) = a.sin_cos();
        let (x0, y0) = (px + s * (VU_R - 6.0), py - k * (VU_R - 6.0));
        let (x1, y1) = (px + s * VU_R, py - k * VU_R);
        c.line(x0, y0, x1, y1, 1.0, VU_TICK);
        if i % 5 == 0 {
            let (tx, ty) = (px + s * (VU_R - 18.0), py - k * (VU_R - 18.0));
            let number = format!("{i}");
            let w = c.text_width(TICKS, &number);
            c.text(TICKS, tx - w / 2.0, ty - 5.0, VU_TICK, &number);
        }
    }

    // 指针：一条从轴心转出去的线段，角度由当前 GR 决定。
    let a = vu_angle(gr);
    let (s, k) = a.sin_cos();
    c.line(px, py, px + s * (VU_R - 2.0), py - k * (VU_R - 2.0), 2.0, ACCENT);
    c.fill_circle(px, py, 3.5, ACCENT);
    c.text(TICKS, VU.x + 8.0, VU.bottom() - 15.0, VU_TICK, "VU");

    // 表下的读数。
    let reading = format!("{gr:.1} dB");
    c.text_center(READ, Rect::new(VU.x - 20.0, VU.bottom() + 4.0, VU.w + 40.0, 14.0), INK, &reading);

    // 右下角补一行小字。
    let note = "OPTO / T4";
    let w = c.text_width(TICKS, note);
    c.text(TICKS, 402.0 - w, 236.0, SUB_INK, note);
}

pub struct DsLa2aKind;

impl Kind for DsLa2aKind {
    const SPEC: &'static Spec = SPEC;
    const CLAP_ID: &'static str = "org.openstudio.ds-la2a";
    const CLAP_DESCRIPTION: &'static str = "DS Studio's opto compressor";
    const CLAP_FEATURES: &'static [ClapFeature] =
        &[ClapFeature::AudioEffect, ClapFeature::Compressor];
    const VST3_CLASS_ID: [u8; 16] = *b"DSStudioLA2A0000";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] =
        &[Vst3SubCategory::Fx, Vst3SubCategory::Dynamics];
}

pub type DsLa2a = SmallFx<DsLa2aKind>;

#[cfg(not(feature = "linked"))]
nih_export_clap!(DsLa2a);
#[cfg(not(feature = "linked"))]
nih_export_vst3!(DsLa2a);
// 编进宿主里时用它（`linked`），和别的 ds 插件一样。
os_plugkit::linked_clap_entry!(DsLa2a);

#[cfg(test)]
mod tests {
    use super::*;

    /// 四个参数、四个旋钮，所有命中区都落在 420×256 的面板里。
    #[test]
    fn one_control_per_setting_and_every_control_is_inside_the_panel() {
        assert_eq!(SPEC.size, (420, 256));
        assert_eq!(SPEC.settings.len(), 4);
        assert_eq!(SPEC.controls.len(), SPEC.settings.len(), "控件数必须等于参数数");
        for control in SPEC.controls {
            match control {
                Control::Knob { id, cx, cy, r, .. } => {
                    assert!(cx - r - 3.0 >= 0.0 && cx + r + 3.0 <= 420.0, "{id} 横向出了面板");
                    assert!(cy - r - 3.0 >= 0.0 && cy + r + 3.0 <= 256.0, "{id} 纵向出了面板");
                    assert!(SPEC.settings.iter().any(|s| s.id == *id), "{id} 没有对应的参数");
                }
                _ => panic!("DS LA-2A 只应有旋钮控件"),
            }
        }
        for setting in SPEC.settings {
            assert!(SPEC.controls.iter().any(|c| c.id() == setting.id), "{} 没有对应控件", setting.id);
        }
    }

    /// 值文字和打字输入能来回对上。
    #[test]
    fn value_texts_and_typed_values() {
        assert_eq!(text(PEAK, 0), "0%");
        assert_eq!(text(PEAK, 100), "100%");
        assert_eq!(text(GAIN, -240), "-24.0dB");
        assert_eq!(text(GAIN, 0), "0.0dB");
        assert_eq!(text(GAIN, 240), "24.0dB");
        assert_eq!(text(EMPHASIS, 30), "30%");
        assert_eq!(text(MIX, 100), "100%");

        assert_eq!(parse(PEAK, "50%"), Some(50));
        assert_eq!(parse(PEAK, "50"), Some(50));
        assert_eq!(parse(GAIN, "-24dB"), Some(-240));
        assert_eq!(parse(GAIN, "-24 DB"), Some(-240));
        assert_eq!(parse(GAIN, "24.0dB"), Some(240));
        assert_eq!(parse(GAIN, "0 dB"), Some(0));
        assert_eq!(parse(EMPHASIS, "30 %"), Some(30));
        assert_eq!(parse(MIX, "100%"), Some(100));
        // 超范围的要夹回来
        assert_eq!(parse(GAIN, "-999"), Some(-240));
        assert_eq!(parse(PEAK, "999"), Some(100));
    }

    /// VU 指针：0 dB 在最左、20 dB 在最右，中间单调过去。
    #[test]
    fn the_vu_needle_sweeps_left_to_right() {
        assert!(vu_angle(0.0) < vu_angle(5.0));
        assert!(vu_angle(5.0) < vu_angle(20.0));
        assert!(vu_angle(10.0).abs() < 1e-6);
        assert!((vu_angle(-3.0) - vu_angle(0.0)).abs() < 1e-6);
        assert!((vu_angle(30.0) - vu_angle(20.0)).abs() < 1e-6);
    }
}
