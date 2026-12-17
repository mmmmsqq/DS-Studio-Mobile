//! DS Bass Focus：DS Studio Mobile 的低频聚焦器——把超低频收成单声道、加一点饱和，高频原样保留立体声。
//!
//! 外壳照 `ds-kit` 的 [`Spec`] / [`SmallFx`]（和 ds-gate / ds-bass-boost 一样）：DSP 在 [`dsp`]，
//! 参数、保存状态、编辑器都交给框架。四个参数顺序固定，保存状态也按这个顺序读：
//! Freq（分频点 Hz）、Focus（低频单声道化 %）、Drive（低频饱和 %）、Mix（干湿比 %）。
//!
//! 界面是近黑蓝面板（`#161C24`→`#0D1117`）+ 青蓝强调色（`#4FC3E8`）：顶上一条 34 px 标题带、下缘
//! 一条青蓝分隔线、标题前一道青蓝竖条；标题带下面一张空标题的窄卡片放预设按钮；中间一块近黑的分频
//! 示意井——左边低频段画成一块居中的青蓝实心区域（Focus 越大越窄，表示低频被收到中间），右边高频段
//! 画成两条分开的线（左右声道还保持着立体声），井顶标 `60 Hz · FOCUS 70%`；底下一行四个旋钮，
//! 名字在旋钮上方、实时数值由框架用强调色画在旋钮下面。

mod dsp;

use ds_kit::{Card, Control, Kind, Levels, Mark, Setting, SmallFx, Sound, Spec};
use nih_plug::prelude::*;
use os_ui::{Canvas, Color, Font, Rect};

/// 参数下标：顺序固定（保存状态按顺序读）。
const FREQ: usize = 0;
const FOCUS: usize = 1;
const DRIVE: usize = 2;
const MIX: usize = 3;

/// 四个设置：分频点（Hz）、低频单声道化（%）、低频饱和（%）、干湿比（%）。
const SETTINGS: [Setting; 4] = [
    Setting { id: "freq", name: "Freq", range: (30, 120), start: 60, magnet: None },
    Setting { id: "focus", name: "Focus", range: (0, 100), start: 70, magnet: None },
    Setting { id: "drive", name: "Drive", range: (0, 100), start: 25, magnet: None },
    Setting { id: "mix", name: "Mix", range: (0, 100), start: 100, magnet: Some(100) },
];

/// 面板 420×256：标题带 0..34、预设条 34..62、分频井 72..160、旋钮名字 172、旋钮 186..226。
const SIZE: (u32, u32) = (420, 256);

/// 标题带的高度。
const HEAD_H: f32 = 34.0;

/// 预设条：和 ds-gate / ds-bass-boost 一样，一张空标题的窄卡片放着顶部预设按钮。
const CARDS: [Card; 1] = [Card { x0: 8.0, x1: 412.0, y0: 34.0, y1: 62.0, heading: "" }];

/// 中间的分频示意井：宽 392、高 88。
const WELL: Rect = Rect::new(14.0, 72.0, 392.0, 88.0);

/// 一行四个旋钮：cy = 206、r = 20，x = 70/170/270/380。
const KNOB_Y: f32 = 206.0;
const KNOB_R: f32 = 20.0;
const KNOB_X: [f32; 4] = [70.0, 170.0, 270.0, 380.0];

/// 四个旋钮，id 顺序同 [`SETTINGS`]。
const CONTROLS: [Control; 4] = [
    Control::Knob { id: "freq", cx: KNOB_X[0], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "focus", cx: KNOB_X[1], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "drive", cx: KNOB_X[2], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "mix", cx: KNOB_X[3], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: false },
];

