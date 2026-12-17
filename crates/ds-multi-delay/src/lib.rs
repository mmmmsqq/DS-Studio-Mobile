//! DS Multi Delay：DS Studio 的三抽头立体声延迟。DSP 在 [`dsp`] 里，外壳、参数和界面走 `ds-kit` 的
//! `SmallFx`。
//!
//! 七个参数：Time（20..1200 ms）、Tap 1 / 2 / 3（相对 Time 的 25..200%）、Feedback（0..80%）、
//! Spread（0..100%）和 Mix（0..100%）。三个抽头分别靠左 / 中 / 右，Spread 用等功率声像把它们拉开；
//! 抽头 1 靠左、抽头 3 靠右、抽头 2 居中。
//!
//! 界面照 DS Echo 那套深蓝黑面板：竖向渐变、稍亮的标题带、一块近黑的抽头井。井里一条时间轴加三根竖条，
//! 高度跟 Tap 的百分比走、左右位置跟 Spread 走，颜色由深到浅；井底一行 `T1 50% · T2 100% · T3 150%`
//! 读数。井的下沿正好是第一排旋钮的名字行，而 `Spec::paint` 是在控件之后画的——整块井如果都在 `paint`
//! 里填，会把名字盖住，所以井的底色 / 边框 / 网格放在 [`backdrop`]，井里的内容仍由 [`paint`] 画。

mod dsp;

use ds_kit::{Card, Control, Kind, Levels, Mark, Setting, SmallFx, Sound, Spec};
use nih_plug::prelude::*;
use os_ui::{Canvas, Color, Font, Rect};

/// 参数下标（顺序固定，保存状态按这个顺序读）。
const TIME: usize = 0;
const TAP1: usize = 1;
const TAP2: usize = 2;
const TAP3: usize = 3;
const FEEDBACK: usize = 4;
const SPREAD: usize = 5;
const MIX: usize = 6;

/// 七个设置：时间（毫秒）、三个抽头（Time 的百分比）、反馈 / 展开 / 干湿比（百分比）。
const SETTINGS: [Setting; 7] = [
    Setting { id: "time", name: "Time", range: (20, 1200), start: 300, magnet: None },
    Setting { id: "tap1", name: "Tap 1", range: (25, 200), start: 50, magnet: None },
    Setting { id: "tap2", name: "Tap 2", range: (25, 200), start: 100, magnet: None },
    Setting { id: "tap3", name: "Tap 3", range: (25, 200), start: 150, magnet: None },
    Setting { id: "feedback", name: "Feedback", range: (0, 80), start: 30, magnet: None },
    Setting { id: "spread", name: "Spread", range: (0, 100), start: 50, magnet: None },
    Setting { id: "mix", name: "Mix", range: (0, 100), start: 35, magnet: None },
];

/// 面板 420×256。
const SIZE: (u32, u32) = (420, 256);

/// 顶部一条窄卡片放预设按钮；面板其余部分由 [`backdrop`] 与 [`paint`] 自绘。
const CARDS: [Card; 1] = [Card { x0: 8.0, x1: 412.0, y0: 34.0, y1: 62.0, heading: "" }];

/// 抽头井：整块面板宽的近黑井（时间轴 + 三根抽头竖条 + 底部读数）。
const WELL: Rect = Rect::new(14.0, 72.0, 392.0, 88.0);

/// 标题带的高度。
const HEAD_H: f32 = 34.0;

/// 七个旋钮排两行：第一行四个（Time / Tap 1 / Tap 2 / Tap 3，cy = 172），第二行三个
/// （Feedback / Spread / Mix，cy = 226），半径都是 18。
const KNOB_R: f32 = 18.0;
const ROW1_Y: f32 = 176.0;
const ROW2_Y: f32 = 218.0;
const ROW1_X: [f32; 4] = [60.0, 160.0, 260.0, 360.0];
const ROW2_X: [f32; 3] = [110.0, 210.0, 310.0];

/// 控件数与参数数相同：七个旋钮。
const CONTROLS: [Control; 7] = [
    Control::Knob { id: "time", cx: ROW1_X[0], cy: ROW1_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "tap1", cx: ROW1_X[1], cy: ROW1_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "tap2", cx: ROW1_X[2], cy: ROW1_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "tap3", cx: ROW1_X[3], cy: ROW1_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "feedback", cx: ROW2_X[0], cy: ROW2_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "spread", cx: ROW2_X[1], cy: ROW2_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "mix", cx: ROW2_X[2], cy: ROW2_Y, r: KNOB_R, caption: "", bipolar: false },
];

