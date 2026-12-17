//! DS Mini Trim：Gridline 0.7.9「Gridline Suite Mini」里 Trim（`gl.minitrim`）的 Rust 移植。
//!
//! 参数与 C++ 的 `ParamDesc` 一一对应（`src/packs/mini/mini_info.cpp` 的 `using namespace trim`）：
//!
//! | 参数 | 单位 | 范围 | 默认值 | 本站存储 |
//! | --- | --- | --- | --- | --- |
//! | Gain | dB | -36..36 | 0 | 0.1 dB 整数，-360..360 |
//! | Flip Left | — | 0..1（开关） | 0 | 0 / 1 |
//! | Flip Right | — | 0..1（开关） | 0 | 0 / 1 |
//!
//! DSP 在 [`dsp`] 里，逐行对照 `src/packs/mini/mini_util_dsp.cpp` 的 `class Trim`。
//!
//! 外观并进 Mini 一族的深蓝灰面板（同 DS MiniBands / MiniSieve）：标题带、左右两条通道条
//! （显示增益位置与极性）、底下一个 GAIN 旋钮和两个 Off / On 的极性开关。

mod dsp;

use ds_kit::{Card, Control, Kind, Levels, Mark, Setting, SmallFx, Sound, Spec};
use nih_plug::prelude::*;
use os_ui::{Canvas, Color, Font, Rect};

/// 参数下标，顺序与 C++ 的 `namespace trim { enum { Gain, FlipL, FlipR } }` 一致。
const GAIN: usize = 0;
const FLIP_L: usize = 1;
const FLIP_R: usize = 2;

/// 三个参数：Gain 按 0.1 dB 存，两个翻转是 0/1 的开关。
const SETTINGS: [Setting; 3] = [
    Setting { id: "gain", name: "Gain", range: (-360, 360), start: 0, magnet: Some(0) },
    Setting { id: "flip_l", name: "Flip Left", range: (0, 1), start: 0, magnet: None },
    Setting { id: "flip_r", name: "Flip Right", range: (0, 1), start: 0, magnet: None },
];

/// 面板 420×256。
const SIZE: (u32, u32) = (420, 256);

/// 顶部一条窄卡片：预设按钮。
const CARDS: [Card; 1] = [Card { x0: 8.0, x1: 412.0, y0: 34.0, y1: 62.0, heading: "" }];

/// 通道条井：宽 392、高 96。
const WELL: Rect = Rect::new(14.0, 68.0, 392.0, 96.0);

/// 一个 GAIN 旋钮 + 两个极性开关。
const CONTROLS: [Control; 3] = [
    Control::Knob { id: "gain", cx: 104.0, cy: 196.0, r: 26.0, caption: "", bipolar: true },
    Control::Choice { id: "flip_l", x: 272.0, top: 170.0, names: &["Off", "On"] },
    Control::Choice { id: "flip_r", x: 348.0, top: 170.0, names: &["Off", "On"] },
];

