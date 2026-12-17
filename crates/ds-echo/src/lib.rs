//! DS Echo：DS Studio Mobile 的立体声延迟。DSP 在 [`dsp`]，不碰 `ds-dsp`。
//!
//! DSP 是两条 2 秒的环形缓冲（左右各一条）、线性插值读、20 ms 一阶平滑的读指针，反馈回路
//! 里串一只 Damp 低通；右声道读 `Time * (1 + Stereo / 100)`，所以 Stereo 拧大时右边比左边晚。
//! 细节见 [`dsp::Echo`]。
//!
//! 界面是深蓝黑面板 + 青绿强调色：顶上 34 px 标题带（青绿竖条 + 分隔线），标题下面是预设条，
//! 中间一块井画一串逐渐变小的回声点和一条反馈衰减曲线，右下角读 `TIME … ms · FB …%`；底下
//! 五个旋钮排一行（Time / Feedback / Damp / Stereo / Mix），数值由框架画在旋钮下面。

mod dsp;

use ds_kit::{Card, Control, Kind, Levels, Mark, Setting, SmallFx, Sound, Spec};
use nih_plug::prelude::*;
use os_ui::{Canvas, Color, Font, Rect};

/// 参数下标：顺序固定（保存状态按顺序读）。
const TIME: usize = 0;
const FEEDBACK: usize = 1;
const DAMP: usize = 2;
const STEREO: usize = 3;
const MIX: usize = 4;

/// 五个设置：延迟时间（毫秒）、反馈量（%）、反馈低通（Hz）、右声道额外延迟（%）、干湿比（%）。
const SETTINGS: [Setting; 5] = [
    Setting { id: "time", name: "Time", range: (1, 2000), start: 350, magnet: None },
    Setting { id: "feedback", name: "Feedback", range: (0, 95), start: 40, magnet: Some(0) },
    Setting { id: "damp", name: "Damp", range: (500, 16_000), start: 8000, magnet: None },
    Setting { id: "stereo", name: "Stereo", range: (0, 100), start: 60, magnet: Some(0) },
    Setting { id: "mix", name: "Mix", range: (0, 100), start: 35, magnet: Some(0) },
];

/// 面板 420×256：标题带 0..34、预设条 34..62、井 68..160、旋钮 174..222。
const SIZE: (u32, u32) = (420, 256);

/// 预设条：和 ds-width / ds-gate 一样，一张空标题的窄卡片放着顶部预设按钮。
const CARDS: [Card; 1] = [Card { x0: 8.0, x1: 412.0, y0: 34.0, y1: 62.0, heading: "" }];

/// 中间的回声井：宽 392、高 92。
const WELL: Rect = Rect::new(14.0, 68.0, 392.0, 92.0);

/// 一行五个旋钮：cy = 198、r = 24，名字画在 160。
const KNOB_Y: f32 = 198.0;
const KNOB_R: f32 = 24.0;
const KNOB_X: [f32; 5] = [60.0, 140.0, 220.0, 300.0, 380.0];

/// 五个旋钮，id 顺序同 [`SETTINGS`]。
const CONTROLS: [Control; 5] = [
    Control::Knob { id: "time", cx: KNOB_X[0], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "feedback", cx: KNOB_X[1], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "damp", cx: KNOB_X[2], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "stereo", cx: KNOB_X[3], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "mix", cx: KNOB_X[4], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: false },
];

