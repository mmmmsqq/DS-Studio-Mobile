//! DS Drive：DS Studio Mobile 的饱和器，DSP 是 Gridline mini pack 的 "Burn"（`ds-dsp::Burn`）。
//!
//! 六种曲线（Warm / Tube / Hard / Fold / Sine / Step）都由 `ds_dsp::burn` 给出；这个 crate 只负责
//! 参数、外壳和编辑器。
//!
//! 界面照 EPSM 参考截图里同一族的失真面板（`DS FILTER/…Choongtai Warp`、`Waveshaper` 在模块列表
//! 里出现在 FILTER 组上方，但这批截图只截到列表、没截到它们的面板；最近的面板是 `…Choongtai
//! Rungs` 与 `…Choongtai Shaper`）：深蓝灰面板、石板灰井、琥珀色（amber）强调色。左边正方形井里画
//! **传输曲线**（-1..1 的网格 + 对角参考线 + 按 Type / Drive / Bias / Output 现算的折线），右侧五个
//! 旋钮（DRIVE / BIAS / TONE / OUTPUT / MIX）和一排 Type 分段按钮。

use ds_kit::{Control, Kind, Levels, Mark, Setting, SmallFx, Sound, Spec};
use nih_plug::prelude::*;
use os_ui::{Canvas, Color, Font, Rect};

/// 参数下标。
const DRIVE: usize = 0;
const TYPE: usize = 1;
const BIAS: usize = 2;
const TONE: usize = 3;
const OUTPUT: usize = 4;
const MIX: usize = 5;

/// 六种饱和曲线的名字，顺序与 `ds_dsp::burn(kind, x)` 的 kind 一致。
const TYPE_NAMES: [&str; 6] = ["Warm", "Tube", "Hard", "Fold", "Sine", "Step"];

/// 六个参数，范围照抄 Gridline mini pack 的 Burn：Drive 0..36 dB（0.1 dB 一格）、Bias / Tone
/// -100..100 %、Output -24..+12 dB（0.1 dB 一格）、Mix 0..100 %。
const SETTINGS: [Setting; 6] = [
    Setting { id: "drive", name: "Drive", range: (0, 360), start: 120, magnet: None },
    Setting { id: "type", name: "Type", range: (0, 5), start: 0, magnet: None },
    Setting { id: "bias", name: "Bias", range: (-100, 100), start: 0, magnet: Some(0) },
    Setting { id: "tone", name: "Tone", range: (-100, 100), start: 0, magnet: Some(0) },
    Setting { id: "output", name: "Output", range: (-240, 120), start: 0, magnet: Some(0) },
    Setting { id: "mix", name: "Mix", range: (0, 100), start: 100, magnet: None },
];

/// 面板 420×256。卡片留空：整块面板、标题、传输曲线井都由 [`backdrop`] 与 [`paint`] 自绘。
const SIZE: (u32, u32) = (420, 256);

/// 左边正方形的传输曲线井：横轴输入 -1..1，纵轴输出 -1..1。
const WELL: Rect = Rect::new(14.0, 34.0, 158.0, 158.0);

/// 右侧五个旋钮：上排 Drive / Bias / Tone，下排 Output / Mix；半径 20。
const KNOB_R: f32 = 20.0;
const ROW1_Y: f32 = 66.0;
const ROW2_Y: f32 = 146.0;
const COL_X: [f32; 3] = [214.0, 294.0, 374.0];
const MID_X: [f32; 2] = [254.0, 334.0];

