//! DS Rewind：DS Studio Mobile 的磁带倒放 / 变速效果。DSP 在本 crate 的 [`dsp`]，不碰 `ds-dsp`。
//!
//! 1.5 秒的环形缓冲一直在录输入；读指针以 Speed / 100 的速率在磁带里走，反向时取负、往回走。Speed 与
//! FWD / REV 的改变按 Brake 平滑（越大越慢），所以扫速是磁带变调；读出的湿声过一只 Tone 低通，再和干声
//! 按 Mix 混合。细节见 [`dsp::Rewind`]。
//!
//! 界面是深蓝黑面板 + 紫蓝强调色：顶上 34 px 标题带（左竖条 + 分隔线），下面是 FWD / REV 分段按钮；中间
//! 一块井——上一行正向轨迹、下一行反向轨迹，两个箭头分别指右 / 指左、长度随 Speed，当前那条亮；井中央
//! 一只磁带盘，盘外一圈虚线、一条横穿的虚线当磁带；底下一排四个旋钮（Speed / Brake / Tone / Mix），数值
//! 由框架画在旋钮下面。

mod dsp;

use std::f32::consts::TAU;

use ds_kit::{Control, Kind, Levels, Mark, Setting, SmallFx, Sound, Spec};
use nih_plug::prelude::*;
use os_ui::{Canvas, Color, Font, Rect};

/// 参数下标：顺序固定（保存状态按顺序读）。
const SPEED: usize = 0;
const REVERSE: usize = 1;
const BRAKE: usize = 2;
const TONE: usize = 3;
const MIX: usize = 4;

/// Reverse 的两档名字：0 = FWD、1 = REV。
const REVERSE_NAMES: [&str; 2] = ["FWD", "REV"];

/// 五个设置：播放速率（%）、方向（0 / 1）、变速平滑（%）、音色（%）、干湿比（%）。
const SETTINGS: [Setting; 5] = [
    Setting { id: "speed", name: "Speed", range: (5, 100), start: 100, magnet: Some(100) },
    Setting { id: "reverse", name: "Reverse", range: (0, 1), start: 0, magnet: None },
    Setting { id: "brake", name: "Brake", range: (0, 100), start: 40, magnet: Some(0) },
    Setting { id: "tone", name: "Tone", range: (0, 100), start: 50, magnet: Some(50) },
    Setting { id: "mix", name: "Mix", range: (0, 100), start: 60, magnet: Some(0) },
];

/// 面板 420×256：标题带 0..34、方向按钮 44..62、井 72..160、旋钮名字 172、四个旋钮 204。
const SIZE: (u32, u32) = (420, 256);

/// 标题带的高度。
const HEAD_H: f32 = 34.0;

/// 中间的井：宽 392、高 88。
const WELL: Rect = Rect::new(14.0, 72.0, 392.0, 88.0);

/// 井里的两行轨迹、中央磁带盘与轨迹的左右端。
const TRACK_X0: f32 = 50.0;
const TRACK_X1: f32 = 397.0;
const FWD_Y: f32 = 96.0;
const REV_Y: f32 = 140.0;
const REEL_Y: f32 = 118.0;

/// 四个旋钮：cy = 204、r = 18，名字画在 172。
const KNOB_Y: f32 = 204.0;
const KNOB_R: f32 = 18.0;
const KNOB_X: [f32; 4] = [90.0, 190.0, 290.0, 380.0];

