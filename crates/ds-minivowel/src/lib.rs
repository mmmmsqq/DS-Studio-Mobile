//! DS Mini Vowel：DS Studio Mobile 的三共振峰元音滤波器，移植自 Gridline 0.7.9 mini pack 的
//! Vowel（`gl.minivowel`）。
//!
//! 参数范围与默认值照抄 C++ `mini_info.cpp` 的 `using namespace vowel`：
//!
//! | 参数 | 单位 | C++ 范围 | C++ 默认 | 本站存储 |
//! | --- | --- | --- | --- | --- |
//! | Open | % | 0..1 | 0.5 | 0..100，默认 50 |
//! | Front | % | 0..1 | 0.5 | 0..100，默认 50 |
//! | Sharpness | % | 0..1 | 0.5 | 0..100，默认 50 |
//! | Shift | st | -12..12 | 0 | -12..12，默认 0 |
//! | Mix | % | 0..1 | 1 | 0..100，默认 100 |
//!
//! 第六个参数是**元音档位**：把 `mini_info.cpp` 里 `gl.minivowel` 的五个工厂预设
//! （Ooh / Eee / Aah / Talk Box / Small Voice）搬成单选列表，外加一个 `Custom` 档。
//! `Custom` 时五个旋钮全部生效；选中某个元音时它按预设表给 Open / Front（Talk Box 另给
//! Sharpness、Small Voice 另给 Shift），其余参数仍由旋钮决定。
//!
//! 外观并进 Mini 一族的深蓝灰面板：左边一块共振峰响应井（三条峰 + 网格），右边元音档位列表，
//! 底下一排五个旋钮 OPEN / FRONT / SHARPNESS / SHIFT / MIX。

mod dsp;

use ds_kit::{Card, Control, Kind, Levels, Mark, Setting, SmallFx, Sound, Spec};
use nih_plug::prelude::*;
use os_ui::{Canvas, Color, Font, Rect};

/// Open：元音位置的一轴（张嘴程度），存 0..100 即 0..1。
const OPEN: usize = 0;
/// Front：元音位置的另一轴（舌头前后），存 0..100 即 0..1。
const FRONT: usize = 1;
/// Sharpness：共振峰的锐度，存 0..100 即 0..1。
const SHARPNESS: usize = 2;
/// Shift：整体移调（半音）。
const SHIFT: usize = 3;
/// Mix：干湿比，存 0..100 即 0..1，默认全湿。
const MIX: usize = 4;
/// 元音档位：0 = Custom（五个旋钮全生效），1..5 = C++ 的五个工厂预设。
const VOWEL: usize = 5;

/// 六个参数，前五个的顺序与 C++ `namespace vowel { enum { X, Y, Sharpness, Shift, Mix, Count }; }` 一致，
/// 第六个是档位。
const SETTINGS: [Setting; 6] = [
    Setting { id: "open", name: "Open", range: (0, 100), start: 50, magnet: None },
    Setting { id: "front", name: "Front", range: (0, 100), start: 50, magnet: None },
    Setting { id: "sharpness", name: "Sharpness", range: (0, 100), start: 50, magnet: None },
    Setting { id: "shift", name: "Shift", range: (-12, 12), start: 0, magnet: Some(0) },
    Setting { id: "mix", name: "Mix", range: (0, 100), start: 100, magnet: None },
    Setting { id: "vowel", name: "Vowel", range: (0, 5), start: 0, magnet: None },
];

/// 元音档位的名字，下标即参数值；顺序与 `mini_info.cpp` 的预设表一致。
const VOWEL_NAMES: [&str; 6] = ["Custom", "Ooh", "Eee", "Aah", "Talk Box", "Small Voice"];

/// C++ `mini_info.cpp` 里 `gl.minivowel` 的一个工厂预设（档位）。
///
/// C++ 的预设只列出它要改的参数：五个预设都给了 Open / Front，只有 Talk Box 另给 Sharpness、
/// Small Voice 另给 Shift。`None` 表示那一项沿用旋钮的值。
struct Preset {
    open: f64,
    front: f64,
    sharpness: Option<f64>,
    shift: Option<f64>,
}

