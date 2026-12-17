//! DS Hit Repeater：DS Studio Mobile 的「敲击重复器」——录一段输入，循环几遍，再录下一段。
//!
//! 外壳照 `ds-kit` 的 [`Spec`] / [`SmallFx`]（和 ds-gate / ds-echo 一样）：DSP 在 [`dsp`]，
//! 参数、保存状态、编辑器都交给框架。四个参数顺序固定，保存状态也按这个顺序读：
//! Length（每段截取长度，ms）、Repeats（循环遍数）、Smooth（接缝交叉淡化，%）、Mix（干湿比，%）。
//!
//! 界面和 DS Echo 用同一套深蓝黑底色（[`backdrop`] 连标题带的青绿竖条都一样）：顶上 34 px 标题带，
//! 下面一条空标题的窄卡片放预设按钮；中间一块井，里面画一串重复的波形块——一共 `repeats + 1` 块，
//! 第 1 块是采集（青色实线），后面几块是循环（亮度递减），块与块之间一条细竖线，井底标注
//! `125 ms × 4` 这样的「段长 × 遍数」。底下一行四个旋钮，名字在旋钮上方、实时数值由框架画在旋钮
//! 下面。

mod dsp;

use ds_kit::{Card, Control, Kind, Levels, Mark, Setting, SmallFx, Sound, Spec};
use nih_plug::prelude::*;
use os_ui::{Canvas, Color, Font, Rect};

/// 参数下标：顺序固定（保存状态按顺序读）。
const LENGTH: usize = 0;
const REPEATS: usize = 1;
const SMOOTH: usize = 2;
const MIX: usize = 3;

/// 四个设置：段长（毫秒）、循环遍数、接缝交叉淡化（%）、干湿比（%）。
const SETTINGS: [Setting; 4] = [
    Setting { id: "length", name: "Length", range: (20, 500), start: 125, magnet: None },
    Setting { id: "repeats", name: "Repeats", range: (1, 8), start: 4, magnet: None },
    Setting { id: "smooth", name: "Smooth", range: (0, 100), start: 50, magnet: None },
    Setting { id: "mix", name: "Mix", range: (0, 100), start: 60, magnet: Some(100) },
];

/// 面板 420×256：标题带 0..34、预设条 34..62、井 72..164、旋钮名字 166、旋钮 180..228。
const SIZE: (u32, u32) = (420, 256);

/// 预设条：和 ds-width / ds-gate / ds-echo 一样，一张空标题的窄卡片放着顶部预设按钮。
const CARDS: [Card; 1] = [Card { x0: 8.0, x1: 412.0, y0: 34.0, y1: 62.0, heading: "" }];

/// 中间那块井：宽 392、高 92。
const WELL: Rect = Rect::new(14.0, 72.0, 392.0, 92.0);

/// 一行四个旋钮：cy = 204、r = 24，x = 90/180/270/360。
const KNOB_Y: f32 = 204.0;
const KNOB_R: f32 = 24.0;
const KNOB_X: [f32; 4] = [90.0, 180.0, 270.0, 360.0];

/// 四个旋钮，id 顺序同 [`SETTINGS`]。
const CONTROLS: [Control; 4] = [
    Control::Knob { id: "length", cx: KNOB_X[0], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "repeats", cx: KNOB_X[1], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "smooth", cx: KNOB_X[2], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "mix", cx: KNOB_X[3], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: false },
];