/// 四个旋钮 + 一条 FWD / REV 分段按钮。
const CONTROLS: [Control; 5] = [
    Control::Knob { id: "speed", cx: KNOB_X[0], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "brake", cx: KNOB_X[1], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "tone", cx: KNOB_X[2], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "mix", cx: KNOB_X[3], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Segments { id: "reverse", x0: 24.0, x1: 140.0, y: 44.0, names: &REVERSE_NAMES },
];

/// 旋钮名字（旋钮的 caption 留空，好让框架把实时数值画在旋钮下面）。
const LABELS: [(f32, f32, &'static str); 4] = [
    (KNOB_X[0], 172.0, "SPEED"),
    (KNOB_X[1], 172.0, "BRAKE"),
    (KNOB_X[2], 172.0, "TONE"),
    (KNOB_X[3], 172.0, "MIX"),
];

// ---------------------------------------------------------------------------------------------------------------
// 配色：深蓝黑面板 + 紫蓝强调色

/// 面板底色：深蓝黑竖向渐变。
const PANEL_TOP: Color = Color::rgb(0x1A1E26);
const PANEL_BOTTOM: Color = Color::rgb(0x0F1218);
/// 标题带：比面板亮一档。
const HEAD: Color = Color::rgb(0x232833);
/// 井底与网格。
const WELL_BG: Color = Color::rgb(0x0A0D12);
const GRID: Color = Color::rgb(0x2A3140);
/// 强调色：紫蓝（标题、箭头、磁带盘、旋钮弧线）。
const ACCENT: Color = Color::rgb(0x9A8CF0);
/// 面板上的亮字 / 淡字。
const INK: Color = Color::rgb(0xDCDEE6);
const DIM: Color = Color::rgb(0x7F8697);

const TITLE: Font = Font::new(11).bold();
const SUB: Font = Font::new(7).bold();
const TINY: Font = Font::new(7);

/// 四个工厂预设：名字 + 五个整数，顺序同 [`SETTINGS`]（speed, reverse, brake, tone, mix）。
const PRESETS: &[(&str, &[i32])] = &[
    ("Half Speed", &[50, 0, 40, 50, 60]),
    ("Tape Stop", &[5, 0, 90, 40, 70]),
    ("Reverse", &[100, 1, 40, 50, 80]),
    ("Warp", &[75, 1, 20, 60, 50]),
];

pub const SPEC: &Spec = &Spec {
    name: "DS Rewind",
    word: "REWIND",
    about: "DS Studio's tape rewind",
    settings: &SETTINGS,
    version: None,
    any_version: false,
    fields: &[],
    tail: &[],
    blank: None,
    locate: None,
    size: SIZE,
    cards: &[],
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
    // 读的是缓冲里的旧声音：输入停了之后宿主还要继续跑块，倒放 / 尾巴才收得干净。
    rings: true,
};

/// 存进去的整数和给人看的文字的换算：速率 / 平滑 / 音色 / 干湿都是 %，方向写 FWD / REV。
fn text(setting: usize, v: i32) -> String {
    match setting {
        SPEED | BRAKE | TONE | MIX => format!("{v}%"),
        REVERSE => if v == 1 { "REV".to_owned() } else { "FWD".to_owned() },
        _ => format!("{v}"),
    }
}

/// `text` 的逆：方向认 FWD / REV（大小写都认，也认 0 / 1），其余认 `%` 后缀和不带单位的纯数字，
/// 最后夹回范围。
fn parse(setting: usize, s: &str) -> Option<i32> {
    let t = s.trim();
    if setting == REVERSE {
        if t.eq_ignore_ascii_case("rev") {
            return Some(1);
        }
        if t.eq_ignore_ascii_case("fwd") {
            return Some(0);
        }
    }
    // 把尾巴上的单位字母和百分号一起去掉，剩下的当数字。
    let t = t.trim_end_matches(|c: char| c.is_ascii_alphabetic() || c == '%').trim();
    let f: f64 = t.parse().ok()?;
    if !f.is_finite() {
        return None;
    }
    let (lo, hi) = SETTINGS[setting].range;
    Some((f.round() as i32).clamp(lo, hi))
}

struct RewindSound {
    dsp: dsp::Rewind,
    v: [i32; 5],
}

impl Sound for RewindSound {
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
        // Tone 0..100 % 换成 500..12000 Hz 的截止频率。
        let tone_hz = 500.0 + v[TONE].clamp(0, 100) as f64 * 115.0;
        self.dsp.process(
            left,
            right,
            v[SPEED] as f64, // % 由 DSP 夹回 5..100
            v[REVERSE],      // 0 = FWD、其余 = 倒放
            v[BRAKE] as f64, // % 由 DSP 换成平滑时间常数
            tone_hz,         // Hz
            v[MIX] as f64,   // % 由 DSP 换成 0..1
        );
    }
}

fn sound(rate: u32, v: &[i32]) -> Box<dyn Sound> {
    let mut s = RewindSound { dsp: dsp::Rewind::new(rate as f64), v: [0; 5] };
    s.v = std::array::from_fn(|i| SETTINGS[i].start);
    s.set(v);
    Box::new(s)
}

/// `Spec::backdrop`：深蓝黑的竖向渐变 + 顶上一条 34 px 标题带 + 下缘一条紫蓝分隔线 + 标题前一道紫蓝竖条。
fn backdrop(c: &mut Canvas, r: Rect) {
    c.fill_rect_gradient(r, PANEL_TOP, PANEL_BOTTOM, 0.0);
    // 标题带：亮一档的横条，下缘一条淡紫蓝细线收边。
    c.fill_rect(Rect::new(0.0, 0.0, r.w, HEAD_H), HEAD);
    c.fill_rect(Rect::new(0.0, HEAD_H - 1.0, r.w, 1.0), ACCENT.with_alpha(80));
    // 插件名前面一道紫蓝竖条。
    c.fill_rrect(Rect::new(10.0, 7.0, 3.0, 10.0), 1.5, ACCENT);
}

/// 一块深色井：圆角底、一像素边、八竖三横的网格。
fn well(c: &mut Canvas, r: Rect) {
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

/// 横虚线：从 `x0` 到 `x1`、在 `y` 上一段实一段空地画过去（横穿磁带盘的那条磁带）。
fn dashed_line(c: &mut Canvas, x0: f32, x1: f32, y: f32) {
    const DASH: f32 = 5.0;
    const GAP: f32 = 4.0;
    let mut x = x0;
    while x < x1 {
        let w = DASH.min(x1 - x);
        c.fill_rect(Rect::new(x, y, w, 1.0), ACCENT.with_alpha(45));
        x += DASH + GAP;
    }
}

/// 一圈短弧组成的虚线（磁带盘的转动标记）。
fn dashed_ring(c: &mut Canvas, cx: f32, cy: f32, r: f32, col: Color) {
    const DASHES: usize = 16;
    let step = TAU / DASHES as f32;
    for i in 0..DASHES {
        c.arc(cx, cy, r, i as f32 * step, step * 0.55, 1.2, col);
    }
}

/// 井中央的磁带盘：实线外圈、外面一圈虚线、三根辐条和中间的轴。
fn reel(c: &mut Canvas, cx: f32, cy: f32, r: f32) {
    // 先把盘面里的虚线盖掉，盘面才干净。
    c.fill_circle(cx, cy, r + 1.0, WELL_BG);
    c.stroke_circle(cx, cy, r, 1.5, ACCENT.with_alpha(150));
    dashed_ring(c, cx, cy, r + 2.0, ACCENT.with_alpha(55));
    c.stroke_circle(cx, cy, r - 4.5, 1.0, GRID);
    for i in 0..3 {
        let a = i as f32 * (TAU / 3.0) - 0.5;
        let (sa, ca) = (a.sin(), a.cos());
        c.line(cx + ca * 6.0, cy + sa * 6.0, cx + ca * (r - 5.0), cy + sa * (r - 5.0), 1.0, ACCENT.with_alpha(90));
    }
    c.fill_circle(cx, cy, 4.0, ACCENT.with_alpha(220));
    c.fill_circle(cx, cy, 1.5, WELL_BG);
}

/// 一条运动轨迹：略暗的轨道 + 一个箭头；`leftward` 时箭头指左，`hot` 时用满强调色并加一层光。
fn track(c: &mut Canvas, x0: f32, x1: f32, y: f32, leftward: bool, len: f32, hot: bool) {
    // 轨道：整条都画出来，箭头只占其中随 Speed 变长的一段。
    c.fill_rrect(Rect::new(x0, y - 2.0, x1 - x0, 4.0), 2.0, GRID.with_alpha(80));
    let col = if hot { ACCENT } else { ACCENT.with_alpha(60) };
    let (start, tip) = if leftward { (x1, x1 - len) } else { (x0, x0 + len) };
    if hot {
        c.line(start, y, tip, y, 6.0, ACCENT.with_alpha(30));
    }
    c.line(start, y, tip, y, 2.0, col);
    let tail = if leftward { tip + 8.0 } else { tip - 8.0 };
    c.polyline(&[(tail, y - 4.5), (tip, y), (tail, y + 4.5)], 2.0, col);
}

/// `Spec::paint`：标题 / 副标题、井里的正向与反向轨迹、磁带盘和井顶读数。
///
/// 旋钮的名字由 [`LABELS`] 画在旋钮上方，数值由框架用强调色画在旋钮下面。
fn paint(c: &mut Canvas, _area: Rect, v: &[i32], _levels: Levels) {
    let speed = v.get(SPEED).copied().unwrap_or(100).clamp(5, 100);
    let reverse = v.get(REVERSE).copied().unwrap_or(0) != 0;
    let brake = v.get(BRAKE).copied().unwrap_or(40).clamp(0, 100);
    let tone = v.get(TONE).copied().unwrap_or(50).clamp(0, 100);
    let mix = v.get(MIX).copied().unwrap_or(60).clamp(0, 100);

    // 标题带上的插件名与副标题（标题带的底在 backdrop 里画）。
    c.text(TITLE, 18.0, 5.0, ACCENT, "DS REWIND");
    let tw = c.text_width(TITLE, "DS REWIND");
    c.text(SUB, (18.0 + tw + 8.0).round(), 9.0, DIM, "TAPE SPEED");

    // 方向按钮上面一行小标。
    c.text(TINY, 24.0, 34.0, DIM, "DIRECTION");

    well(c, WELL);
    // 井顶一行小字：左边是磁带长度，右边是当前速率与方向。
    c.text(TINY, WELL.x + 9.0, WELL.y + 5.0, DIM, "TAPE 1.5 s");
    let dir = if reverse { "REV" } else { "FWD" };
    c.text_right(TINY, WELL.right() - 9.0, WELL.y + 5.0, INK, &format!("SPEED {speed}% · {dir}"));

    // 横穿井与磁带盘的虚线：磁带本身。
    dashed_line(c, WELL.x + 16.0, WELL.right() - 16.0, REEL_Y);
    // 两条轨迹：正向在上一行指右，反向在下一行指左，长度随 Speed；当前那条亮。
    let len = 60.0 + 250.0 * speed as f32 / 100.0;
    track(c, TRACK_X0, TRACK_X1, FWD_Y, false, len, !reverse);
    track(c, TRACK_X0, TRACK_X1, REV_Y, true, len, reverse);
    // 磁带盘压在虚线之后画，别让虚线穿进盘面。
    reel(c, 210.0, REEL_Y, 18.0);
    // 井底读数。
    c.text(TINY, WELL.x + 9.0, WELL.bottom() - 13.0, DIM, &format!("BRAKE {brake}% · TONE {tone}% · MIX {mix}%"));
}

pub struct DsRewindKind;

impl Kind for DsRewindKind {
    const SPEC: &'static Spec = SPEC;
    const CLAP_ID: &'static str = "org.openstudio.ds-rewind";
    const CLAP_DESCRIPTION: &'static str = "DS Studio's tape rewind";
    const CLAP_FEATURES: &'static [ClapFeature] = &[ClapFeature::AudioEffect, ClapFeature::Delay];
    const VST3_CLASS_ID: [u8; 16] = *b"DSStudioRewind00";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] = &[Vst3SubCategory::Fx, Vst3SubCategory::Delay];
}

pub type DsRewind = SmallFx<DsRewindKind>;

#[cfg(not(feature = "linked"))]
nih_export_clap!(DsRewind);
#[cfg(not(feature = "linked"))]
nih_export_vst3!(DsRewind);
os_plugkit::linked_clap_entry!(DsRewind);

#[cfg(test)]
mod tests {
    use super::*;

    /// 五个参数、五个控件，全在 420×256 面板的可画区（8..412 × 28..244）里，每个参数正好一个控件；
    /// 方向按钮条在井上方，旋钮与旋钮名字在井下面。
    #[test]
    fn one_control_per_setting_and_all_inside_the_panel() {
        assert_eq!(SPEC.size, (420, 256));
        assert_eq!(SPEC.settings.len(), 5);
        assert_eq!(SPEC.controls.len(), SETTINGS.len(), "控件数必须等于参数数");
        assert_eq!(SPEC.labels.len(), 4, "四个旋钮各一个名字");
        assert!(SPEC.cards.is_empty(), "面板整块自绘，不再套卡片");

        for control in SPEC.controls {
            match control {
                Control::Knob { id, cx, cy, r, .. } => {
                    // 旋钮的命中区是 cx ± (r + 3)、cy ± (r + 3)。
                    let (left, right) = (*cx - *r - 3.0, *cx + *r + 3.0);
                    let (top, bottom) = (*cy - *r - 3.0, *cy + *r + 3.0);
                    assert!(left >= 8.0 && right <= 412.0, "{id} 的左右出了面板：{left}..{right}");
                    assert!(top >= 28.0 && bottom <= 244.0, "{id} 的上下出了面板：{top}..{bottom}");
                    assert!(top > WELL.bottom(), "{id} 压到了井");
                    assert!(SPEC.settings.iter().any(|s| s.id == *id), "{id} 没有对应的参数");
                }
                Control::Segments { id, x0, x1, y, names } => {
                    let setting = SPEC
                        .settings
                        .iter()
                        .position(|s| s.id == *id)
                        .unwrap_or_else(|| panic!("{id} 没有对应的参数"));
                    // 一档一格：档数必须和参数范围一样多。
                    let (lo, hi) = SPEC.settings[setting].range;
                    let names: &[&str] = names;
                    assert_eq!(names.len() as i32, hi - lo + 1, "{id} 的档数与参数的 {lo}..{hi} 对不上");
                    assert_eq!(names, &["FWD", "REV"][..]);
                    assert!(*x0 >= 8.0 && *x1 <= 412.0, "{id} 的按钮条左右出了面板");
                    assert!(*y >= 31.0 && *y + 18.0 <= 244.0, "{id} 的按钮条上下出了面板");
                    assert!(*y + 18.0 <= WELL.y, "{id} 的按钮条压到了井");
                }
                _ => panic!("DS Rewind 只有四个旋钮和一条 FWD / REV 分段按钮"),
            }
        }

        // 反过来：每个参数也都能找到一个控件。
        for setting in SPEC.settings {
            assert!(SPEC.controls.iter().any(|c| c.id() == setting.id), "{} 没有对应控件", setting.id);
        }

        // 旋钮名字在井下面，四个名字各在一个旋钮正上方。
        for &(cx, top, name) in SPEC.labels {
            assert!(top >= WELL.bottom(), "{name} 压到了井");
            assert!(top + 12.0 <= 244.0, "{name} 出了面板");
            assert!(
                SPEC.controls.iter().any(|c| matches!(c, Control::Knob { cx: kx, .. } if *kx == cx)),
                "{name} 不在旋钮上方"
            );
        }
        assert_eq!(WELL.right(), 406.0);
    }

    /// 存成整数的值显示成文字，再解析回来还是同一个值；方向认 FWD / REV，越界夹回范围。
    #[test]
    fn values_round_trip_through_text() {
        for (k, setting) in SETTINGS.iter().enumerate() {
            for v in setting.range.0..=setting.range.1 {
                let shown = text(k, v);
                let back = parse(k, &shown).unwrap_or_else(|| panic!("{} 的 {v} 显示为 {shown} 解不回来", setting.id));
                assert_eq!(back, v, "{} 的 {v} 显示为 {shown} 后解析成了 {back}", setting.id);
                assert_eq!(text(k, back), shown, "{} 的 {v} 来回一趟文字变了", setting.id);
            }
        }

        assert_eq!(text(SPEED, 50), "50%");
        assert_eq!(text(BRAKE, 40), "40%");
        assert_eq!(text(TONE, 50), "50%");
        assert_eq!(text(MIX, 60), "60%");
        assert_eq!(text(REVERSE, 0), "FWD");
        assert_eq!(text(REVERSE, 1), "REV");

        assert_eq!(parse(REVERSE, "fwd"), Some(0));
        assert_eq!(parse(REVERSE, "REV"), Some(1));
        assert_eq!(parse(REVERSE, "0"), Some(0));
        assert_eq!(parse(REVERSE, "1"), Some(1));
        assert_eq!(parse(SPEED, " 75 % "), Some(75));
        // 越界夹回范围。
        assert_eq!(parse(SPEED, "200"), Some(100));
        assert_eq!(parse(SPEED, "0"), Some(5));
        assert_eq!(parse(BRAKE, "-5"), Some(0));
        assert_eq!(parse(REVERSE, "9"), Some(1));
        assert_eq!(parse(MIX, "200"), Some(100));
        // 认不出的输入不猜。
        assert_eq!(parse(SPEED, ""), None);
        assert_eq!(parse(SPEED, "abc"), None);
    }

    /// 四个预设都写全了五个值，而且都在参数范围里。
    #[test]
    fn presets_are_complete_and_in_range() {
        assert_eq!(SPEC.presets.len(), 4);
        for (name, values) in SPEC.presets {
            assert_eq!(values.len(), SETTINGS.len(), "{name} 少写了参数");
            for (k, &v) in values.iter().enumerate() {
                let (lo, hi) = SETTINGS[k].range;
                assert!((lo..=hi).contains(&v), "{name} 的 {} 越界：{v}", SETTINGS[k].id);
            }
        }
    }
}
