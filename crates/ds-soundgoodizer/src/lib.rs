//! DS Soundgoodizer：用 `ds-kit` 重写的一键提亮 / 加厚增强器（FL Soundgoodizer 风格）。
//!
//! 三个参数没变：Amount 决定低频搁架提升与中高频激励的深度，Mode 改变低频分频点与高频混合比例，
//! Output 控制最终电平。DSP 内联在本 crate 的 [`dsp`] 模块里，不依赖 `ds-dsp`。
//!
//! 外观换成深蓝灰面板（#2E3440）+ 金色强调色（#D9A441）：左边大 Amount，右边 Output，
//! 中间一列 A/B/C/D 四个模式档位按钮，当前档用金色点亮。四个档位按钮画在 [`paint`] 里，
//! 正好盖住 `Control::Choice` 的四个命中行——点上去还是选中那一档。

mod dsp;

use ds_kit::{Card, Control, Kind, Levels, Mark, Setting, SmallFx, Sound, Spec};
use nih_plug::prelude::*;
use os_ui::kit::lemon::plug;
use os_ui::{Canvas, Color, Font, Rect};

/// Amount，0..100 %。
const AMOUNT: usize = 0;
/// Mode，0..3 对应 A/B/C/D。
const MODE: usize = 1;
/// Output，存 0.1 dB，即 -240..120 表示 -24.0..12.0 dB。
const OUTPUT: usize = 2;

/// Mode 的四个档名。
const MODE_NAMES: [&str; 4] = ["A", "B", "C", "D"];

/// 参数：Amount 0..100 %、Mode 0..3、Output -24..+12 dB（存 0.1 dB）。
const SETTINGS: [Setting; 3] = [
    Setting { id: "amount", name: "Amount", range: (0, 100), start: 50, magnet: None },
    Setting { id: "mode", name: "Mode", range: (0, 3), start: 0, magnet: None },
    Setting { id: "output", name: "Output", range: (-240, 120), start: 0, magnet: Some(0) },
];

/// 面板 420×256，一张通栏卡片。
const SIZE: (u32, u32) = (420, 256);

const CARDS: [Card; 1] =
    [Card { x0: 8.0, x1: 412.0, y0: 28.0, y1: 244.0, heading: "SOUNDGOODIZER" }];

/// 左 Amount 大旋钮，中 Mode 四档，右 Output 旋钮。
const CONTROLS: [Control; 3] = [
    Control::Knob { id: "amount", cx: 84.0, cy: 136.0, r: 38.0, caption: "", bipolar: false },
    Control::Choice { id: "mode", x: MODE_X, top: MODE_TOP, names: &MODE_NAMES },
    Control::Knob { id: "output", cx: 336.0, cy: 136.0, r: 30.0, caption: "", bipolar: true },
];

/// Mode 档位按钮：`Control::Choice` 每行 16 px 高，A/B/C/D 从 `MODE_TOP` 往下排。
///
/// [`paint`] 把按钮画成 `x - 8 .. x + 20 + 字宽`、`y .. y + 15` 的圆角块，正好盖住那四行
/// （左边多盖 6 px，是为了把框架的柠檬色小开关也盖掉）。
const MODE_X: f32 = 210.0;
const MODE_TOP: f32 = 106.0;
const MODE_ROW: f32 = 16.0;

/// 四个工厂预设：名字 + 三个整数，顺序同 [`SETTINGS`]。
const PRESETS: &[(&str, &[i32])] = &[
    ("Natural", &[40, 0, 0]),
    ("Loud", &[80, 1, 0]),
    ("Warm", &[60, 2, -10]),
    ("Bright", &[70, 3, 20]),
];

/// 面板配色：深蓝灰底 + 金色强调色。
const PANEL: Color = Color::rgb(0x2E3440);
const ACCENT: Color = Color::rgb(0xD9A441);
const SUB_INK: Color = Color::rgb(0x9FA8B4);
const DARK: Color = Color::rgb(0x2E3440);

const TITLE: Font = Font::new(10).bold();
const TICKS: Font = Font::new(8);