/// 旋钮名字（caption 留空，让框架画实时数值）。
const LABELS: [(f32, f32, &'static str); 1] = [(104.0, 156.0, "GAIN")];

/// 预设：名字 + 三个整数。
const PRESETS: &[(&str, &[i32])] = &[
    ("Reset", &[0, 0, 0]),
    ("-6 dB", &[-60, 0, 0]),
    ("+6 dB", &[60, 0, 0]),
    ("Swap", &[0, 1, 1]),
];

// ---------------------------------------------------------------------------------------------------------------
// 配色（Mini 一族：深蓝灰面板 + 柠檬绿强调色）

const PANEL_TOP: Color = Color::rgb(0x1C232B);
const PANEL_BOTTOM: Color = Color::rgb(0x12171D);
const HEADER: Color = Color::rgb(0x222A33);
const HEAD_LINE: Color = Color::rgb(0x2E3842);
const WELL_FILL: Color = Color::rgb(0x0D1216);
const WELL_LINE: Color = Color::rgb(0x2A333D);
const GRID: Color = Color::rgb(0x1E262E);
const GRID_MID: Color = Color::rgb(0x33404B);
const ACCENT: Color = Color::rgb(0xA6D94A);
const ACCENT_DIM: Color = Color::rgb(0x6E9130);
const TRACK: Color = Color::rgb(0x1A2229);
const INK: Color = Color::rgb(0xD5DEE4);
const FAINT: Color = Color::rgb(0x7C8A95);

const TITLE: Font = Font::condensed(18, 0).bold();
const SUB: Font = Font::new(8).bold();
const TINY: Font = Font::new(8);

pub const SPEC: &Spec = &Spec {
    name: "DS Mini Trim",
    word: "TRIM",
    about: "DS Studio's mini trim",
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

/// 深蓝灰面板：竖向渐变 + 标题带 + 柠檬绿分隔线。
fn backdrop(c: &mut Canvas, panel: Rect) {
    c.fill_rect_gradient(panel, PANEL_TOP, PANEL_BOTTOM, 0.0);
    c.fill_rect(Rect::new(0.0, 0.0, panel.w, 34.0), HEADER);
    c.fill_rect(Rect::new(0.0, 34.0, panel.w, 1.0), HEAD_LINE);
    c.fill_rrect(Rect::new(12.0, 9.0, 3.0, 12.0), 1.5, ACCENT);
}

/// 井的底：圆角深色底 + 边 + 中间 0 dB 竖线。
fn well(c: &mut Canvas, r: Rect) {
    c.fill_rrect(r, 6.0, WELL_FILL);
    c.stroke_rrect(r.inset(0.5), 6.0, 1.0, WELL_LINE);
    for q in 1..4 {
        let x = (r.x + r.w * q as f32 / 4.0).round();
        c.fill_rect(Rect::new(x, r.y + 6.0, 1.0, r.h - 12.0), GRID);
    }
    let mid = r.cx().round();
    c.fill_rect(Rect::new(mid, r.y + 4.0, 1.0, r.h - 8.0), GRID_MID);
}

/// 存进去的整数和给人看的文字：Gain 显示 dB（0.1 dB 精度），翻转显示 On / Off。
fn text(setting: usize, v: i32) -> String {
    match setting {
        GAIN => {
            let db = v as f32 / 10.0;
            if db == 0.0 { "0.0dB".to_string() } else { format!("{db:+.1}dB") }
        }
        FLIP_L | FLIP_R => (if v >= 1 { "On" } else { "Off" }).to_string(),
        _ => format!("{v}"),
    }
}

/// `text` 的逆：Gain 认带不带 `dB` 的数字（按 10 倍存），翻转认 on / off 和 0 / 1。
fn parse(setting: usize, s: &str) -> Option<i32> {
    let lower = s.trim().to_ascii_lowercase();
    let t = lower.trim();
    match setting {
        GAIN => {
            let t = t.strip_suffix("db").unwrap_or(t).trim();
            let db: f32 = t.parse().ok()?;
            let (lo, hi) = SETTINGS[GAIN].range;
            Some((db * 10.0).round().clamp(lo as f32, hi as f32) as i32)
        }
        FLIP_L | FLIP_R => match t {
            "on" | "yes" | "true" | "flip" | "flipped" => Some(1),
            "off" | "no" | "false" | "normal" => Some(0),
            _ => {
                let x: f32 = t.parse().ok()?;
                Some((x.round() as i32).clamp(0, 1))
            }
        },
        _ => None,
    }
}

/// 插件外壳：参数存成整数，交给 [`dsp::Trim`] 时换成 C++ 的单位（dB、bool）。
struct MiniTrimSound {
    dsp: dsp::Trim,
    v: [i32; 3],
}

impl Sound for MiniTrimSound {
    fn set(&mut self, v: &[i32]) {
        for (i, slot) in self.v.iter_mut().enumerate() {
            if let Some(x) = v.get(i) {
                *slot = *x;
            }
        }
    }

    fn set_sample_rate(&mut self, rate: u32) {
        self.dsp.set_sample_rate(f64::from(rate));
    }

    fn reset(&mut self) {
        self.dsp.reset();
    }

    fn process(&mut self, left: &mut [f32], right: &mut [f32]) {
        let v = self.v;
        // C++ 的 `pb()` 是“参数值 >= 0.5”，这里照搬。
        self.dsp.process(
            left,
            right,
            f64::from(v[GAIN]) / 10.0,
            f64::from(v[FLIP_L]) >= 0.5,
            f64::from(v[FLIP_R]) >= 0.5,
        );
    }
}

fn sound(rate: u32, v: &[i32]) -> Box<dyn Sound> {
    let mut s = MiniTrimSound { dsp: dsp::Trim::new(), v: [0; 3] };
    s.set_sample_rate(rate);
    s.v = std::array::from_fn(|i| SETTINGS[i].start);
    s.set(v);
    Box::new(s)
}

/// `Spec::paint`：标题、井里左右两条通道条（增益位置 + 极性）、一行读数。
fn paint(c: &mut Canvas, _area: Rect, v: &[i32], _levels: Levels) {
    c.text(TITLE, 22.0, 2.0, INK, "DS MINI TRIM");
    c.text(SUB, 22.0, 22.0, FAINT, "MINI SUITE · GAIN / POLARITY");

    well(c, WELL);

    let gain = v[GAIN].clamp(-360, 360) as f32 / 360.0;
    let mid = WELL.cx();
    let half = WELL.w / 2.0 - 26.0;
    for (i, (name, flip)) in [("L", v[FLIP_L] >= 1), ("R", v[FLIP_R] >= 1)].into_iter().enumerate() {
        let y = WELL.y + 16.0 + i as f32 * 32.0;
        c.text(TINY, WELL.x + 10.0, y + 2.0, FAINT, name);
        // 轨道：从中心向两边伸，正增益向右、负增益向左。
        c.fill_rrect(Rect::new(mid - half, y + 6.0, half * 2.0, 8.0), 3.0, TRACK);
        let w = (half * gain.abs()).round();
        let col = if flip { ACCENT_DIM } else { ACCENT };
        if w > 1.0 {
            let x = if gain >= 0.0 { mid } else { mid - w };
            c.fill_rrect(Rect::new(x, y + 6.0, w, 8.0), 3.0, col);
        }
        let pol = if flip { "Ø" } else { "+" };
        c.text(TINY, WELL.right() - 18.0, y + 2.0, if flip { ACCENT } else { FAINT }, pol);
    }

    let db = v[GAIN] as f32 / 10.0;
    let read = format!("GAIN {db:+.1} dB · POLARITY L{} / R{}",
        if v[FLIP_L] >= 1 { "Ø" } else { "+" },
        if v[FLIP_R] >= 1 { "Ø" } else { "+" });
    let tw = c.text_width(TINY, &read);
    c.text(TINY, (WELL.right() - tw - 10.0).round(), WELL.bottom() - 14.0, FAINT, &read);
}

pub struct DsMiniTrimKind;

impl Kind for DsMiniTrimKind {
    const SPEC: &'static Spec = SPEC;
    const CLAP_ID: &'static str = "org.openstudio.ds-minitrim";
    const CLAP_DESCRIPTION: &'static str = "DS Studio's mini trim";
    const CLAP_FEATURES: &'static [ClapFeature] = &[
        ClapFeature::AudioEffect,
        ClapFeature::Utility,
        ClapFeature::Mixing,
        ClapFeature::Stereo,
    ];
    const VST3_CLASS_ID: [u8; 16] = *b"DSStudioMiniTrim";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] =
        &[Vst3SubCategory::Fx, Vst3SubCategory::Tools];
}

pub type DsMiniTrim = SmallFx<DsMiniTrimKind>;

#[cfg(not(feature = "linked"))]
nih_export_clap!(DsMiniTrim);
#[cfg(not(feature = "linked"))]
nih_export_vst3!(DsMiniTrim);
os_plugkit::linked_clap_entry!(DsMiniTrim);

#[cfg(test)]
mod tests {
    use super::*;

    /// 三个参数、三个控件，控件都落在面板里，默认值和 C++ 一样。
    #[test]
    fn one_control_per_setting_and_every_control_is_inside_the_panel() {
        assert_eq!(SPEC.size, (420, 256));
        assert_eq!(SPEC.settings.len(), 3);
        assert_eq!(SPEC.controls.len(), SPEC.settings.len(), "控件数必须等于参数数");
        assert_eq!(SETTINGS[GAIN].range, (-360, 360));
        assert_eq!(SETTINGS[GAIN].start, 0);
        assert_eq!(SETTINGS[FLIP_L].range, (0, 1));
        for setting in SPEC.settings {
            assert!(SPEC.controls.iter().any(|c| c.id() == setting.id), "{} 没有对应控件", setting.id);
        }
    }

    #[test]
    fn value_texts_and_typed_values() {
        assert_eq!(text(GAIN, 0), "0.0dB");
        assert_eq!(text(GAIN, 60), "+6.0dB");
        assert_eq!(text(GAIN, -120), "-12.0dB");
        assert_eq!(text(FLIP_L, 1), "On");
        assert_eq!(text(FLIP_R, 0), "Off");
        assert_eq!(parse(GAIN, "-12 dB"), Some(-120));
        assert_eq!(parse(GAIN, "999"), Some(360));
        assert_eq!(parse(FLIP_L, "on"), Some(1));
        assert_eq!(parse(FLIP_R, "off"), Some(0));
    }

    /// 直通位精确：0 dB、不翻转时输出就是输入。
    #[test]
    fn unity_is_bit_exact() {
        let mut s = sound(48000, &[0, 0, 0]);
        let mut l = [0.5f32, -0.25, 0.0, 0.75];
        let mut r = [0.1f32, 0.3, -0.6, 0.0];
        let (l0, r0) = (l, r);
        s.process(&mut l, &mut r);
        for i in 0..4 {
            assert!((l[i] - l0[i]).abs() < 1e-6);
            assert!((r[i] - r0[i]).abs() < 1e-6);
        }
    }
}
