//! DS Retro Color：DS Studio Mobile 的复古着色器（饱和 + 位深压碎 + tilt 音色 + 底噪）。DSP 内联在
//! 本 crate 的 [`dsp`]，不碰 `ds-dsp`。
//!
//! 五个旋钮：Drive 把输入推进 tanh 前级（增益 1 + 6 × drive/100），Crush 把位深从 16 bit 压到
//! 4 bit（量化步长 2^-bits），Tone 在一阶低通与互补的一阶高通之间调比例，Noise 加一点 LCG 底噪，
//! Mix 是干湿比。细节见 [`dsp::RetroColor`]。
//!
//! 界面是棕褐色的老式机架：顶上 34 px 标题带（锈橙左竖条 + 一条锈橙分隔线），下面是 34..62 的
//! 预设条（Lo-Fi / Warm Tape / Bitcrush / Radio），中间一块近黑的井画一段两周期的正弦——淡色的
//! 是原信号，锈橙色的阶梯是前级 + 位深量化之后的样子，右上角标当前的 `{bits} bit`；最底下一行
//! 五个旋钮，数值由框架画在旋钮下面。

mod dsp;

use std::f64::consts::TAU;

use ds_kit::{Card, Control, Kind, Levels, Mark, Setting, SmallFx, Sound, Spec};
use nih_plug::prelude::*;
use os_ui::{Canvas, Color, Font, Rect};

/// 参数下标：顺序固定（保存状态按顺序读）。
const DRIVE: usize = 0;
const TONE: usize = 1;
const CRUSH: usize = 2;
const NOISE: usize = 3;
const MIX: usize = 4;

/// 五个设置，都是 0..100 的百分数：前级饱和、明暗、位深压碎、底噪、干湿比。
const SETTINGS: [Setting; 5] = [
    Setting { id: "drive", name: "Drive", range: (0, 100), start: 30, magnet: Some(0) },
    Setting { id: "tone", name: "Tone", range: (0, 100), start: 50, magnet: None },
    Setting { id: "crush", name: "Crush", range: (0, 100), start: 20, magnet: Some(0) },
    Setting { id: "noise", name: "Noise", range: (0, 100), start: 10, magnet: Some(0) },
    Setting { id: "mix", name: "Mix", range: (0, 100), start: 100, magnet: Some(100) },
];

/// 面板 420×256：标题带 0..34、预设条 34..62、井 72..160、旋钮名字 176、旋钮 190..222。
const SIZE: (u32, u32) = (420, 256);

/// 预设条：一张空标题的窄卡片，四个预设按钮画在它顶部（框架的预设条就画在第一张卡片上）。
const CARDS: [Card; 1] = [Card { x0: 8.0, x1: 412.0, y0: 34.0, y1: 62.0, heading: "" }];

/// 中间那块波形井：宽 392、高 88。
const WELL: Rect = Rect::new(14.0, 72.0, 392.0, 88.0);

/// 井里画波形的那块：左右各留 10 px，上面留给「SIGNAL / N bit」那行小字，下面留 10 px。
const PLOT: Rect = Rect::new(24.0, 90.0, 372.0, 60.0);

/// 井里取多少个采样点画波形（每 2 px 一个）。
const WAVE_POINTS: usize = 186;

/// 井里正弦的振幅（像素）：上下各留 10 px 不贴边。
const WAVE_AMP: f32 = 20.0;

/// 标题带的高度。
const HEAD_H: f32 = 34.0;

/// 一行五个旋钮：cy = 206、r = 16，名字画在 176。
const KNOB_Y: f32 = 206.0;
const KNOB_R: f32 = 16.0;
const KNOB_X: [f32; 5] = [50.0, 135.0, 220.0, 305.0, 380.0];
const LABEL_Y: f32 = 176.0;

/// 五个旋钮，id 顺序同 [`SETTINGS`]。
const CONTROLS: [Control; 5] = [
    Control::Knob { id: "drive", cx: KNOB_X[0], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "tone", cx: KNOB_X[1], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "crush", cx: KNOB_X[2], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "noise", cx: KNOB_X[3], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "mix", cx: KNOB_X[4], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: false },
];