/// 五个工厂预设，与 `mini_info.cpp` 的
/// `{"Ooh", ...}, {"Eee", ...}, {"Aah", ...}, {"Talk Box", ...}, {"Small Voice", ...}`
/// 一一对应。
static PRESETS: [Preset; 5] = [
    // Ooh: {X, 0.1}, {Y, 0.1}
    Preset { open: 0.1, front: 0.1, sharpness: None, shift: None },
    // Eee: {X, 0.1}, {Y, 0.95}
    Preset { open: 0.1, front: 0.95, sharpness: None, shift: None },
    // Aah: {X, 0.9}, {Y, 0.4}
    Preset { open: 0.9, front: 0.4, sharpness: None, shift: None },
    // Talk Box: {X, 0.6}, {Y, 0.6}, {Sharpness, 0.85}
    Preset { open: 0.6, front: 0.6, sharpness: Some(0.85), shift: None },
    // Small Voice: {X, 0.4}, {Y, 0.7}, {Shift, 7}
    Preset { open: 0.4, front: 0.7, sharpness: None, shift: Some(7.0) },
];

/// 面板 420×256。
const SIZE: (u32, u32) = (420, 256);

/// 顶部一条窄卡片：预设按钮。
const CARDS: [Card; 1] = [Card { x0: 8.0, x1: 412.0, y0: 34.0, y1: 62.0, heading: "" }];

/// 共振峰井：左边一块。
const WELL: Rect = Rect::new(14.0, 68.0, 256.0, 108.0);

/// 控制：元音档位列表在右，五个旋钮排一行。
const CONTROLS: [Control; 6] = [
    Control::Choice { id: "vowel", x: 290.0, top: 74.0, names: &VOWEL_NAMES },
    Control::Knob { id: "open", cx: 40.0, cy: 214.0, r: 21.0, caption: "", bipolar: false },
    Control::Knob { id: "front", cx: 120.0, cy: 214.0, r: 21.0, caption: "", bipolar: false },
    Control::Knob { id: "sharpness", cx: 200.0, cy: 214.0, r: 21.0, caption: "", bipolar: false },
    Control::Knob { id: "shift", cx: 280.0, cy: 214.0, r: 21.0, caption: "", bipolar: true },
    Control::Knob { id: "mix", cx: 360.0, cy: 214.0, r: 21.0, caption: "", bipolar: false },
];