/// 旋钮名字（旋钮的 caption 留空，好让框架把实时数值画在旋钮下面）：各自在旋钮上方 14 px。
const LABELS: [(f32, f32, &'static str); 7] = [
    (ROW1_X[0], ROW1_Y - KNOB_R - 14.0, "TIME"),
    (ROW1_X[1], ROW1_Y - KNOB_R - 14.0, "TAP 1"),
    (ROW1_X[2], ROW1_Y - KNOB_R - 14.0, "TAP 2"),
    (ROW1_X[3], ROW1_Y - KNOB_R - 14.0, "TAP 3"),
    (ROW2_X[0], ROW2_Y - KNOB_R - 14.0, "FEEDBACK"),
    (ROW2_X[1], ROW2_Y - KNOB_R - 14.0, "SPREAD"),
    (ROW2_X[2], ROW2_Y - KNOB_R - 14.0, "MIX"),
];

/// 四个工厂预设：名字 + 七个整数，顺序同 [`SETTINGS`]。
const PRESETS: &[(&str, &[i32])] = &[
    ("Quarter", &[500, 50, 100, 150, 30, 50, 35]),
    ("Triplet", &[333, 33, 66, 100, 25, 60, 30]),
    ("Slap Stack", &[120, 100, 140, 180, 20, 20, 25]),
    ("Dub Wide", &[400, 75, 150, 200, 55, 100, 45]),
];

// ---------------------------------------------------------------------------------------------------------------
// 配色（DS Echo 那套深蓝黑 + 青绿）

/// 面板底色：深蓝黑的竖向渐变。
const PANEL_TOP: Color = Color::rgb(0x15222A);
const PANEL_BOTTOM: Color = Color::rgb(0x0E161C);
/// 标题带：比面板亮一档。
const HEAD: Color = Color::rgb(0x1A2A33);
/// 抽头井的底、边框与网格。
const WELL_BG: Color = Color::rgb(0x0A1116);
const GRID: Color = Color::rgb(0x22333D);
/// 强调色：青绿（旋钮弧线、数值、标题上的小竖条、最亮的抽头）。
const ACCENT: Color = Color::rgb(0x6FD6C8);
/// 抽头竖条由深到浅：抽头 1 最深、抽头 3 最亮。
const TAP_DEEP: Color = Color::rgb(0x2F6F68);
const TAP_MID: Color = Color::rgb(0x4AA79C);
const TAP_TOP: Color = Color::rgb(0xA9EFE5);
/// 面板上的亮字 / 淡字。
const INK: Color = Color::rgb(0xD6E2E6);
const DIM: Color = Color::rgb(0x7C8E96);

const TITLE: Font = Font::condensed(18, 0).bold();
const SUB: Font = Font::new(8).bold();
const SMALL: Font = Font::new(9).bold();
const TINY: Font = Font::new(7);

pub const SPEC: &Spec = &Spec {
    name: "DS Multi Delay",
    word: "MULTI DELAY",
    about: "DS Studio's three-tap delay",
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
    rings: true,
};

/// 存进去的整数和给人看的文字：Time 带 `ms`，其余都是 `%`。
fn text(setting: usize, v: i32) -> String {
    match setting {
        TIME => format!("{v}ms"),
        TAP1 | TAP2 | TAP3 | FEEDBACK | SPREAD | MIX => format!("{v}%"),
        _ => format!("{v}"),
    }
}

/// `text` 的逆：认 `ms` / `%` 后缀（大小写都认），也认不带后缀的纯数字，最后夹回范围。
fn parse(setting: usize, s: &str) -> Option<i32> {
    let t = s.trim();
    let t = t.trim_end_matches(|c: char| c.is_ascii_alphabetic() || c == '%').trim();
    let f: f32 = t.parse().ok()?;
    if !f.is_finite() {
        return None;
    }
    let (lo, hi) = SETTINGS.get(setting)?.range;
    Some((f.round() as i32).clamp(lo, hi))
}

/// 面板底色：深蓝黑渐变 + 标题带 + 抽头井的底（井的网格一起画，好让控件与名字压在上面）。
fn backdrop(c: &mut Canvas, panel: Rect) {
    c.fill_rect_gradient(panel, PANEL_TOP, PANEL_BOTTOM, 0.0);
    c.fill_rect(Rect::new(0.0, 0.0, panel.w, HEAD_H), HEAD);
    c.fill_rect(Rect::new(0.0, HEAD_H - 1.0, panel.w, 1.0), ACCENT.with_alpha(90));
    well_base(c, WELL);
}

/// 井的底：圆角近黑底、1 px 边框、上半部分四条竖网格（下半部分留给名字与读数）。
fn well_base(c: &mut Canvas, r: Rect) {
    c.fill_rrect(r, 6.0, WELL_BG);
    c.stroke_rrect(r.inset(0.5), 6.0, 1.0, GRID);
    for q in 1..4 {
        let x = (r.x + r.w * q as f32 / 4.0).round();
        c.fill_rect(Rect::new(x, r.y + 6.0, 1.0, 58.0), GRID.with_alpha(150));
    }
}

/// 取参数值，缺项时用默认值（`paint` 拿到的是完整的一份，这里只是不 panic）。
fn value(v: &[i32], k: usize, fallback: i32) -> i32 {
    v.get(k).copied().unwrap_or(fallback)
}

/// `Spec::paint`：标题、副标题、抽头井里的时间轴与三根抽头竖条、底部 T1/T2/T3 读数。
fn paint(c: &mut Canvas, _area: Rect, v: &[i32], _levels: Levels) {
    let time = value(v, TIME, 300).clamp(20, 1200);
    let taps = [
        value(v, TAP1, 50).clamp(25, 200),
        value(v, TAP2, 100).clamp(25, 200),
        value(v, TAP3, 150).clamp(25, 200),
    ];
    let feedback = value(v, FEEDBACK, 30).clamp(0, 80);
    let spread = value(v, SPREAD, 50).clamp(0, 100);
    let mix = value(v, MIX, 35).clamp(0, 100);

    // 标题：DS 用强调色，后面跟名字；旁边一道青绿小竖条。
    c.fill_rrect(Rect::new(14.0, 7.0, 3.0, 13.0), 1.5, ACCENT);
    c.text(TITLE, 22.0, 1.0, ACCENT, "DS");
    let w = c.text_width(TITLE, "DS");
    c.text(TITLE, 22.0 + w + 6.0, 1.0, INK, "MULTI DELAY");
    c.text(SUB, 22.0, 21.0, DIM, "THREE TAPS");
    c.text_right(SMALL, 406.0, 6.0, DIM, "1200 ms MAX");

    // 井顶两角的小读数。
    c.text(TINY, WELL.x + 9.0, WELL.y + 6.0, DIM, &format!("TIME {time} ms"));
    c.text_right(
        TINY,
        WELL.right() - 9.0,
        WELL.y + 6.0,
        DIM,
        &format!("FEEDBACK {feedback}% · MIX {mix}%"),
    );

    // 三根抽头竖条：高度按 Tap 的百分比，左右按 Spread 拉开，颜色由深到浅。
    let base = WELL.y + 62.0; // 134：竖条的底
    let max_h = 42.0;
    let cols = [TAP_DEEP, TAP_MID, ACCENT];
    let spread = spread as f32 / 100.0;
    for (i, &pct) in taps.iter().enumerate() {
        let h = (max_h * pct as f32 / 200.0).max(4.0).round();
        let x = 210.0 + (i as f32 - 1.0) * 104.0 * spread;
        let bar = Rect::new((x - 12.0).round(), base - h, 24.0, h);
        c.fill_rrect(bar, 3.0, cols[i]);
        // 顶上一条更亮的细线，像截图里竖条的亮头。
        c.fill_rrect(Rect::new(bar.x + 2.0, bar.y + 1.0, bar.w - 4.0, 2.0), 1.0, TAP_TOP.with_alpha(190));
    }

    // 时间轴：一条横线 + 五个刻度（0 / 300 / 600 / 900 / 1200 ms 的位置）。
    let axis = Rect::new(WELL.x + 8.0, base, WELL.w - 16.0, 1.0);
    c.fill_rect(axis, GRID);
    for k in 0..=4 {
        let x = (axis.x + axis.w * k as f32 / 4.0).round();
        c.fill_rect(Rect::new(x, axis.y + 1.0, 1.0, 3.0), GRID);
    }

    // 井底一行：三个抽头的百分比。
    let note = format!("T1 {}% · T2 {}% · T3 {}%", taps[0], taps[1], taps[2]);
    c.text_center(TINY, Rect::new(WELL.x, WELL.y + 78.0, WELL.w, 10.0), INK, &note);
}

struct MultiDelaySound {
    dsp: dsp::MultiDelay,
    v: [i32; 7],
}

impl Sound for MultiDelaySound {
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
            v[TIME] as f64,
            v[TAP1] as f64,
            v[TAP2] as f64,
            v[TAP3] as f64,
            v[FEEDBACK] as f64,
            v[SPREAD] as f64,
            v[MIX] as f64,
        );
    }
}