/// 旋钮名字（caption 留空，好让框架把实时数值画在旋钮下面）。
const LABELS: [(f32, f32, &'static str); 4] = [
    (KNOB_X[0], 172.0, "FREQ"),
    (KNOB_X[1], 172.0, "FOCUS"),
    (KNOB_X[2], 172.0, "DRIVE"),
    (KNOB_X[3], 172.0, "MIX"),
];

/// Freq 的范围（Hz），和 [`SETTINGS`] 里的一致。
const FREQ_MIN: i32 = 30;
const FREQ_MAX: i32 = 120;

// ---------------------------------------------------------------------------------------------------------------
// 配色（近黑蓝面板 + 青蓝强调）

/// 面板底色：近黑蓝的竖向渐变。
const PANEL_TOP: Color = Color::rgb(0x161C24);
const PANEL_BOTTOM: Color = Color::rgb(0x0D1117);
/// 标题带：比面板亮一档。
const HEAD: Color = Color::rgb(0x1D2530);
/// 分频井的底、边框与网格。
const WELL_BG: Color = Color::rgb(0x090C11);
const GRID: Color = Color::rgb(0x232D38);
/// 强调色：青蓝（标题、竖条、旋钮弧线、低频区域、分频线）。
const ACCENT: Color = Color::rgb(0x4FC3E8);
/// 面板上的亮字 / 淡字。
const INK: Color = Color::rgb(0xDCE4EA);
const DIM: Color = Color::rgb(0x7C8996);

const TITLE: Font = Font::condensed(18, 0).bold();
const SUB: Font = Font::new(8).bold();
const TINY: Font = Font::new(7);

/// 四个工厂预设：名字 + 四个整数，顺序同 [`SETTINGS`]（freq, focus, drive, mix）。
const PRESETS: &[(&str, &[i32])] = &[
    ("Tight", &[70, 80, 20, 100]),
    ("Deep", &[45, 100, 45, 100]),
    ("Club", &[60, 70, 60, 100]),
    ("Wide Top", &[90, 100, 0, 100]),
];

pub const SPEC: &Spec = &Spec {
    name: "DS Bass Focus",
    word: "BASS FOCUS",
    about: "DS Studio's bass focus",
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

/// 存进去的整数和给人看的文字的换算：Freq 是 Hz，其余三个是 %。
fn text(setting: usize, v: i32) -> String {
    match setting {
        FREQ => format!("{v}Hz"),
        FOCUS | DRIVE | MIX => format!("{v}%"),
        _ => format!("{v}"),
    }
}

/// `text` 的逆：把尾巴上的单位字母和百分号一起去掉，剩下的当数字，最后夹回范围。
fn parse(setting: usize, s: &str) -> Option<i32> {
    let t = s.trim();
    let t = t.trim_end_matches(|c: char| c.is_ascii_alphabetic() || c == '%').trim();
    let f: f64 = t.parse().ok()?;
    if !f.is_finite() {
        return None;
    }
    let (lo, hi) = SETTINGS.get(setting)?.range;
    Some((f.round() as i32).clamp(lo, hi))
}

struct SubFocusSound {
    dsp: dsp::SubFocus,
    v: [i32; 4],
}

impl Sound for SubFocusSound {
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
            v[FREQ] as f64,
            v[FOCUS] as f64,
            v[DRIVE] as f64,
            v[MIX] as f64,
        );
    }
}

fn sound(rate: u32, v: &[i32]) -> Box<dyn Sound> {
    let mut s = SubFocusSound { dsp: dsp::SubFocus::new(rate as f64), v: [0; 4] };
    s.set_sample_rate(rate);
    s.v = std::array::from_fn(|i| SETTINGS[i].start);
    s.set(v);
    Box::new(s)
}

/// `Spec::backdrop`：近黑蓝竖向渐变 + 34 px 标题带 + 下缘一条青蓝分隔线 + 标题前一道青蓝竖条。
fn backdrop(c: &mut Canvas, panel: Rect) {
    c.fill_rect_gradient(panel, PANEL_TOP, PANEL_BOTTOM, 0.0);
    // 标题带：亮一档的横条，下缘一条青蓝细线收边。
    c.fill_rect(Rect::new(0.0, 0.0, panel.w, HEAD_H), HEAD);
    c.fill_rect(Rect::new(0.0, HEAD_H - 1.0, panel.w, 1.0), ACCENT.with_alpha(90));
    // 插件名前面一道青蓝竖条。
    c.fill_rrect(Rect::new(10.0, 7.0, 3.0, 20.0), 1.5, ACCENT);
}

// ---------------------------------------------------------------------------------------------------------------
// 分频示意：左低频（收窄） / 右高频（立体声）