/// 旋钮名字（caption 留空，让框架画实时数值）。
const LABELS: [(f32, f32, &'static str); 5] = [
    (40.0, 184.0, "OPEN"),
    (120.0, 184.0, "FRONT"),
    (200.0, 184.0, "SHARP"),
    (280.0, 184.0, "SHIFT"),
    (360.0, 184.0, "MIX"),
];

/// 四个工厂预设：名字 + 六个整数，顺序同 [`SETTINGS`]。
const FACTORY: &[(&str, &[i32])] = &[
    ("Custom", &[50, 50, 50, 0, 100, 0]),
    ("Ooh", &[50, 50, 50, 0, 100, 1]),
    ("Eee", &[50, 50, 50, 0, 100, 2]),
    ("Aah", &[50, 50, 50, 0, 100, 3]),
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
const INK: Color = Color::rgb(0xD5DEE4);
const FAINT: Color = Color::rgb(0x7C8A95);

const TITLE: Font = Font::condensed(18, 0).bold();
const SUB: Font = Font::new(8).bold();
const TINY: Font = Font::new(8);

pub const SPEC: &Spec = &Spec {
    name: "DS Mini Vowel",
    word: "VOWEL",
    about: "DS Studio's three-formant vowel filter",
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
    presets: FACTORY,
    rings: false,
};

/// 深蓝灰面板：竖向渐变 + 标题带 + 柠檬绿分隔线。
fn backdrop(c: &mut Canvas, panel: Rect) {
    c.fill_rect_gradient(panel, PANEL_TOP, PANEL_BOTTOM, 0.0);
    c.fill_rect(Rect::new(0.0, 0.0, panel.w, 34.0), HEADER);
    c.fill_rect(Rect::new(0.0, 34.0, panel.w, 1.0), HEAD_LINE);
    c.fill_rrect(Rect::new(12.0, 9.0, 3.0, 12.0), 1.5, ACCENT);
}

/// 井的底：圆角深色底 + 边 + 八竖四横网格。
fn well(c: &mut Canvas, r: Rect) {
    c.fill_rrect(r, 6.0, WELL_FILL);
    c.stroke_rrect(r.inset(0.5), 6.0, 1.0, WELL_LINE);
    for i in 1..8 {
        let x = (r.x + r.w * i as f32 / 8.0).round();
        c.fill_rect(Rect::new(x, r.y + 6.0, 1.0, r.h - 12.0), GRID);
    }
    for i in 1..4 {
        let y = (r.y + r.h * i as f32 / 4.0).round();
        c.fill_rect(Rect::new(r.x + 6.0, y, r.w - 12.0, 1.0), GRID);
    }
}

/// 存进去的整数和给人看的文字的换算。
fn text(setting: usize, v: i32) -> String {
    match setting {
        OPEN | FRONT | SHARPNESS | MIX => format!("{v}%"),
        SHIFT => {
            if v == 0 {
                "0st".to_owned()
            } else {
                format!("{v:+}st")
            }
        }
        VOWEL => VOWEL_NAMES
            .get(v.clamp(0, 5) as usize)
            .copied()
            .unwrap_or("Custom")
            .to_owned(),
        _ => format!("{v}"),
    }
}

/// 只留数字、小数点和正负号，其余（"%"、"st"）都丢掉。
fn number(s: &str) -> Option<f32> {
    let t: String = s
        .chars()
        .filter(|c| c.is_ascii_digit() || *c == '.' || *c == '-' || *c == '+')
        .collect();
    t.parse().ok()
}

/// `text` 的逆：档位认名字（大小写不敏感）也认序号，数值认 % / st 后缀和纯数字，最后夹回范围。
fn parse(setting: usize, s: &str) -> Option<i32> {
    let t = s.trim();
    if setting == VOWEL {
        if let Some(i) = VOWEL_NAMES.iter().position(|n| n.eq_ignore_ascii_case(t)) {
            return Some(i as i32);
        }
    }
    let f = number(t)?;
    let (lo, hi) = SETTINGS[setting].range;
    Some((f.round() as i32).clamp(lo, hi))
}

/// 把存着的六个整数变成本块要用的浮点参数：（open、front、sharpness、shift、mix）。
fn resolve(v: &[i32; 6]) -> (f64, f64, f64, f64, f64) {
    let preset = (v[VOWEL].max(0) as usize).checked_sub(1).and_then(|i| PRESETS.get(i));
    let open = preset.map_or(v[OPEN] as f64 / 100.0, |p| p.open);
    let front = preset.map_or(v[FRONT] as f64 / 100.0, |p| p.front);
    let sharpness = preset.and_then(|p| p.sharpness).unwrap_or(v[SHARPNESS] as f64 / 100.0);
    let shift = preset.and_then(|p| p.shift).unwrap_or(v[SHIFT] as f64);
    let mix = v[MIX] as f64 / 100.0;
    (open, front, sharpness, shift, mix)
}

struct VowelSound {
    dsp: dsp::Vowel,
    v: [i32; 6],
}

impl VowelSound {
    /// 把存着的参数推给 DSP：没有值变化时只是几个浮点比较，每块调一次也很便宜。
    fn push(&mut self) {
        let (open, front, sharpness, shift, mix) = resolve(&self.v);
        self.dsp.set(open, front, sharpness, shift, mix);
    }
}

impl Sound for VowelSound {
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

    fn process(&mut self, left: &mut [f32], right: &mut [f32]) {
        self.push();
        self.dsp.process(left, right);
    }
}

fn sound(rate: u32, v: &[i32]) -> Box<dyn Sound> {
    let mut s = VowelSound { dsp: dsp::Vowel::new(rate as f64), v: [0; 6] };
    s.set_sample_rate(rate);
    s.v = std::array::from_fn(|i| SETTINGS[i].start);
    s.set(v);
    s.push();
    Box::new(s)
}

/// `Spec::paint`：标题、共振峰响应井（三条峰 + 中心频率）、档位名与阅读行。
fn paint(c: &mut Canvas, _area: Rect, v: &[i32], _levels: Levels) {
    c.text(TITLE, 22.0, 2.0, INK, "DS MINI VOWEL");
    c.text(SUB, 22.0, 22.0, FAINT, "MINI SUITE · FORMANTS");

    well(c, WELL);

    let (open, front, sharpness, shift, _mix) = resolve(&std::array::from_fn(|i| v.get(i).copied().unwrap_or(SETTINGS[i].start)));
    // 三个共振峰的中心频率：Open 抬高 F1，Front 把 F2 拉远，Shift 整体移调。
    let ratio = 2f64.powf(shift / 12.0);
    let f1 = (250.0 + 550.0 * open) * ratio;
    let f2 = (700.0 + 1600.0 * front) * ratio;
    let f3 = (2400.0 + 600.0 * front) * ratio;
    let q = 1.0 + 6.0 * sharpness;

    let plot = Rect::new(WELL.x + 12.0, WELL.y + 14.0, WELL.w - 24.0, WELL.h - 34.0);
    // 对数频率轴 100 Hz..8 kHz。
    let x_of = |f: f64| plot.x + plot.w * (((f.max(100.0) as f32).log10() - 2.0) / (8000f32.log10() - 2.0)).clamp(0.0, 1.0);
    let mut pts = Vec::with_capacity(160);
    for i in 0..=160 {
        let f = 100.0 * 80f64.powf(i as f64 / 160.0);
        let mut mag = 0.0f64;
        for (fc, gain) in [(f1, 1.0), (f2, 0.8), (f3, 0.55)] {
            let d = (f / fc).ln() * q;
            mag += gain / (1.0 + d * d);
        }
        let y = plot.bottom() - (mag.min(1.6) / 1.6) as f32 * plot.h;
        pts.push((x_of(f), y));
    }
    c.polyline(&pts, 1.8, ACCENT);

    for f in [f1, f2, f3] {
        let x = x_of(f).round();
        c.fill_rect(Rect::new(x, WELL.y + 8.0, 1.0, WELL.h - 16.0), ACCENT_DIM.with_alpha(120));
    }

    let label = VOWEL_NAMES.get(v[VOWEL].clamp(0, 5) as usize).copied().unwrap_or("Custom");
    c.text(TINY, WELL.x + 8.0, WELL.y + 5.0, FAINT, label);
    let read = format!("F1 {f1:.0} · F2 {f2:.0} · F3 {f3:.0} Hz");
    let tw = c.text_width(TINY, &read);
    c.text(TINY, (WELL.right() - tw - 8.0).round(), WELL.bottom() - 12.0, FAINT, &read);
}

pub struct DsMiniVowelKind;

impl Kind for DsMiniVowelKind {
    const SPEC: &'static Spec = SPEC;
    const CLAP_ID: &'static str = "org.openstudio.ds-minivowel";
    const CLAP_DESCRIPTION: &'static str = "DS Studio's three-formant vowel filter";
    const CLAP_FEATURES: &'static [ClapFeature] = &[ClapFeature::AudioEffect, ClapFeature::Filter];
    const VST3_CLASS_ID: [u8; 16] = *b"DSMiniVowel00000";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] =
        &[Vst3SubCategory::Fx, Vst3SubCategory::Filter];
}

pub type DsMiniVowel = SmallFx<DsMiniVowelKind>;

#[cfg(not(feature = "linked"))]
nih_export_clap!(DsMiniVowel);
#[cfg(not(feature = "linked"))]
nih_export_vst3!(DsMiniVowel);
os_plugkit::linked_clap_entry!(DsMiniVowel);

#[cfg(test)]
mod tests {
    use super::*;

    /// 六个参数、六个控件，控件都在面板里。
    #[test]
    fn one_control_per_setting_and_the_controls_have_room() {
        assert_eq!(SPEC.size, (420, 256));
        assert_eq!(SPEC.controls.len(), SETTINGS.len());
        for c in SPEC.controls {
            if let Control::Knob { id, cx, cy, r, .. } = c {
                assert!(cx - r - 3.0 >= 8.0 && cx + r + 3.0 <= 412.0, "{id}");
                assert!(cy - r - 3.0 >= 28.0 && cy + r + 3.0 <= 244.0, "{id}");
            }
        }
        for setting in SPEC.settings {
            assert!(SPEC.controls.iter().any(|c| c.id() == setting.id), "{} 没有对应控件", setting.id);
        }
    }

    #[test]
    fn value_texts_and_typed_values() {
        assert_eq!(text(OPEN, 50), "50%");
        assert_eq!(text(SHIFT, 0), "0st");
        assert_eq!(text(SHIFT, -3), "-3st");
        assert_eq!(text(VOWEL, 3), "Aah");
        assert_eq!(parse(VOWEL, "talk box"), Some(4));
        assert_eq!(parse(OPEN, "75%"), Some(75));
        assert_eq!(parse(SHIFT, "+7st"), Some(7));
    }

    /// 选中元音档位时，Open / Front 跟着预设走；Custom 时用旋钮值。
    #[test]
    fn presets_override_what_they_list() {
        let (open, front, ..) = resolve(&[50, 50, 50, 0, 100, 2]);
        assert!((open - 0.1).abs() < 1e-9);
        assert!((front - 0.95).abs() < 1e-9);
        let (open, front, ..) = resolve(&[50, 50, 50, 0, 100, 0]);
        assert!((open - 0.5).abs() < 1e-9);
        assert!((front - 0.5).abs() < 1e-9);
    }
}