/// 旋钮名字（caption 留空，好让框架把实时数值画在旋钮下面）。
const LABELS: [(f32, f32, &'static str); 5] = [
    (KNOB_X[0], LABEL_Y, "DRIVE"),
    (KNOB_X[1], LABEL_Y, "TONE"),
    (KNOB_X[2], LABEL_Y, "CRUSH"),
    (KNOB_X[3], LABEL_Y, "NOISE"),
    (KNOB_X[4], LABEL_Y, "MIX"),
];

// ---------------------------------------------------------------------------------------------------------------
// 配色：棕褐面板 + 锈橙强调色

/// 面板底色：棕褐的竖向渐变。
const PANEL_TOP: Color = Color::rgb(0x2A211A);
const PANEL_BOTTOM: Color = Color::rgb(0x17120E);
/// 标题带：比面板亮一档。
const HEAD: Color = Color::rgb(0x34291F);
/// 波形井的底、边框与网格。
const WELL_BG: Color = Color::rgb(0x120E0A);
const WELL_LINE: Color = Color::rgb(0x2E2419);
const GRID: Color = Color::rgb(0x3A2E22);
/// 强调色：锈橙（左竖条、分隔线、标题、阶梯波形、位深读数）。
const ACCENT: Color = Color::rgb(0xD9824A);
/// 面板上的亮字 / 淡字。
const INK: Color = Color::rgb(0xE8DCCB);
const DIM: Color = Color::rgb(0x93816D);

const TITLE: Font = Font::new(12).bold();
const SUB: Font = Font::new(7).bold();
const TINY: Font = Font::new(7);

/// 四个工厂预设：名字 + 五个整数，顺序同 [`SETTINGS`]（drive, tone, crush, noise, mix）。
const PRESETS: &[(&str, &[i32])] = &[
    ("Lo-Fi", &[40, 40, 60, 20, 100]),
    ("Warm Tape", &[30, 30, 10, 15, 100]),
    ("Bitcrush", &[50, 60, 90, 0, 100]),
    ("Radio", &[70, 20, 40, 40, 100]),
];

pub const SPEC: &Spec = &Spec {
    name: "DS Retro Color",
    word: "RETRO COLOR",
    about: "DS Studio's retro color",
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
    mark: Mark { x: 412.0, y: 250.0, anchor: 1.0, stacked: false },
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

/// `Spec::backdrop`：棕褐渐变 + 34 px 标题带 + 下缘一条锈橙分隔线 + 左边一条竖条。
fn backdrop(c: &mut Canvas, panel: Rect) {
    c.fill_rect_gradient(panel, PANEL_TOP, PANEL_BOTTOM, 0.0);
    // 标题带：亮一档的横条，下缘一条锈橙细线收边。
    c.fill_rect(Rect::new(0.0, 0.0, panel.w, HEAD_H), HEAD);
    c.fill_rect(Rect::new(0.0, HEAD_H - 1.0, panel.w, 1.0), ACCENT.with_alpha(90));
    // 老式机架的左棱：一条贯穿面板的锈橙竖条。
    c.fill_rect(Rect::new(0.0, 0.0, 3.0, panel.h), ACCENT.with_alpha(80));
}

/// 存进去的整数和给人看的文字换算：五个参数都是 0..100 的百分数。
fn text(_setting: usize, v: i32) -> String {
    format!("{v}%")
}

/// `text` 的逆：认 `%` 后缀和裸数字，越界夹回范围；认不出的输入不猜。
fn parse(setting: usize, s: &str) -> Option<i32> {
    let t = s.trim().trim_end_matches('%').trim();
    let f: f64 = t.parse().ok()?;
    if !f.is_finite() {
        return None;
    }
    let (lo, hi) = SETTINGS.get(setting)?.range;
    Some((f.round() as i32).clamp(lo, hi))
}

/// 位深：16 → 4，随 crush 线性往下掉（和 [`dsp`] 里的 `bits_of` 同一个式子）。
fn bits_of(crush: i32) -> f64 {
    let c = crush.clamp(0, 100) as f64;
    16.0 - c / 100.0 * 12.0
}

/// 井里画的处理结果：前级 tanh + 位深量化，和 [`dsp::RetroColor`] 的前两级一致（tilt 与底噪不画）。
fn shaped(v: &[i32], x: f64) -> f32 {
    let drive = v.get(DRIVE).copied().unwrap_or(30).clamp(0, 100) as f64;
    let crush = v.get(CRUSH).copied().unwrap_or(20);
    let gain = 1.0 + 6.0 * drive / 100.0;
    let step = (-bits_of(crush)).exp2();
    let y = (gain * x).tanh();
    ((y / step).round() * step) as f32
}

/// 井：圆角近黑底、一像素边、八竖三横的暗网格。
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

/// 井里的两个周期正弦：淡色的原信号，叠上锈橙的前级 + 量化之后的曲线。
///
/// 坐标一律给浮点、不取整：面板卡片会按窗口宽度放大，取整过的点放大之后就是一级级的方台阶。
/// 量化本身只在 CRUSH 很大时才看得出来（13 bit 一格不到 0.0001，肉眼没有），所以这里直接连点，
/// 不再人为画「保持上一级再竖直跳」的台阶。
fn wave(c: &mut Canvas, v: &[i32]) {
    let cy = PLOT.cy();
    // 零线。
    c.fill_rect(Rect::new(PLOT.x, cy.round(), PLOT.w, 1.0), GRID);

    let mut dry = Vec::with_capacity(WAVE_POINTS + 1);
    let mut wet = Vec::with_capacity(WAVE_POINTS + 1);
    for i in 0..=WAVE_POINTS {
        let t = i as f32 / WAVE_POINTS as f32;
        let x = PLOT.x + PLOT.w * t;
        let s = (TAU * 2.0 * t as f64).sin();
        dry.push((x, cy - WAVE_AMP * s as f32));
        wet.push((x, cy - WAVE_AMP * shaped(v, s)));
    }
    c.polyline(&dry, 1.0, DIM.with_alpha(100));
    c.polyline(&wet, 3.0, ACCENT.with_alpha(26));
    c.polyline(&wet, 1.5, ACCENT);
}

/// `Spec::paint`：标题、副标题、波形井（网格 + 原信号 + 阶梯 + `{bits} bit` 读数）。
fn paint(c: &mut Canvas, _area: Rect, v: &[i32], _levels: Levels) {
    c.text(TITLE, 18.0, 6.0, ACCENT, "DS RETRO COLOR");
    let tw = c.text_width(TITLE, "DS RETRO COLOR");
    c.text(SUB, (18.0 + tw + 8.0).round(), 12.0, DIM, "DRIVE · CRUSH · NOISE");

    well(c, WELL);
    // 井顶一行：左边画的是什么，右边当前的位深。
    c.text(TINY, WELL.x + 9.0, WELL.y + 5.0, DIM, "SIGNAL");
    let crush = v.get(CRUSH).copied().unwrap_or(20);
    let bits = format!("{:.0} bit", bits_of(crush));
    c.text_right(TINY, WELL.right() - 9.0, WELL.y + 5.0, ACCENT, &bits);

    wave(c, v);

    // 井底一行读数：三个主要旋钮的值。
    let drive = v.get(DRIVE).copied().unwrap_or(30);
    let tone = v.get(TONE).copied().unwrap_or(50);
    let read = format!("DRIVE {drive}% · TONE {tone}% · CRUSH {crush}%");
    c.text(TINY, WELL.x + 9.0, WELL.bottom() - 13.0, INK, &read);
}

struct RetroSound {
    dsp: dsp::RetroColor,
    v: [i32; 5],
}

impl Sound for RetroSound {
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
        let v = self.v;
        self.dsp.process(
            left,
            right,
            v[DRIVE] as f64,
            v[TONE] as f64,
            v[CRUSH] as f64,
            v[NOISE] as f64,
            v[MIX] as f64,
        );
    }
}

fn sound(rate: u32, v: &[i32]) -> Box<dyn Sound> {
    let mut s = RetroSound { dsp: dsp::RetroColor::new(rate as f64), v: [0; 5] };
    s.v = std::array::from_fn(|i| SETTINGS[i].start);
    s.set(v);
    Box::new(s)
}

pub struct DsRetroColorKind;

impl Kind for DsRetroColorKind {
    const SPEC: &'static Spec = SPEC;
    const CLAP_ID: &'static str = "org.openstudio.ds-retro-color";
    const CLAP_DESCRIPTION: &'static str = "DS Studio's retro color";
    const CLAP_FEATURES: &'static [ClapFeature] = &[ClapFeature::AudioEffect];
    const VST3_CLASS_ID: [u8; 16] = *b"DSStudioRetro000";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] = &[Vst3SubCategory::Fx];
}