/// 旋钮名字（caption 留空，好让框架把实时数值画在旋钮下面）。
const LABELS: [(f32, f32, &'static str); 4] = [
    (KNOB_X[0], 166.0, "LENGTH"),
    (KNOB_X[1], 166.0, "REPEATS"),
    (KNOB_X[2], 166.0, "SMOOTH"),
    (KNOB_X[3], 166.0, "MIX"),
];

/// 井里的波形块：上下各留一点，块的零线正好压在井的一条横网格线上。
const BLOCK_Y: f32 = 90.0;
const BLOCK_H: f32 = 56.0;

/// 块与块之间的空隙（细竖线画在空隙正中）。
const BLOCK_GAP: f32 = 7.0;

// ---------------------------------------------------------------------------------------------------------------
// 配色：深蓝黑面板 + 青绿强调色（和 DS Echo 是同一套）

/// 面板底色：深蓝黑竖向渐变。
const PANEL_TOP: Color = Color::rgb(0x15222A);
const PANEL_BOTTOM: Color = Color::rgb(0x0E161C);
/// 标题带：比面板亮一档。
const HEAD: Color = Color::rgb(0x1A2A33);
/// 井底与网格。
const WELL_BG: Color = Color::rgb(0x0A1116);
const GRID: Color = Color::rgb(0x22333D);
/// 强调色：青绿（标题、采集块、旋钮弧线、分隔线）。
const ACCENT: Color = Color::rgb(0x6FD6C8);
/// 面板上的亮字 / 淡字。
const INK: Color = Color::rgb(0xD6E2E6);
const DIM: Color = Color::rgb(0x7C8E96);

const TITLE: Font = Font::new(11).bold();
const SUB: Font = Font::new(7).bold();
const TINY: Font = Font::new(7);

/// 四个工厂预设：名字 + 四个整数，顺序同 [`SETTINGS`]（length, repeats, smooth, mix）。
const PRESETS: &[(&str, &[i32])] = &[
    ("Stutter", &[62, 8, 70, 100]),
    ("1/8 Repeat", &[125, 4, 50, 60]),
    ("Tape Cut", &[250, 2, 80, 50]),
    ("Chop", &[62, 4, 30, 80]),
];

pub const SPEC: &Spec = &Spec {
    name: "DS Hit Repeater",
    word: "HIT REPEATER",
    about: "DS Studio's hit repeater",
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
    // 循环还在放的时候宿主得继续跑块，不然尾巴会被切掉。
    rings: true,
};

/// 存进去的整数和给人看的文字换算：Length 是 ms，其余 Repeats 是遍数、Smooth / Mix 是 %。
fn text(setting: usize, v: i32) -> String {
    match setting {
        LENGTH => format!("{v}ms"),
        SMOOTH | MIX => format!("{v}%"),
        _ => format!("{v}"),
    }
}

/// `text` 的逆：认 ms / % 后缀（大小写都认），也认不带后缀的纯数字，最后夹回范围。
fn parse(setting: usize, s: &str) -> Option<i32> {
    let t = s.trim();
    // 把尾巴上的单位字母和百分号一起去掉，剩下的当数字
    let t = t.trim_end_matches(|c: char| c.is_ascii_alphabetic() || c == '%').trim();
    let f: f64 = t.parse().ok()?;
    if !f.is_finite() {
        return None;
    }
    let (lo, hi) = SETTINGS.get(setting)?.range;
    Some((f.round() as i32).clamp(lo, hi))
}

struct HitRepeaterSound {
    dsp: dsp::HitRepeater,
    v: [i32; 4],
}

impl Sound for HitRepeaterSound {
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
            v[LENGTH] as f64,
            v[REPEATS],
            v[SMOOTH] as f64,
            v[MIX] as f64 / 100.0,
        );
    }
}

fn sound(rate: u32, v: &[i32]) -> Box<dyn Sound> {
    let mut s = HitRepeaterSound { dsp: dsp::HitRepeater::new(rate as f64), v: [0; 4] };
    s.set_sample_rate(rate);
    s.v = std::array::from_fn(|i| SETTINGS[i].start);
    s.set(v);
    Box::new(s)
}

/// `Spec::backdrop`：竖向渐变 + 34 px 标题带 + 青绿分隔线 + 左上角强调色竖条（同 DS Echo）。
fn backdrop(c: &mut Canvas, panel: Rect) {
    c.fill_rect_gradient(panel, PANEL_TOP, PANEL_BOTTOM, 0.0);
    // 标题带：一条亮一档的横条，下缘一条青绿细线收边。
    c.fill_rect(Rect::new(0.0, 0.0, panel.w, 34.0), HEAD);
    c.fill_rect(Rect::new(0.0, 33.0, panel.w, 1.0), ACCENT.with_alpha(90));
    // 插件名前面一道青绿竖条。
    c.fill_rrect(Rect::new(10.0, 7.0, 3.0, 10.0), 1.5, ACCENT);
}