/// 井：圆角深色底 + 1 px 边。
fn well_frame(c: &mut Canvas, r: Rect) {
    c.fill_rrect(r, 6.0, WELL_BG);
    c.stroke_rrect(r.inset(0.5), 6.0, 1.0, GRID);
}

/// 井里画示意的那块：左右各留 12，上面留 22（标题行），下面留 18（MONO / STEREO 那行）。
fn plot(w: Rect) -> Rect {
    Rect::new(w.x + 12.0, w.y + 22.0, w.w - 24.0, w.h - 40.0)
}

/// 井里的网格：六条竖线 + 正中与两个四分点的横线（正中那条亮一档）。
fn grid(c: &mut Canvas, p: Rect) {
    for i in 1..6 {
        let x = (p.x + p.w * i as f32 / 6.0).round();
        c.fill_rect(Rect::new(x, p.y, 1.0, p.h), GRID);
    }
    for i in 0..=4 {
        let y = (p.y + p.h * i as f32 / 4.0).round();
        let col = if i == 2 { ACCENT.with_alpha(26) } else { GRID };
        c.fill_rect(Rect::new(p.x, y, p.w, 1.0), col);
    }
}

/// 分频点在井里的横坐标：按频率对数把 30..120 Hz 铺开，低频段占左边一小半。
fn split_x(p: Rect, freq: i32) -> f32 {
    let f = freq.clamp(FREQ_MIN, FREQ_MAX) as f32;
    let t = (f / FREQ_MIN as f32).log2() / (FREQ_MAX as f32 / FREQ_MIN as f32).log2();
    p.x + p.w * (0.22 + 0.33 * t.clamp(0.0, 1.0))
}

/// 低频段：一块居中的青蓝实心区域。Focus 越大，区域越窄——低频被收进单声道里。
fn low_band(c: &mut Canvas, p: Rect, split: f32, focus: i32) {
    let f = focus.clamp(0, 100) as f32 / 100.0;
    // 满立体声时占满井高，Focus 100 % 时只剩中间窄窄一条。
    let half = (p.h * 0.5 * (1.0 - 0.62 * f)).max(4.0);
    let r = Rect::new(p.x, p.cy() - half, (split - 4.0 - p.x).max(8.0), 2.0 * half);
    c.fill_rrect(r, (half * 0.5).min(6.0), ACCENT.with_alpha(200));
    // 中间一道亮线：这块区域的“中心”。
    c.fill_rect(Rect::new(r.x + 3.0, p.cy() - 0.5, (r.w - 6.0).max(1.0), 1.0), INK.with_alpha(200));
}

/// 高频段：从分频点往外张开的两条线，左右各一条——这几段还是立体声。
fn high_band(c: &mut Canvas, p: Rect, split: f32) {
    let spread = (p.h * 0.40).max(6.0);
    let x0 = split + 4.0;
    let x1 = p.right() - 16.0;
    if x1 <= x0 {
        return;
    }
    // 两条线之间一层很淡的青蓝，像张开的声场。
    c.fill_polygon(
        &[(x0, p.cy()), (x1, p.cy() - spread), (x1, p.cy() + spread)],
        ACCENT.with_alpha(22),
    );
    c.line(x0, p.cy(), x1, p.cy() - spread, 1.6, ACCENT.with_alpha(170));
    c.line(x0, p.cy(), x1, p.cy() + spread, 1.6, ACCENT.with_alpha(170));
    // 两条线右端的 L / R：立体声的两个声道。
    c.text(TINY, p.right() - 7.0, p.cy() - spread + 1.0, DIM, "L");
    c.text(TINY, p.right() - 7.0, p.cy() + spread - 9.0, DIM, "R");
}