/// 旋钮名字（caption 留空，好让框架把实时数值画在旋钮下面）。
const LABELS: [(f32, f32, &'static str); 5] = [
    (KNOB_X[0], 160.0, "TIME"),
    (KNOB_X[1], 160.0, "FEEDBACK"),
    (KNOB_X[2], 160.0, "DAMP"),
    (KNOB_X[3], 160.0, "STEREO"),
    (KNOB_X[4], 160.0, "MIX"),
];

/// 井里最多画 6 个回声点。
const TAPS: usize = 6;

// ---------------------------------------------------------------------------------------------------------------
// 配色：深蓝黑面板 + 青绿强调色

/// 面板底色：深蓝黑竖向渐变。
const PANEL_TOP: Color = Color::rgb(0x15222A);
const PANEL_BOTTOM: Color = Color::rgb(0x0E161C);
/// 标题带：比面板亮一档。
const HEAD: Color = Color::rgb(0x1A2A33);
/// 井底与网格。
const WELL_BG: Color = Color::rgb(0x0A1116);
const GRID: Color = Color::rgb(0x22333D);
/// 强调色：青绿（标题、回声点、衰减曲线、分隔线）。
const ACCENT: Color = Color::rgb(0x6FD6C8);
/// 面板上的亮字 / 淡字。
const INK: Color = Color::rgb(0xD6E2E6);
const DIM: Color = Color::rgb(0x7C8E96);

const TITLE: Font = Font::new(11).bold();
const SUB: Font = Font::new(7).bold();
const SMALL: Font = Font::new(9).bold();
const TINY: Font = Font::new(7);

/// 四个工厂预设：名字 + 五个整数，顺序同 [`SETTINGS`]（time, feedback, damp, stereo, mix）。
const PRESETS: &[(&str, &[i32])] = &[
    ("Slap", &[90, 15, 9000, 20, 30]),
    ("Eighth", &[250, 45, 7000, 60, 35]),
    ("Ping-Pong", &[375, 55, 6000, 100, 45]),
    ("Dub", &[500, 75, 2500, 80, 50]),
];

pub const SPEC: &Spec = &Spec {
    name: "DS Echo",
    word: "ECHO",
    about: "DS Studio's stereo echo",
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
    // 延迟拖尾：输入停了之后宿主还要继续跑块，回声才收得干净。
    rings: true,
};

/// 存进去的整数和给人看的文字换算：Time 是 ms，Feedback / Stereo / Mix 是 %，Damp 小值用 Hz、
/// 大值用 kHz（和原厂面板一样保留一位小数）。
fn text(setting: usize, v: i32) -> String {
    match setting {
        TIME => format!("{v}ms"),
        FEEDBACK | STEREO | MIX => format!("{v}%"),
        DAMP => {
            if v < 1000 {
                format!("{v}Hz")
            } else {
                format!("{:.1}kHz", v as f32 / 1000.0)
            }
        }
        _ => format!("{v}"),
    }
}

/// `text` 的逆：认 kHz（乘 1000）/ Hz / ms / % 后缀（不区分大小写），也认纯数字；最后夹回范围。
fn parse(setting: usize, s: &str) -> Option<i32> {
    let t = s.trim().to_ascii_lowercase();
    let (num, scale) = if let Some(x) = t.strip_suffix("khz") {
        (x, 1000.0)
    } else if let Some(x) = t.strip_suffix("hz") {
        (x, 1.0)
    } else {
        (t.as_str(), 1.0)
    };
    // 其余单位（ms / %）一并去掉，只留数字。
    let num = num.trim().trim_end_matches(|c: char| c.is_ascii_alphabetic() || c == '%').trim();
    let f: f64 = num.parse().ok()?;
    let scaled = f * scale;
    if !scaled.is_finite() {
        return None;
    }
    let (lo, hi) = SETTINGS[setting].range;
    Some((scaled.round() as i32).clamp(lo, hi))
}

struct EchoSound {
    dsp: dsp::Echo,
    v: [i32; 5],
}

impl Sound for EchoSound {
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
            v[FEEDBACK] as f64,
            v[DAMP] as f64,
            v[STEREO] as f64,
            v[MIX] as f64,
        );
    }
}

fn sound(rate: u32, v: &[i32]) -> Box<dyn Sound> {
    let mut s = EchoSound { dsp: dsp::Echo::new(rate as f64), v: [0; 5] };
    s.v = std::array::from_fn(|i| SETTINGS[i].start);
    s.set(v);
    Box::new(s)
}

/// `Spec::backdrop`：竖向渐变 + 34 px 标题带 + 青绿分隔线 + 左上角强调色竖条。
fn backdrop(c: &mut Canvas, panel: Rect) {
    c.fill_rect_gradient(panel, PANEL_TOP, PANEL_BOTTOM, 0.0);
    // 标题带：一条亮一档的横条，下缘一条青绿细线收边。
    c.fill_rect(Rect::new(0.0, 0.0, panel.w, 34.0), HEAD);
    c.fill_rect(Rect::new(0.0, 33.0, panel.w, 1.0), ACCENT.with_alpha(90));
    // 插件名前面一道青绿竖条。
    c.fill_rrect(Rect::new(10.0, 7.0, 3.0, 10.0), 1.5, ACCENT);
}