fn sound(rate: u32, v: &[i32]) -> Box<dyn Sound> {
    let mut s = MultiDelaySound { dsp: dsp::MultiDelay::new(rate as f64), v: [0; 7] };
    s.v = std::array::from_fn(|i| SETTINGS[i].start);
    s.set(v);
    Box::new(s)
}

pub struct DsMultiDelayKind;

impl Kind for DsMultiDelayKind {
    const SPEC: &'static Spec = SPEC;
    const CLAP_ID: &'static str = "org.openstudio.ds-multi-delay";
    const CLAP_DESCRIPTION: &'static str = "DS Studio's three-tap delay";
    const CLAP_FEATURES: &'static [ClapFeature] = &[ClapFeature::AudioEffect, ClapFeature::Delay];
    const VST3_CLASS_ID: [u8; 16] = *b"DSStudioMultiDel";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] = &[Vst3SubCategory::Fx, Vst3SubCategory::Delay];
}

pub type DsMultiDelay = SmallFx<DsMultiDelayKind>;

#[cfg(not(feature = "linked"))]
nih_export_clap!(DsMultiDelay);
#[cfg(not(feature = "linked"))]
nih_export_vst3!(DsMultiDelay);
// 编进宿主里时用它（`linked`），和别的 ds 插件一样。
os_plugkit::linked_clap_entry!(DsMultiDelay);