pub type DsRetroColor = SmallFx<DsRetroColorKind>;

#[cfg(not(feature = "linked"))]
nih_export_clap!(DsRetroColor);
#[cfg(not(feature = "linked"))]
nih_export_vst3!(DsRetroColor);
os_plugkit::linked_clap_entry!(DsRetroColor);

#[cfg(test)]
mod tests {
    use super::*;

    /// 五个参数、五个控件，一个参数正好一个控件；四个预设都写全了五个值且在范围里。
    #[test]
    fn one_control_per_setting() {
        assert_eq!(SPEC.settings.len(), 5);
        assert_eq!(SPEC.controls.len(), SETTINGS.len(), "控件数必须等于参数数");
        assert_eq!(SPEC.labels.len(), SETTINGS.len(), "每个旋钮一个名字");
        for setting in SPEC.settings {
            assert!(SPEC.controls.iter().any(|c| c.id() == setting.id), "{} 没有对应控件", setting.id);
        }
        // 控件顺序也照参数顺序排，保存状态按顺序读；名字和旋钮一一对应、x 也对上。
        for (i, control) in SPEC.controls.iter().enumerate() {
            assert_eq!(control.id(), SETTINGS[i].id, "第 {i} 个控件不是 {}", SETTINGS[i].id);
        }
        for (control, &(cx, _, name)) in SPEC.controls.iter().zip(SPEC.labels.iter()) {
            match control {
                Control::Knob { cx: kx, .. } => assert_eq!(*kx, cx, "{name} 的名字没对准旋钮"),
                _ => panic!("DS Retro Color 只有旋钮"),
            }
        }
        // 预设：四个，每个五个值，都在参数范围里。
        assert_eq!(SPEC.presets.len(), 4);
        for (name, values) in SPEC.presets {
            assert_eq!(values.len(), SETTINGS.len(), "{name} 少写了参数");
            for (i, &v) in values.iter().enumerate() {
                let (lo, hi) = SETTINGS[i].range;
                assert!((lo..=hi).contains(&v), "{name} 的 {} 越界：{v}", SETTINGS[i].id);
            }
        }
    }