/// 井：圆角深色底、1 px 边、八竖三横的网格。
fn well_frame(c: &mut Canvas, r: Rect) {
    c.fill_rrect(r, 6.0, WELL_BG);
    c.stroke_rrect(r.inset(0.5), 6.0, 1.0, GRID);
    for i in 1..8 {
        let x = (r.x + r.w * i as f32 / 8.0).round();
        c.fill_rect(Rect::new(x, r.y + 2.0, 1.0, r.h - 4.0), GRID);
    }
    for i in 1..4 {
        let y = (r.y + r.h * i as f32 / 4.0).round();
        c.fill_rect(Rect::new(r.x + 2.0, y, r.w - 4.0, 1.0), GRID);
    }
}

/// 一块里画一段示意波形：2.5 个周期的正弦，铺满这一块。
fn wave(c: &mut Canvas, r: Rect, col: Color, width: f32) {
    const N: usize = 25;
    let mut pts = [(0.0f32, 0.0f32); N];
    let mid = r.cy();
    let amp = r.h * 0.42;
    for (i, p) in pts.iter_mut().enumerate() {
        let t = i as f32 / (N - 1) as f32;
        *p = (r.x + t * r.w, mid - amp * (t * std::f32::consts::TAU * 2.5).sin());
    }
    c.polyline(&pts, width, col);
}

/// 井里的波形块：一共 `repeats + 1` 块，第 1 块是采集（青色实线），后面是循环（亮度递减），
/// 块与块之间一条细竖线，井底标注「段长 × 遍数」。
fn blocks(c: &mut Canvas, well: Rect, repeats: i32, length: i32) {
    let count = (repeats.clamp(1, 8) + 1) as usize;
    let x0 = well.x + 10.0;
    let span = well.w - 20.0;
    let w = (span - BLOCK_GAP * (count - 1) as f32) / count as f32;
    if w < 4.0 {
        return;
    }
    for k in 0..count {
        let r = Rect::new(x0 + (w + BLOCK_GAP) * k as f32, BLOCK_Y, w, BLOCK_H);
        let col = if k == 0 {
            // 采集段：青色实线，最亮。
            ACCENT
        } else {
            // 循环块：每往后一遍就暗一档，最后一块也还看得见。
            let a = (196 - 20 * (k - 1) as i32).max(56) as u8;
            ACCENT.with_alpha(a)
        };
        wave(c, r, col, if k == 0 { 1.6 } else { 1.2 });
        // 块与块之间画一条细竖线。
        if k + 1 < count {
            let x = (r.right() + BLOCK_GAP * 0.5).round();
            c.fill_rect(Rect::new(x, BLOCK_Y, 1.0, BLOCK_H), GRID);
        }
    }
    // 井底：这一段多长、循环几遍。
    c.text(TINY, well.x + 10.0, well.bottom() - 14.0, INK, &format!("{length} ms × {repeats}"));
}

/// `Spec::paint`：标题、副标题、井里的重复波形块与「段长 × 遍数」标注。
fn paint(c: &mut Canvas, _area: Rect, v: &[i32], _levels: Levels) {
    // 标题：青绿字，和左上角竖条一个颜色（同 DS Echo）。
    c.text(TITLE, 18.0, 5.0, ACCENT, "DS HIT REPEATER");
    let tw = c.text_width(TITLE, "DS HIT REPEATER");
    c.text(SUB, (18.0 + tw + 8.0).round(), 9.0, DIM, "CAPTURE · LOOP · REPEAT");

    well_frame(c, WELL);

    let length = v.get(LENGTH).copied().unwrap_or(125).clamp(20, 500);
    let repeats = v.get(REPEATS).copied().unwrap_or(4).clamp(1, 8);
    blocks(c, WELL, repeats, length);
}

pub struct DsHitRepeaterKind;

impl Kind for DsHitRepeaterKind {
    const SPEC: &'static Spec = SPEC;
    const CLAP_ID: &'static str = "org.openstudio.ds-hit-repeater";
    const CLAP_DESCRIPTION: &'static str = "DS Studio's hit repeater";
    const CLAP_FEATURES: &'static [ClapFeature] = &[ClapFeature::AudioEffect, ClapFeature::Delay];
    const VST3_CLASS_ID: [u8; 16] = *b"DSStudioHitRep00";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] = &[Vst3SubCategory::Fx, Vst3SubCategory::Delay];
}

pub type DsHitRepeater = SmallFx<DsHitRepeaterKind>;

#[cfg(not(feature = "linked"))]
nih_export_clap!(DsHitRepeater);
#[cfg(not(feature = "linked"))]
nih_export_vst3!(DsHitRepeater);
// 编进宿主里时用它（`linked`），和别的 ds 插件一样。
os_plugkit::linked_clap_entry!(DsHitRepeater);