/// 井：圆角深色底、1 px 边、八竖三横的网格。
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

/// 井里画衰减曲线的区域：左右留边，上方留给「FEEDBACK」小字，下方留给回声点与读数。
const CURVE: Rect = Rect::new(30.0, 88.0, 360.0, 34.0);

/// 反馈衰减曲线：横轴是第 1..6 次回声，纵轴是 `feedback^k`（相对第一次回声的幅度）。
fn decay_curve(c: &mut Canvas, feedback: i32) {
    let fb = (feedback.clamp(0, 95) as f32 / 100.0).clamp(0.0, 0.95);
    let mut pts = Vec::with_capacity(97);
    for i in 0..=96 {
        let t = i as f32 / 96.0;
        let amp = fb.powf((TAPS - 1) as f32 * t);
        pts.push((CURVE.x + CURVE.w * t, (CURVE.bottom() - CURVE.h * amp)));
    }
    // 曲线下面垫一层淡绿光，再画实线。
    c.polyline(&pts, 4.0, ACCENT.with_alpha(28));
    c.polyline(&pts, 1.4, ACCENT.with_alpha(170));
    // 底部的零线，方便看出衰减到哪。
    c.fill_rect(Rect::new(CURVE.x, CURVE.bottom().round(), CURVE.w, 1.0), GRID);
}

/// 一串逐渐变小的回声点：第 k 个点的幅度是 `feedback^k`，最多 [`TAPS`] 个，太弱的不画。
fn echo_dots(c: &mut Canvas, feedback: i32) {
    let fb = (feedback.clamp(0, 95) as f32 / 100.0).clamp(0.0, 0.95);
    let y = 132.0;
    let span = 344.0;
    let x0 = 38.0;
    for k in 0..TAPS {
        let amp = if k == 0 { 1.0 } else { fb.powi(k as i32) };
        // 反馈很小的时候只留一两个点，免得一排看不见的小点。
        if k > 0 && amp < 0.02 {
            break;
        }
        let x = x0 + span * k as f32 / (TAPS - 1) as f32;
        let r = 2.0 + 4.5 * amp;
        // 光晕 + 实心点，越往后越小、越淡。
        c.fill_circle(x, y, r + 2.5, ACCENT.with_alpha((10.0 + 30.0 * amp) as u8));
        c.fill_circle(x, y, r, ACCENT.with_alpha((110.0 + 145.0 * amp).clamp(0.0, 255.0) as u8));
    }
}

/// `Spec::paint`：标题、副标题、回声井（网格 + 衰减曲线 + 回声点 + 读数）。
fn paint(c: &mut Canvas, _area: Rect, v: &[i32], _levels: Levels) {
    // 标题：青绿字，和左上角竖条一个颜色。
    c.text(TITLE, 18.0, 5.0, ACCENT, "DS ECHO");
    let tw = c.text_width(TITLE, "DS ECHO");
    c.text(SUB, (18.0 + tw + 8.0).round(), 9.0, DIM, "TIME / FEEDBACK · STEREO");

    well(c, WELL);
    // 井里的小标：画的什么。
    c.text(TINY, WELL.x + 9.0, WELL.y + 5.0, DIM, "FEEDBACK");

    let feedback = v.get(FEEDBACK).copied().unwrap_or(40);
    decay_curve(c, feedback);
    echo_dots(c, feedback);

    // 右下角读数：Time 与反馈量。
    let time = v.get(TIME).copied().unwrap_or(350);
    let read = format!("TIME {time} ms · FB {feedback}%");
    c.text_right(SMALL, WELL.right() - 9.0, WELL.bottom() - 14.0, INK, &read);
}

pub struct DsEchoKind;

impl Kind for DsEchoKind {
    const SPEC: &'static Spec = SPEC;
    const CLAP_ID: &'static str = "org.openstudio.ds-echo";
    const CLAP_DESCRIPTION: &'static str = "DS Studio's stereo echo";
    const CLAP_FEATURES: &'static [ClapFeature] = &[ClapFeature::AudioEffect, ClapFeature::Delay];
    const VST3_CLASS_ID: [u8; 16] = *b"DSStudioEcho0000";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] = &[Vst3SubCategory::Fx, Vst3SubCategory::Delay];
}

pub type DsEcho = SmallFx<DsEchoKind>;