    /// 所有旋钮（连 3 px 命中区）都在 420×256 面板里，不压预设条、不压井、不压名字。
    #[test]
    fn every_control_stays_inside_the_panel() {
        assert_eq!(SPEC.size, (420, 256));
        let (w, h) = (SIZE.0 as f32, SIZE.1 as f32);

        // 预设条在标题带下面，井在预设条下面、名字上面。
        assert_eq!(SPEC.cards.len(), 1, "预设条一张卡片");
        assert!(CARDS[0].y0 >= HEAD_H, "预设条压到了标题带");
        assert!(WELL.y >= CARDS[0].y1, "井压到了预设条");
        assert!(WELL.bottom() < LABEL_Y, "井压到了旋钮名字");
        assert_eq!(WELL.right(), w - 14.0);
        assert!(PLOT.x > WELL.x && PLOT.right() < WELL.right(), "波形出了井");
        assert!(PLOT.y > WELL.y && PLOT.bottom() < WELL.bottom(), "波形出了井");

        for control in SPEC.controls {
            match control {
                Control::Knob { id, cx, cy, r, .. } => {
                    let (l, rr) = (*cx - *r - 3.0, *cx + *r + 3.0);
                    let (t, b) = (*cy - *r - 3.0, *cy + *r + 3.0);
                    assert!(l >= 8.0 && rr <= w - 8.0, "{id} 的左右出了面板：{l}..{rr}");
                    assert!(t >= CARDS[0].y1 && b <= h - 12.0, "{id} 的上下出了面板：{t}..{b}");
                    assert!(t >= LABEL_Y + 10.0, "{id} 压到了自己的名字");
                }
                _ => panic!("DS Retro Color 只有旋钮"),
            }
        }

        // 名字都在井与旋钮之间那条带里，横向不出面板。
        for &(cx, top, name) in SPEC.labels {
            assert!(cx >= 8.0 && cx <= w - 8.0, "{name} 的名字出了面板");
            assert!(top >= WELL.bottom() && top + 10.0 <= KNOB_Y - KNOB_R, "{name} 的名字没地方放");
        }
    }

    /// 值文字和打字输入能来回对上，越界夹回范围，认不出的不猜。
    #[test]
    fn values_round_trip_through_text() {
        assert_eq!(text(DRIVE, 30), "30%");
        assert_eq!(text(MIX, 100), "100%");
        // 每个参数的默认值、两端都原样往返。
        for (i, setting) in SETTINGS.iter().enumerate() {
            assert_eq!(parse(i, &text(i, setting.start)), Some(setting.start), "{} 的默认值", setting.id);
            for v in [setting.range.0, setting.range.1] {
                assert_eq!(parse(i, &text(i, v)), Some(v), "{} 的 {v}", setting.id);
            }
        }
        assert_eq!(parse(CRUSH, " 60 % "), Some(60));
        assert_eq!(parse(NOISE, "10"), Some(10));
        assert_eq!(parse(DRIVE, "-5"), Some(0));
        assert_eq!(parse(MIX, "200"), Some(100));
        assert_eq!(parse(DRIVE, ""), None);
        assert_eq!(parse(DRIVE, "abc"), None);
        assert_eq!(parse(DRIVE, "NaN"), None);
    }
}