/// `Spec::paint`：标题 / 副标题、分频井（网格 + 低频实心区域 + 高频两条线 + 分频点 + 读数）。
///
/// 旋钮的名字由 [`LABELS`] 画在旋钮上方，数值由框架用强调色画在旋钮下面。
fn paint(c: &mut Canvas, _area: Rect, v: &[i32], _levels: Levels) {
    // 标题带上的两行字（标题带本身的底在 backdrop 里画）。
    c.text(TITLE, 20.0, 5.0, ACCENT, "DS BASS FOCUS");
    c.text(SUB, 20.0, 24.0, DIM, "LOW END MONO");

    let freq = v.get(FREQ).copied().unwrap_or(60).clamp(FREQ_MIN, FREQ_MAX);
    let focus = v.get(FOCUS).copied().unwrap_or(70).clamp(0, 100);
    let drive = v.get(DRIVE).copied().unwrap_or(25).clamp(0, 100);

    well_frame(c, WELL);
    let p = plot(WELL);
    grid(c, p);
    let split = split_x(p, freq).round();
    low_band(c, p, split, focus);
    high_band(c, p, split);
    // 分频点：一道青蓝细线，低频在左、高频在右。
    c.fill_rect(Rect::new(split, p.y, 1.0, p.h), ACCENT.with_alpha(120));

    // 井顶：分频点与 Focus 的读数。
    let read = format!("{freq} Hz · FOCUS {focus}%");
    c.text(TINY, WELL.x + 10.0, WELL.y + 5.0, INK, &read);
    c.text_right(TINY, WELL.right() - 10.0, WELL.y + 5.0, DIM, &format!("SAT {drive}%"));

    // 井底：左边低频（单声道）、右边高频（立体声）。
    let low_cx = (p.x + split - 4.0) * 0.5;
    let high_cx = (split + 4.0 + p.right()) * 0.5;
    c.text_center(TINY, Rect::new(low_cx - 40.0, WELL.bottom() - 14.0, 80.0, 10.0), DIM, "MONO");
    c.text_center(TINY, Rect::new(high_cx - 40.0, WELL.bottom() - 14.0, 80.0, 10.0), DIM, "STEREO");
}

pub struct DsSubFocusKind;

impl Kind for DsSubFocusKind {
    const SPEC: &'static Spec = SPEC;
    const CLAP_ID: &'static str = "org.openstudio.ds-sub-focus";
    const CLAP_DESCRIPTION: &'static str = "DS Studio's bass focus";
    const CLAP_FEATURES: &'static [ClapFeature] = &[ClapFeature::AudioEffect, ClapFeature::Stereo];
    const VST3_CLASS_ID: [u8; 16] = *b"DSStudioSubFocus";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] = &[Vst3SubCategory::Fx, Vst3SubCategory::Stereo];
}

pub type DsSubFocus = SmallFx<DsSubFocusKind>;

#[cfg(not(feature = "linked"))]
nih_export_clap!(DsSubFocus);
#[cfg(not(feature = "linked"))]
nih_export_vst3!(DsSubFocus);
// 编进宿主里时用它（`linked`），和别的 ds 插件一样。
os_plugkit::linked_clap_entry!(DsSubFocus);

#[cfg(test)]
mod tests {
    use super::*;

    /// 四个参数各一个旋钮，顺序对得上；四个预设都写全了四个值、都在范围里。
    #[test]
    fn one_control_per_setting() {
        assert_eq!(SPEC.size, (420, 256));
        assert_eq!(SPEC.settings.len(), 4);
        assert_eq!(SPEC.controls.len(), SPEC.settings.len(), "控件数必须等于参数数");
        assert_eq!(SPEC.labels.len(), SPEC.controls.len(), "四个旋钮各一个名字");

        // 参数顺序：freq, focus, drive, mix。
        for (k, id) in ["freq", "focus", "drive", "mix"].into_iter().enumerate() {
            assert_eq!(SPEC.index(id), Some(k), "{id} 的顺序不对");
            assert_eq!(
                SPEC.controls.iter().filter(|c| c.id() == id).count(),
                1,
                "{id} 没有对应控件"
            );
        }
        for control in SPEC.controls {
            assert!(
                SPEC.settings.iter().any(|s| s.id == control.id()),
                "{} 没有对应的参数",
                control.id()
            );
        }

        // 默认值就是题面要的那四个。
        assert_eq!(SETTINGS[FREQ].start, 60);
        assert_eq!(SETTINGS[FOCUS].start, 70);
        assert_eq!(SETTINGS[DRIVE].start, 25);
        assert_eq!(SETTINGS[MIX].start, 100);

        // 预设：每个都按参数顺序给满四个值，而且都在范围里。
        assert_eq!(SPEC.presets.len(), 4);
        for (name, values) in SPEC.presets {
            assert_eq!(values.len(), SETTINGS.len(), "{name} 的值的个数不对");
            for (k, &v) in values.iter().enumerate() {
                let (lo, hi) = SETTINGS[k].range;
                assert!((lo..=hi).contains(&v), "{name} 的第 {k} 个值 {v} 越界");
            }
        }
    }