#[cfg(test)]
mod tests {
    use super::*;

    /// 四个参数各一个旋钮，顺序对得上；旋钮和它们的命中区都落在面板里，名字夹在井和旋钮之间。
    #[test]
    fn one_knob_per_setting_inside_the_panel() {
        assert_eq!(SPEC.size, (420, 256));
        assert_eq!(SPEC.controls.len(), SETTINGS.len());
        for (k, setting) in SETTINGS.iter().enumerate() {
            assert_eq!(SPEC.index(setting.id), Some(k), "{} 的顺序不对", setting.id);
            assert_eq!(SPEC.controls.iter().filter(|c| c.id() == setting.id).count(), 1, "{} 没有对应控件", setting.id);
        }
        for c in SPEC.controls {
            if let Control::Knob { id, cx, cy, r, .. } = c {
                assert!(cx - r - 3.0 >= 8.0 && cx + r + 3.0 <= 412.0, "{id} 出了面板左右边");
                assert!(cy - r - 3.0 >= 28.0 && cy + r + 3.0 <= 244.0, "{id} 压到标题或底边");
            }
        }
        // 题面给的几何：井、旋钮中心 / 半径 / x 位置。
        assert_eq!((WELL.x, WELL.y, WELL.w, WELL.h), (14.0, 72.0, 392.0, 92.0));
        assert_eq!((KNOB_Y, KNOB_R), (204.0, 24.0));
        assert_eq!(KNOB_X, [90.0, 180.0, 270.0, 360.0]);
        // 井在标题带下面、旋钮上面；四个名字夹在中间，不压井也不压旋钮的命中区。
        assert!(WELL.y >= 34.0 + 30.0 && WELL.bottom() < KNOB_Y - KNOB_R - 3.0);
        assert_eq!(LABELS.len(), CONTROLS.len());
        for (k, (x, y, name)) in LABELS.iter().enumerate() {
            if let Control::Knob { cx, .. } = &CONTROLS[k] {
                assert_eq!(*x, *cx, "{name} 没对准旋钮");
            }
            assert_eq!(*y, 166.0, "{name}");
            assert!(*y >= WELL.bottom(), "{name} 压到井了");
            assert!(*y + 10.0 <= KNOB_Y - KNOB_R, "{name} 压到旋钮的命中区");
        }
    }

    /// 每个值写成文字再读回来还是同一个值；`text` 的格式和题面一致，认不出的输入不猜。
    #[test]
    fn text_and_parse_round_trip() {
        for (k, setting) in SETTINGS.iter().enumerate() {
            for v in setting.range.0..=setting.range.1 {
                let t = text(k, v);
                assert_eq!(parse(k, &t), Some(v), "{} 的 {v}：{t}", setting.id);
            }
        }
        assert_eq!(text(LENGTH, 125), "125ms");
        assert_eq!(text(REPEATS, 4), "4");
        assert_eq!(text(SMOOTH, 50), "50%");
        assert_eq!(text(MIX, 60), "60%");
        // 不带单位、大写、越界都认，最后夹回范围。
        assert_eq!(parse(LENGTH, "500"), Some(500));
        assert_eq!(parse(LENGTH, "125MS"), Some(125));
        assert_eq!(parse(LENGTH, "999"), Some(500));
        assert_eq!(parse(REPEATS, "0"), Some(1));
        assert_eq!(parse(SMOOTH, "150%"), Some(100));
        assert_eq!(parse(MIX, "60%"), Some(60));
        // 认不出的输入不猜。
        assert_eq!(parse(MIX, ""), None);
        assert_eq!(parse(MIX, "abc"), None);
    }

    /// 四个预设都写全了四个值，而且都在参数范围里。
    #[test]
    fn presets_are_complete_and_in_range() {
        assert_eq!(PRESETS.len(), 4);
        for (name, values) in PRESETS {
            assert_eq!(values.len(), SETTINGS.len(), "{name} 少写了参数");
            for (k, &v) in values.iter().enumerate() {
                let (lo, hi) = SETTINGS[k].range;
                assert!((lo..=hi).contains(&v), "{name} 的 {} 越界：{v}", SETTINGS[k].id);
            }
        }
    }
}