pub const SPEC: &Spec = &Spec {
    name: "DS Soundgoodizer",
    word: "SOUNDGOODIZER",
    about: "DS Studio's one-knob enhancer",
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

/// 深蓝灰面板：顶部略亮的竖向渐变。
fn backdrop(c: &mut Canvas, panel: Rect) {
    c.fill_rect_gradient(panel, PANEL.shade(0.05), PANEL.shade(-0.06), 0.0);
}

/// 每个参数的显示文字。
fn text(setting: usize, v: i32) -> String {
    match setting {
        AMOUNT => format!("{v}%"),
        MODE => MODE_NAMES.get(v.clamp(0, 3) as usize).copied().unwrap_or("A").to_owned(),
        OUTPUT => format!("{:+.1}dB", v as f32 / 10.0),
        _ => format!("{v}"),
    }
}

/// 把用户输入的文字解析回存储值。
fn parse(setting: usize, s: &str) -> Option<i32> {
    let t = s.trim();
    match setting {
        MODE => MODE_NAMES.iter().position(|n| n.eq_ignore_ascii_case(t)).map(|i| i as i32),
        _ => {
            let t = t.trim_end_matches("dB").trim_end_matches('%').trim();
            let f: f32 = t.parse().ok()?;
            // Output 存的是 0.1 dB 单位，Amount 是百分比原值。
            let scaled = match setting {
                OUTPUT => f * 10.0,
                _ => f,
            };
            let (lo, hi) = SETTINGS[setting].range;
            Some((scaled.round() as i32).clamp(lo, hi))
        }
    }
}

struct Sound2 {
    dsp: dsp::Soundgoodizer,
    v: [i32; 3],
}

impl Sound for Sound2 {
    fn set(&mut self, v: &[i32]) {
        for (i, slot) in self.v.iter_mut().enumerate() {
            if let Some(x) = v.get(i) {
                *slot = *x;
            }
        }
    }

    fn set_sample_rate(&mut self, rate: u32) {
        self.dsp.set_sample_rate(rate as f64);
        self.dsp.reset();
    }

    fn reset(&mut self) {
        self.dsp.reset();
    }

    fn process(&mut self, left: &mut [f32], right: &mut [f32]) {
        let v = self.v;
        self.dsp.process(
            left,
            right,
            v[AMOUNT] as f64 / 100.0,
            v[MODE],
            v[OUTPUT] as f64 / 10.0,
        );
    }
}

fn sound(rate: u32, v: &[i32]) -> Box<dyn Sound> {
    let mut s = Sound2 { dsp: dsp::Soundgoodizer::default(), v: [0; 3] };
    s.set_sample_rate(rate);
    s.v = std::array::from_fn(|i| SETTINGS[i].start);
    s.set(v);
    Box::new(s)
}

/// `Spec::paint`：旋钮名字 + 中间四个模式档位按钮（当前档金色高亮）。
fn paint(c: &mut Canvas, _area: Rect, v: &[i32], _levels: Levels) {
    for (cx, y, name) in [(84.0f32, 84.0f32, "AMOUNT"), (336.0, 88.0, "OUTPUT")] {
        let w = c.text_width(TITLE, name);
        c.text(TITLE, cx - w / 2.0, y, SUB_INK, name);
    }

    // 档位板：一圈深色凹槽，四个按钮排在里头。
    let plate = Rect::new(MODE_X - 14.0, MODE_TOP - 8.0, 52.0, 4.0 * MODE_ROW + 10.0);
    c.fill_rrect(plate, 6.0, plug::WELL);
    c.stroke_rrect(plate, 6.0, 1.0, plug::WELL_LINE);
    let label = "MODE";
    let w = c.text_width(TITLE, label);
    c.text(TITLE, plate.cx() - w / 2.0, plate.y - 16.0, SUB_INK, label);

    let mode = v.get(MODE).copied().unwrap_or(0).clamp(0, 3);
    for (i, name) in MODE_NAMES.iter().enumerate() {
        let y = MODE_TOP + MODE_ROW * i as f32;
        // 宽度正好盖住 Choice 的命中行；左边多 6 px，把柠檬小开关也遮住。
        let bw = 26.0 + c.text_width(TITLE, name) + 2.0;
        let r = Rect::new(MODE_X - 8.0, y, bw, 15.0);
        let on = mode == i as i32;
        if on {
            c.fill_rrect(r, 4.0, ACCENT);
        } else {
            c.fill_rrect(r, 4.0, plug::FIELD);
            c.stroke_rrect(r, 4.0, 1.0, ACCENT.with_alpha(110));
        }
        c.text_center(TITLE, r, if on { DARK } else { ACCENT }, name);
    }

    // 右下角一行小字：四个档位是低频分频点 / 高频混合比的不同组合。
    let note = "A/B/C/D";
    let w = c.text_width(TICKS, note);
    c.text(TICKS, 402.0 - w, 232.0, SUB_INK, note);
    // 大旋钮的数值由框架画在旋钮下面，这里不用再写一遍。
}

pub struct DsSoundgoodizerKind;

impl Kind for DsSoundgoodizerKind {
    const SPEC: &'static Spec = SPEC;
    const CLAP_ID: &'static str = "org.openstudio.ds-soundgoodizer";
    const CLAP_DESCRIPTION: &'static str = "DS Studio's one-knob enhancer";
    const CLAP_FEATURES: &'static [ClapFeature] = &[
        ClapFeature::AudioEffect,
        ClapFeature::Distortion,
        ClapFeature::Equalizer,
    ];
    const VST3_CLASS_ID: [u8; 16] = *b"DSSoundgoodizer0";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] = &[
        Vst3SubCategory::Fx,
        Vst3SubCategory::Distortion,
        Vst3SubCategory::Eq,
    ];
}