#[cfg(not(feature = "linked"))]
nih_export_clap!(DsEcho);
#[cfg(not(feature = "linked"))]
nih_export_vst3!(DsEcho);
os_plugkit::linked_clap_entry!(DsEcho);

#[cfg(test)]
mod tests {
    use super::*;

    /// 五个参数、五个控件，全在 420×256 面板的可画区里，每个参数正好一个控件。
    #[test]
    fn one_control_per_setting_and_all_inside_the_panel() {
        assert_eq!(SPEC.size, (420, 256));
        assert_eq!(SPEC.settings.len(), 5);
        assert_eq!(SPEC.controls.len(), SETTINGS.len(), "控件数必须等于参数数");
        assert_eq!(SPEC.labels.len(), SETTINGS.len(), "每个旋钮一个名字");

        for control in SPEC.controls {
            match control {
                Control::Knob { id, cx, cy, r, .. } => {
                    let (l, rr) = (*cx - *r - 3.0, *cx + *r + 3.0);
                    let (t, b) = (*cy - *r - 3.0, *cy + *r + 3.0);
                    assert!(l >= 8.0 && rr <= 412.0, "{id} 的左右出了面板：{l}..{rr}");
                    assert!(t >= 28.0 && b <= 244.0, "{id} 的上下出了面板：{t}..{b}");
                    assert!(SPEC.settings.iter().any(|s| s.id == *id), "{id} 没有对应的参数");
                }
                _ => panic!("DS Echo 只有旋钮"),
            }
        }
        for setting in SPEC.settings {
            assert!(SPEC.controls.iter().any(|c| c.id() == setting.id), "{} 没有对应控件", setting.id);
        }

        // 井在旋钮上方、预设条在标题带下面，互不压到。
        assert!(WELL.y >= CARDS[0].y1, "井压到了预设条");
        assert!(WELL.bottom() <= 160.0, "井压到了旋钮名字");
        assert_eq!(WELL.right(), 406.0);
    }

    /// 值文字和打字输入能来回对上；单位、空格、大小写都认，越界夹回范围。
    #[test]
    fn values_round_trip_through_text() {
        assert_eq!(text(TIME, 350), "350ms");
        assert_eq!(text(FEEDBACK, 40), "40%");
        assert_eq!(text(DAMP, 8000), "8.0kHz");
        assert_eq!(text(DAMP, 500), "500Hz");
        assert_eq!(text(STEREO, 60), "60%");
        assert_eq!(text(MIX, 35), "35%");

        // 每个参数的默认值都必须原样往返。
        for (i, setting) in SETTINGS.iter().enumerate() {
            assert_eq!(parse(i, &text(i, setting.start)), Some(setting.start), "{}", setting.id);
        }
        assert_eq!(parse(TIME, "350ms"), Some(350));
        assert_eq!(parse(TIME, " 350 MS "), Some(350));
        assert_eq!(parse(FEEDBACK, "40%"), Some(40));
        assert_eq!(parse(DAMP, "8.0kHz"), Some(8000));
        assert_eq!(parse(DAMP, "8000Hz"), Some(8000));
        assert_eq!(parse(DAMP, "500"), Some(500));
        assert_eq!(parse(STEREO, "100 %"), Some(100));
        // 夹回范围。
        assert_eq!(parse(TIME, "9999"), Some(2000));
        assert_eq!(parse(TIME, "0"), Some(1));
        assert_eq!(parse(FEEDBACK, "-5"), Some(0));
        assert_eq!(parse(MIX, "200"), Some(100));
        assert_eq!(parse(DAMP, "1kHz"), Some(1000));
        // 认不出的输入不猜。
        assert_eq!(parse(TIME, ""), None);
        assert_eq!(parse(TIME, "abc"), None);
    }

    /// 四个预设都写全了五个值，而且都在参数范围里。
    #[test]
    fn presets_are_complete_and_in_range() {
        assert_eq!(SPEC.presets.len(), 4);
        for (name, values) in SPEC.presets {
            assert_eq!(values.len(), SETTINGS.len(), "{name} 少写了参数");
            for (i, &v) in values.iter().enumerate() {
                let (lo, hi) = SETTINGS[i].range;
                assert!((lo..=hi).contains(&v), "{name} 的 {} 越界：{v}", SETTINGS[i].id);
            }
        }
    }
}