#[cfg(test)]
mod tests {
    use super::*;

    /// 七个参数、七个控件，每个参数正好一个旋钮，预设条数也对得上。
    #[test]
    fn one_control_per_setting() {
        assert_eq!(SPEC.size, (420, 256));
        assert_eq!(SETTINGS.len(), 7);
        assert_eq!(SPEC.controls.len(), SETTINGS.len(), "控件数必须等于参数数");
        assert_eq!(LABELS.len(), SETTINGS.len(), "每个旋钮都要有名字");
        for setting in &SETTINGS {
            assert_eq!(
                SPEC.controls.iter().filter(|c| c.id() == setting.id).count(),
                1,
                "{} 应正好有一个控件",
                setting.id
            );
        }
        for &(name, values) in PRESETS {
            assert_eq!(values.len(), SETTINGS.len(), "预设 {name} 的条数不对");
        }
    }

    /// 所有旋钮（连同 3 px 的命中区）都在 420×256 面板里，名字在各自旋钮的上方。
    #[test]
    fn knobs_and_labels_fit_the_panel() {
        let (w, h) = SPEC.size;
        for control in SPEC.controls {
            let Control::Knob { id, cx, cy, r, .. } = control else {
                panic!("这个控件应该是旋钮");
            };
            assert!(cx - r - 3.0 >= 8.0 && cx + r + 3.0 <= w as f32 - 8.0, "{id} 的左右出了面板");
            assert!(cy - r - 3.0 >= 28.0 && cy + r + 3.0 <= h as f32, "{id} 的上下出了面板");
        }
        for (cx, top, name) in LABELS {
            assert!(top >= 0.0 && top + 9.0 <= h as f32, "{name} 的名字出了面板");
            let knob = SPEC.controls.iter().find_map(|control| match control {
                Control::Knob { cx: x, cy, r, .. } if *x == cx => Some((cy, r)),
                _ => None,
            });
            let (cy, r) = knob.unwrap_or_else(|| panic!("{name} 没有对应的旋钮"));
            assert!(top + 9.0 <= cy - r, "{name} 不在旋钮上方");
        }
    }

    /// `text` / `parse` 在七个参数的全部取值上都往返得回来，默认值的写法也对。
    #[test]
    fn values_round_trip() {
        for (k, setting) in SETTINGS.iter().enumerate() {
            for v in setting.range.0..=setting.range.1 {
                let t = text(k, v);
                assert_eq!(parse(k, &t), Some(v), "{} {v} 写成 {t} 之后读不回来", setting.id);
            }
        }
        assert_eq!(text(TIME, 300), "300ms");
        assert_eq!(text(TAP1, 50), "50%");
        assert_eq!(text(TAP2, 100), "100%");
        assert_eq!(text(TAP3, 150), "150%");
        assert_eq!(text(FEEDBACK, 30), "30%");
        assert_eq!(text(SPREAD, 50), "50%");
        assert_eq!(text(MIX, 35), "35%");
        // 后缀可带可不带，超范围的读数夹回范围。
        assert_eq!(parse(TIME, " 300 ms "), Some(300));
        assert_eq!(parse(TAP1, "999"), Some(200));
        assert_eq!(parse(TIME, "0"), Some(20));
        assert_eq!(parse(MIX, "abc"), None);
    }
}