pub type DsSoundgoodizer = SmallFx<DsSoundgoodizerKind>;

#[cfg(not(feature = "linked"))]
nih_export_clap!(DsSoundgoodizer);
#[cfg(not(feature = "linked"))]
nih_export_vst3!(DsSoundgoodizer);
// 编进宿主里时用它（`linked`），和别的 ds 插件一样。
os_plugkit::linked_clap_entry!(DsSoundgoodizer);

#[cfg(test)]
mod tests {
    use super::*;

    /// 三个参数、三个控件；档位正好四档，旋钮都在卡片里。
    #[test]
    fn one_control_per_setting_and_the_mode_has_four_positions() {
        assert_eq!(SPEC.size, (420, 256));
        assert_eq!(SPEC.controls.len(), SETTINGS.len());
        for c in SPEC.controls {
            match c {
                Control::Knob { id, cx, cy, r, .. } => {
                    assert!(cx - r - 3.0 >= 8.0 && cx + r + 3.0 <= 412.0, "{id}");
                    assert!(cy - r - 3.0 >= 28.0 && cy + r + 3.0 <= 244.0, "{id}");
                }
                Control::Choice { id, names, .. } => {
                    assert_eq!(*id, "mode");
                    assert_eq!(names.len(), 4);
                    assert_eq!(*names, &MODE_NAMES[..]);
                }
                _ => panic!("DS Soundgoodizer 只应有旋钮和档位控件"),
            }
        }
        for setting in SPEC.settings {
            assert!(SPEC.controls.iter().any(|c| c.id() == setting.id), "{} 没有对应控件", setting.id);
        }
    }

    /// 值文字和打字输入能来回对上。
    #[test]
    fn value_texts_and_typed_values() {
        assert_eq!(text(AMOUNT, 50), "50%");
        assert_eq!(text(MODE, 0), "A");
        assert_eq!(text(MODE, 3), "D");
        assert_eq!(text(OUTPUT, 0), "+0.0dB");
        assert_eq!(text(OUTPUT, -240), "-24.0dB");
        assert_eq!(parse(MODE, "b"), Some(1));
        assert_eq!(parse(MODE, "D"), Some(3));
        assert_eq!(parse(AMOUNT, "50%"), Some(50));
        assert_eq!(parse(OUTPUT, "-12dB"), Some(-120));
    }

    /// 四个档位按钮正好盖住四个命中行。
    #[test]
    fn the_mode_buttons_line_up_with_the_choice_rows() {
        for i in 0..4 {
            let y = MODE_TOP + MODE_ROW * i as f32;
            assert!(y + 15.0 <= 244.0);
        }
        assert_eq!(MODE_TOP + MODE_ROW * 3.0, 154.0);
    }
}