/// 控件数与参数数相同：五个旋钮 + 一排 Type 分段按钮。
const CONTROLS: [Control; 6] = [
    Control::Knob { id: "drive", cx: COL_X[0], cy: ROW1_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "bias", cx: COL_X[1], cy: ROW1_Y, r: KNOB_R, caption: "", bipolar: true },
    Control::Knob { id: "tone", cx: COL_X[2], cy: ROW1_Y, r: KNOB_R, caption: "", bipolar: true },
    Control::Knob { id: "output", cx: MID_X[0], cy: ROW2_Y, r: KNOB_R, caption: "", bipolar: true },
    Control::Knob { id: "mix", cx: MID_X[1], cy: ROW2_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Segments { id: "type", x0: 182.0, x1: 408.0, y: 204.0, names: &TYPE_NAMES },
];

/// 旋钮名字（caption 留空，好让框架把实时数值画在旋钮下面）。
const LABELS: [(f32, f32, &'static str); 5] = [
    (COL_X[0], 33.0, "DRIVE"),
    (COL_X[1], 33.0, "BIAS"),
    (COL_X[2], 33.0, "TONE"),
    (MID_X[0], 112.0, "OUTPUT"),
    (MID_X[1], 112.0, "MIX"),
];

// ---------------------------------------------------------------------------------------------------------------
// 配色：琥珀色（saturation 的暖黄）+ 深蓝灰面板

const PANEL_TOP: Color = Color::rgb(0x272F38);
const PANEL_BOTTOM: Color = Color::rgb(0x1D242B);
const HEADER: Color = Color::rgb(0x2C353F);
const BODY_FILL: Color = Color::rgb(0x2A323B);
const BODY_LINE: Color = Color::rgb(0x35404A);
const WELL_FILL: Color = Color::rgb(0x141A21);
const WELL_LINE: Color = Color::rgb(0x35414C);
const GRID: Color = Color::rgb(0x2A343E);
const GRID_MID: Color = Color::rgb(0x3C4854);
const ACCENT: Color = Color::rgb(0xE5C15A);
const CURVE: Color = Color::rgb(0xF0CE63);
const INK: Color = Color::rgb(0xD8DFE6);
const DIM: Color = Color::rgb(0x8C98A4);
const FAINT: Color = Color::rgb(0x66727D);

const TITLE: Font = Font::condensed(18, 0).bold();
const SUBTITLE: Font = Font::new(8).bold();
const SMALL: Font = Font::new(9).bold();

pub const SPEC: &Spec = &Spec {
    name: "DS Drive",
    word: "DRIVE",
    about: "DS Studio's drive",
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
    presets: &[],
    rings: false,
};

/// 面板底色：深蓝灰的竖向渐变，顶上一条略亮的标题带，下面一条淡强调色分隔线。
fn backdrop(c: &mut Canvas, panel: Rect) {
    c.fill_rect_gradient(panel, PANEL_TOP, PANEL_BOTTOM, 0.0);
    c.fill_rect(Rect::new(0.0, 0.0, panel.w, 30.0), HEADER);
    c.fill_rect(Rect::new(0.0, 30.0, panel.w, 1.0), ACCENT.with_alpha(70));
    // 机身：一块比外框略亮的圆角面板，井和旋钮都落在它上面（截图里的卡片就是这个层次）。
    let body = Rect::new(8.0, 31.0, panel.w - 16.0, panel.h - 43.0);
    c.fill_rrect(body, 8.0, BODY_FILL);
    c.stroke_rrect(body.inset(0.5), 8.0, 1.0, BODY_LINE);
}

fn text(setting: usize, v: i32) -> String {
    match setting {
        DRIVE => format!("{:.1}dB", v as f32 / 10.0),
        OUTPUT => {
            if v <= -240 {
                "-INFdB".to_owned()
            } else {
                format!("{:+.1}dB", v as f32 / 10.0)
            }
        }
        BIAS | TONE | MIX => format!("{}%", v),
        TYPE => TYPE_NAMES
            .get(v.clamp(0, 5) as usize)
            .copied()
            .unwrap_or("Warm")
            .to_owned(),
        _ => format!("{v}"),
    }
}

fn parse(setting: usize, s: &str) -> Option<i32> {
    let t = s.trim().trim_end_matches("dB").trim_end_matches('%');
    match setting {
        TYPE => TYPE_NAMES
            .iter()
            .position(|n| n.eq_ignore_ascii_case(t))
            .map(|i| i as i32),
        _ => {
            let f: f32 = t.parse().ok()?;
            let scaled = match setting {
                DRIVE | OUTPUT => f * 10.0,
                _ => f,
            };
            let (lo, hi) = SETTINGS[setting].range;
            Some((scaled.round() as i32).clamp(lo, hi))
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// 传输曲线：和 `ds_dsp::burn` 同一套形状（输入先乘 drive、加 bias，再减掉 bias 处的静态偏移）

/// `ds_dsp::burn` 的六种曲线（与 DSP 里的实现逐行一致，只用来画图）。
fn burn(kind: i32, x: f64) -> f64 {
    match kind.clamp(0, 5) {
        1 => {
            if x >= 0.0 { x.tanh() } else { (1.6 * x).tanh() / 1.6 * 1.25 }
        }
        2 => x.clamp(-1.0, 1.0),
        3 => {
            let t = (x.abs() + 1.0) % 4.0;
            let y = if t < 2.0 { t - 1.0 } else { 3.0 - t };
            if x >= 0.0 { y } else { -y }
        }
        4 => x.sin(),
        5 => (x.tanh() * 4.0).round() / 4.0,
        _ => x.tanh(),
    }
}

/// 当前参数下输入 `x`（-1..1）经过 Type / Drive / Bias / Output 之后的输出（未夹紧）。
fn shaped(v: &[i32], x: f64) -> f64 {
    let kind = v.get(TYPE).copied().unwrap_or(0).clamp(0, 5);
    let drive_db = v.get(DRIVE).copied().unwrap_or(120) as f64 / 10.0;
    let out_db = v.get(OUTPUT).copied().unwrap_or(0) as f64 / 10.0;
    let bias = v.get(BIAS).copied().unwrap_or(0) as f64 / 100.0 * 0.5;
    let d = 10f64.powf(drive_db / 20.0);
    let o = 10f64.powf(out_db / 20.0);
    (burn(kind, x * d + bias) - burn(kind, bias)) * o
}

/// 井里的横向输入坐标：x = -1..1。
fn in_x(well: Rect, x: f32) -> f32 {
    well.x + 6.0 + (x.clamp(-1.0, 1.0) + 1.0) * 0.5 * (well.w - 12.0)
}

/// 井里的纵向输出坐标：y = -1..1（+1 在上）。
fn out_y(well: Rect, y: f32) -> f32 {
    well.bottom() - 6.0 - (y.clamp(-1.0, 1.0) + 1.0) * 0.5 * (well.h - 12.0)
}

/// 画井：圆角深色底 + 1 px 边框、-1 / 0 / +1 的网格、对角参考线。
fn well_frame(c: &mut Canvas, well: Rect) {
    c.fill_rrect(well, 6.0, WELL_FILL);
    c.stroke_rrect(well.inset(0.5), 6.0, 1.0, WELL_LINE);
    for g in [-1.0f32, -0.5, 0.0, 0.5, 1.0] {
        let col = if g == 0.0 { GRID_MID } else { GRID };
        let x = in_x(well, g).round();
        let y = out_y(well, g).round();
        c.fill_rect(Rect::new(x, well.y + 5.0, 1.0, well.h - 10.0), col);
        c.fill_rect(Rect::new(well.x + 5.0, y, well.w - 10.0, 1.0), col);
    }
    // 对角参考线（y = x），虚线画，方便看出曲线把哪一段压弯了。
    for i in 0..8 {
        let a = i as f32 / 8.0;
        let b = (i as f32 + 0.55) / 8.0;
        let (ax, ay) = (in_x(well, -1.0 + 2.0 * a), out_y(well, -1.0 + 2.0 * a));
        let (bx, by) = (in_x(well, -1.0 + 2.0 * b), out_y(well, -1.0 + 2.0 * b));
        c.line(ax, ay, bx, by, 1.0, GRID_MID.with_alpha(150));
    }
}

/// `Spec::paint`：标题、传输曲线井（网格 + 对角参考线 + 曲线）、Type 条的小标和读数。
fn paint(c: &mut Canvas, _area: Rect, v: &[i32], _levels: Levels) {
    c.text(TITLE, 14.0, 3.0, ACCENT, "DRIVE");
    c.text(SUBTITLE, 14.0, 22.0, FAINT, "SATURATION · SIX CURVES");

    well_frame(c, WELL);

    // 传输曲线：输入 -1..1 上取 161 个点，输出夹在 ±1（硬削时贴在上下边）。
    let mut pts = Vec::with_capacity(161);
    for i in 0..=160 {
        let t = i as f32 / 160.0;
        let x = -1.0 + 2.0 * t;
        let y = shaped(v, x as f64).clamp(-1.0, 1.0) as f32;
        pts.push((in_x(WELL, x), out_y(WELL, y)));
    }
    c.polyline(&pts, 4.0, CURVE.with_alpha(45));
    c.polyline(&pts, 1.8, CURVE);

    // 井下面的说明：画的是什么 + 当前曲线的名字与驱动量。
    c.text(SMALL, 14.0, 198.0, DIM, "TRANSFER");
    let kind = v.get(TYPE).copied().unwrap_or(0).clamp(0, 5) as usize;
    let read = format!(
        "{} · DRIVE {:+.1} dB",
        TYPE_NAMES[kind],
        v.get(DRIVE).copied().unwrap_or(120) as f32 / 10.0,
    );
    c.text_clip(SMALL, 14.0, 212.0, 158.0, INK, &read);

    // Type 按钮条的小标，以及右上角当前的输出增益。
    c.text(SMALL, 182.0, 190.0, DIM, "TYPE");
    let out = v.get(OUTPUT).copied().unwrap_or(0);
    let out = if out <= -240 { "-INF".to_owned() } else { format!("{:+.1} dB", out as f32 / 10.0) };
    let w = c.text_width(SMALL, &out);
    c.text(SMALL, 408.0 - w, 10.0, INK, &out);
}

struct Sound2 {
    dsp: ds_dsp::Burn,
    v: [i32; 6],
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
            v[TYPE],
            v[BIAS] as f64 / 100.0,
            v[TONE] as f64 / 100.0,
            v[DRIVE] as f64 / 10.0,
            v[OUTPUT] as f64 / 10.0,
            v[MIX] as f64 / 100.0,
        );
    }
}

fn sound(rate: u32, v: &[i32]) -> Box<dyn Sound> {
    let mut s = Sound2 { dsp: ds_dsp::Burn::default(), v: [0; 6] };
    let mut starts = [0i32; 6];
    for (i, slot) in starts.iter_mut().enumerate() {
        *slot = SETTINGS[i].start;
    }
    s.set_sample_rate(rate);
    s.v = starts;
    s.set(v);
    Box::new(s)
}

pub struct DsDriveKind;

impl Kind for DsDriveKind {
    const SPEC: &'static Spec = SPEC;
    const CLAP_ID: &'static str = "org.openstudio.ds-drive";
    const CLAP_DESCRIPTION: &'static str = "DS Studio's drive";
    const CLAP_FEATURES: &'static [ClapFeature] = &[ClapFeature::AudioEffect, ClapFeature::Distortion];
    const VST3_CLASS_ID: [u8; 16] = *b"DSStudioDrive000";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] = &[Vst3SubCategory::Fx, Vst3SubCategory::Distortion];
}

pub type DsDrive = SmallFx<DsDriveKind>;

#[cfg(not(feature = "linked"))]
nih_export_clap!(DsDrive);
#[cfg(not(feature = "linked"))]
nih_export_vst3!(DsDrive);
os_plugkit::linked_clap_entry!(DsDrive);

#[cfg(test)]
mod tests {
    use super::*;

    /// 六个参数、六个控件，全在 420×256 面板的可画区里，每个参数正好一个控件。
    #[test]
    fn one_control_per_setting_and_all_inside_the_panel() {
        assert_eq!(SPEC.size, (420, 256));
        assert_eq!(SPEC.settings.len(), 6);
        assert_eq!(SPEC.controls.len(), SPEC.settings.len(), "控件数必须等于参数数");
        assert!(SPEC.cards.is_empty(), "面板整块自绘，不再套卡片");

        for control in SPEC.controls {
            match control {
                Control::Knob { id, cx, cy, r, .. } => {
                    let (l, rr) = (*cx - *r - 3.0, *cx + *r + 3.0);
                    let (t, b) = (*cy - *r - 3.0, *cy + *r + 3.0);
                    assert!(l >= 8.0 && rr <= 412.0, "{id} 的左右出了面板：{l}..{rr}");
                    assert!(t >= 28.0 && b <= 244.0, "{id} 的上下出了面板：{t}..{b}");
                    assert!(SPEC.settings.iter().any(|s| s.id == *id), "{id} 没有对应的参数");
                }
                Control::Segments { id, x0, x1, y, names } => {
                    let setting = SPEC.settings.iter().position(|s| s.id == *id).expect("type 参数");
                    let (lo, hi) = SPEC.settings[setting].range;
                    assert_eq!(names.len() as i32, hi - lo + 1);
                    assert!(*x0 >= 8.0 && *x1 <= 412.0);
                    assert!(*y >= 31.0 && *y + 18.0 <= 244.0);
                }
                _ => panic!("失真插件只应有旋钮和 Type 按钮条"),
            }
        }

        for setting in SPEC.settings {
            assert!(SPEC.controls.iter().any(|c| c.id() == setting.id), "{} 没有对应控件", setting.id);
        }
    }

    /// 传输曲线的几个已知点：Hard 在 ±1 处削平、Fold 不出 ±1、Warm 在 0 附近近似线性、
    /// Output 的增益作用在曲线上。
    #[test]
    fn the_transfer_curve_matches_the_shaper() {
        // Hard（Type 2）、Drive 0 dB、Output 0 dB。
        let hard = [0, 2, 0, 0, 0, 100];
        assert!((shaped(&hard, 3.0) - 1.0).abs() < 1e-9);
        assert!((shaped(&hard, -3.0) + 1.0).abs() < 1e-9);
        // Fold（Type 3）在任何输入下都被折进 ±1。
        let fold = [0, 3, 0, 0, 0, 100];
        for i in -20..=20 {
            let y = shaped(&fold, i as f64 / 5.0);
            assert!((-1.0..=1.0).contains(&y), "Fold 在 {} 处折出了 {y}", i as f64 / 5.0);
        }
        // Warm（Type 0）在 0 附近是 x·tanh'(0) ≈ x。
        let warm = [0, 0, 0, 0, 0, 100];
        assert!((shaped(&warm, 0.001) - 0.001).abs() < 1e-6);
        // Output -6 dB：曲线按 10^(-6/20) 缩小。
        let quiet = [0, 0, 0, 0, -60, 100];
        let ratio = shaped(&quiet, 0.5) / shaped(&warm, 0.5);
        assert!((ratio - 10f64.powf(-6.0 / 20.0)).abs() < 1e-9);
    }

    /// 值文字和打字输入能来回对上。
    #[test]
    fn values_round_trip_through_text() {
        assert_eq!(text(DRIVE, 120), "12.0dB");
        assert_eq!(text(TYPE, 1), "Tube");
        assert_eq!(text(BIAS, -25), "-25%");
        assert_eq!(text(OUTPUT, -240), "-INFdB");
        assert_eq!(text(OUTPUT, 30), "+3.0dB");
        assert_eq!(parse(DRIVE, "12dB"), Some(120));
        assert_eq!(parse(TYPE, "fold"), Some(3));
        assert_eq!(parse(OUTPUT, "-INFdB"), Some(-240), "-INF 能解析回 -240（0.1 dB 一格存 -24 dB）");
        assert_eq!(parse(MIX, "50"), Some(50));
    }
}