    /// 每个控件（含命中区）都在 420×256 面板里；旋钮在井下面，名字夹在井和旋钮之间。
    #[test]
    fn every_control_is_inside_the_panel() {
        // 题面给的几何：井、旋钮中心 / 半径 / x 位置。
        assert_eq!((WELL.x, WELL.y, WELL.w, WELL.h), (14.0, 72.0, 392.0, 88.0));
        assert_eq!((KNOB_Y, KNOB_R), (206.0, 20.0));
        assert_eq!(KNOB_X, [70.0, 170.0, 270.0, 380.0]);

        // 预设卡片也在面板里。
        for card in SPEC.cards {
            assert!(card.x0 >= 0.0 && card.x1 <= 420.0, "预设卡片出了面板");
            assert!(card.y0 >= HEAD_H && card.y1 <= 256.0, "预设卡片压在标题带上或掉出面板");
        }

        for control in SPEC.controls {
            match control {
                Control::Knob { id, cx, cy, r, .. } => {
                    // 旋钮的命中区是 cx ± (r + 3)、cy ± (r + 3)。
                    let (left, right) = (cx - r - 3.0, cx + r + 3.0);
                    let (top, bottom) = (cy - r - 3.0, cy + r + 3.0);
                    assert!(left >= 8.0 && right <= 412.0, "{id} 的左右出了面板：{left}..{right}");
                    assert!(top >= WELL.bottom(), "{id} 压到井上了（井到 {} 为止）", WELL.bottom());
                    assert!(bottom + 12.0 <= 256.0, "{id} 的数值会掉出面板：{bottom}");
                }
                _ => panic!("DS Bass Focus 的控件只该有旋钮"),
            }
        }
        // 旋钮名字也在面板里，而且在井和旋钮的命中区之间。
        for &(cx, top, name) in SPEC.labels {
            assert!(cx >= 8.0 && cx <= 412.0, "{name} 的名字出了面板");
            assert!(top >= WELL.bottom(), "{name} 压到井了");
            assert!(top + 10.0 <= KNOB_Y - KNOB_R - 3.0, "{name} 压到旋钮的命中区");
        }
    }

    /// 界面文字和输入的互相换算（含 text → parse 的往返）。
    #[test]
    fn text_and_parse_round_trip() {
        // 每个值写成文字再读回来还是同一个值。
        for (k, setting) in SETTINGS.iter().enumerate() {
            for v in setting.range.0..=setting.range.1 {
                let t = text(k, v);
                assert_eq!(parse(k, &t), Some(v), "{} 的 {v}：{t}", setting.id);
            }
        }

        // Freq 是 Hz，其余三个是 %。
        assert_eq!(text(FREQ, 60), "60Hz");
        assert_eq!(text(FREQ, 30), "30Hz");
        assert_eq!(text(FREQ, 120), "120Hz");
        assert_eq!(text(FOCUS, 70), "70%");
        assert_eq!(text(DRIVE, 25), "25%");
        assert_eq!(text(MIX, 100), "100%");

        // 不带单位、大写、前后空格都认，越界夹回范围。
        assert_eq!(parse(FREQ, " 60HZ "), Some(60));
        assert_eq!(parse(FREQ, "5"), Some(30), "越界要夹回下限");
        assert_eq!(parse(FREQ, "999"), Some(120), "越界要夹回上限");
        assert_eq!(parse(FOCUS, "150%"), Some(100));
        assert_eq!(parse(DRIVE, "25"), Some(25));
        assert_eq!(parse(MIX, "45%"), Some(45));

        // 认不出的输入不猜。
        assert_eq!(parse(MIX, ""), None);
        assert_eq!(parse(MIX, "abc"), None);
        assert_eq!(parse(FREQ, "Hz"), None);
    }
}
