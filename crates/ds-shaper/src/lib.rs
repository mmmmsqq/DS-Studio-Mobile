//! DS Shaper：DS Studio Mobile 的四曲线波形整形器（TANH / FOLD / SINE / BIT）。DSP 在本 crate 的
//! [`dsp`] 里，不碰 `ds-dsp`。
//!
//! 四个参数按顺序保存：Type（0..3 四档）、Drive（0..100 %，前级增益 1..20 倍）、Bias（-100..100 % 的
//! 输入偏置，做非对称失真）、Mix（0..100 %）。Bias 带来的直流由 DSP 里的一阶高通清掉，输出再过一阶
//! 低通（0.45 × 采样率）。
//!
//! 外观照这一族的失真面板：深蓝灰渐变（`#1B2430`→`#111822`）、橙黄强调色（`#E0A030`）。顶上一道 34 px
//! 标题带（名字前面一道橙黄竖条、下缘一条淡橙分隔线）；标题带下面一条 Type 分段按钮，中间一块近黑井画
//! 当前曲线的输入-输出图（-1..1，128 点，坐标轴与 y = x 对角线都画成淡色），最底下一排三个旋钮
//! （Drive / Bias / Mix）。面板整块自绘，`cards` 留空；四个工厂预设仍然在 [`SPEC`] 里，保存 / 载入与宿主
//! 预设照常。

mod dsp;

use ds_kit::{Control, Kind, Levels, Mark, Setting, SmallFx, Sound, Spec};
use nih_plug::prelude::*;
use os_ui::{Canvas, Color, Font, Rect};

/// 参数下标：顺序固定（保存状态按顺序读），也和 [`PRESETS`] 里整数值的顺序一致。
const TYPE: usize = 0;
/// 前级增益（%）：0..100 映到 1..20 倍。
const DRIVE: usize = 1;
/// 输入偏置（%）：-100..100。
const BIAS: usize = 2;
/// 干湿比（%）。
const MIX: usize = 3;

/// 四种曲线名，顺序就是 DSP 的 kind 下标（0 = TANH … 3 = BIT）。
const TYPE_NAMES: [&str; 4] = ["TANH", "FOLD", "SINE", "BIT"];

/// 四个参数：Type、Drive、Bias、Mix。
const SETTINGS: [Setting; 4] = [
    Setting { id: "type", name: "Type", range: (0, 3), start: 0, magnet: None },
    Setting { id: "drive", name: "Drive", range: (0, 100), start: 40, magnet: None },
    Setting { id: "bias", name: "Bias", range: (-100, 100), start: 0, magnet: Some(0) },
    Setting { id: "mix", name: "Mix", range: (0, 100), start: 100, magnet: Some(100) },
];

/// 面板 420×256：标题带 0..34、Type 按钮条 44..62、传输曲线井 72..160、旋钮名字 172、三个旋钮 206。
const SIZE: (u32, u32) = (420, 256);

/// 标题带的高度。
const HEAD_H: f32 = 34.0;

/// 传输曲线井：整块面板宽减去左右各 14，井高 88。
const WELL: Rect = Rect::new(14.0, 72.0, 392.0, 88.0);

/// 旋钮半径、圆心 y 与三个圆心 x。
const KNOB_R: f32 = 20.0;
const KNOB_Y: f32 = 206.0;
const KNOB_X: [f32; 3] = [110.0, 210.0, 310.0];

/// 旋钮名字的 y。
const LABEL_Y: f32 = 172.0;

/// 控件数与参数数相同，一个参数一个控件：一条 Type 分段按钮 + 三个旋钮。
const CONTROLS: [Control; 4] = [
    Control::Segments { id: "type", x0: 24.0, x1: 260.0, y: 44.0, names: &TYPE_NAMES },
    Control::Knob { id: "drive", cx: KNOB_X[0], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "bias", cx: KNOB_X[1], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: true },
    Control::Knob { id: "mix", cx: KNOB_X[2], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: false },
];

/// 旋钮名字（caption 留空，好让框架把实时数值画在旋钮下面）。
const LABELS: [(f32, f32, &'static str); 3] = [
    (KNOB_X[0], LABEL_Y, "DRIVE"),
    (KNOB_X[1], LABEL_Y, "BIAS"),
    (KNOB_X[2], LABEL_Y, "MIX"),
];

// ---------------------------------------------------------------------------------------------------------------
// 配色（深蓝灰面板 + 橙黄强调色）

/// 面板底色：深蓝灰的竖向渐变。
const PANEL_TOP: Color = Color::rgb(0x1B2430);
const PANEL_BOTTOM: Color = Color::rgb(0x11_1822);
/// 标题带：比面板亮一档。
const HEAD: Color = Color::rgb(0x222E3A);
/// 曲线井的底、边框与网格。
const WELL_BG: Color = Color::rgb(0x0C1218);
const WELL_LINE: Color = Color::rgb(0x2A3846);
const GRID: Color = Color::rgb(0x26333F);
const GRID_MID: Color = Color::rgb(0x34434F);
/// 强调色：橙黄（标题、竖条、曲线、分段按钮的选中格、旋钮弧线）。
const ACCENT: Color = Color::rgb(0xE0A030);
/// 面板上的亮字与淡字。
const INK: Color = Color::rgb(0xD8E4EC);
const FAINT: Color = Color::rgb(0x7E8F9C);

const TITLE: Font = Font::condensed(18, 0).bold();
const SUB: Font = Font::new(8).bold();

/// 四个工厂预设：名字 + 四个整数，顺序同 [`SETTINGS`]（type, drive, bias, mix）。
const PRESETS: &[(&str, &[i32])] = &[
    ("Soft", &[0, 30, 0, 100]),
    ("Fold", &[1, 60, 0, 100]),
    ("Sine", &[2, 50, 0, 100]),
    ("Crush", &[3, 80, 0, 100]),
];

pub const SPEC: &Spec = &Spec {
    name: "DS Shaper",
    word: "SHAPER",
    about: "DS Studio's waveshaper",
    settings: &SETTINGS,
    version: None,
    any_version: false,
    fields: &[],
    tail: &[],
    blank: None,
    locate: None,
    size: SIZE,
    // 面板整块自绘：预设按钮没有卡片可画（Type 按钮条会压住第一张卡片），但预设仍然在这里。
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
    rings: false,
};

/// 存进去的整数和给人看的文字的换算。
fn text(setting: usize, v: i32) -> String {
    match setting {
        TYPE => TYPE_NAMES.get(v.clamp(0, 3) as usize).copied().unwrap_or("TANH").to_owned(),
        DRIVE | MIX => format!("{v}%"),
        BIAS => format!("{:+}%", v),
        _ => format!("{v}"),
    }
}

/// 把尾巴上的单位字母和百分号去掉，剩下的当数字。
fn number(s: &str) -> Option<f32> {
    let t = s.trim_end_matches(|c: char| c.is_ascii_alphabetic() || c == '%').trim();
    t.parse().ok()
}

/// `text` 的逆：Type 认档名（大小写不论）或裸数字，其余认带 / 不带 `%` 的数字，最后夹回范围。
fn parse(setting: usize, s: &str) -> Option<i32> {
    let t = s.trim();
    if setting == TYPE {
        if let Some(i) = TYPE_NAMES.iter().position(|n| n.eq_ignore_ascii_case(t)) {
            return Some(i as i32);
        }
        let f = number(t)?;
        if !f.is_finite() {
            return None;
        }
        return Some((f.round() as i32).clamp(0, TYPE_NAMES.len() as i32 - 1));
    }
    let f = number(t)?;
    if !f.is_finite() {
        return None;
    }
    let (lo, hi) = SETTINGS.get(setting)?.range;
    Some((f.round() as i32).clamp(lo, hi))
}

// ---------------------------------------------------------------------------------------------------------------
// 传输曲线井

/// 井里的横向输入坐标：x = -1..1，左右各留 8 px。
fn in_x(well: Rect, x: f32) -> f32 {
    well.x + 8.0 + (x.clamp(-1.0, 1.0) + 1.0) * 0.5 * (well.w - 16.0)
}

/// 井里的纵向输出坐标：y = -1..1（+1 在上），上下各留 6 px。
fn out_y(well: Rect, y: f32) -> f32 {
    well.bottom() - 6.0 - (y.clamp(-1.0, 1.0) + 1.0) * 0.5 * (well.h - 12.0)
}

/// `Spec::backdrop`：深蓝灰渐变 + 34 px 标题带 + 下缘一条淡橙分隔线 + 标题前一道橙黄竖条。
fn backdrop(c: &mut Canvas, panel: Rect) {
    c.fill_rect_gradient(panel, PANEL_TOP, PANEL_BOTTOM, 0.0);
    // 标题带：亮一档的横条，下缘一条淡橙细线收边。
    c.fill_rect(Rect::new(0.0, 0.0, panel.w, HEAD_H), HEAD);
    c.fill_rect(Rect::new(0.0, HEAD_H - 1.0, panel.w, 1.0), ACCENT.with_alpha(80));
    // 插件名前面一道橙黄竖条。
    c.fill_rrect(Rect::new(10.0, 7.0, 3.0, 20.0), 1.5, ACCENT);
}

/// 画井：圆角深色底 + 1 px 边框、网格、坐标轴（淡）、y = x 对角线（更淡的虚线）。
fn well_frame(c: &mut Canvas, well: Rect) {
    c.fill_rrect(well, 6.0, WELL_BG);
    c.stroke_rrect(well.inset(0.5), 6.0, 1.0, WELL_LINE);
    // 网格：-1 / -0.5 / 0 / +0.5 / +1，0 那两条是坐标轴，亮一档。
    for g in [-1.0f32, -0.5, 0.0, 0.5, 1.0] {
        let col = if g == 0.0 { GRID_MID } else { GRID };
        let x = in_x(well, g).round();
        let y = out_y(well, g).round();
        c.fill_rect(Rect::new(x, well.y + 6.0, 1.0, well.h - 12.0), col);
        c.fill_rect(Rect::new(well.x + 8.0, y, well.w - 16.0, 1.0), col);
    }
    // 对角参考线（y = x），虚线画，方便看出曲线把哪一段压弯了。
    for i in 0..8 {
        let a = i as f32 / 8.0;
        let b = (i as f32 + 0.55) / 8.0;
        let (ax, ay) = (in_x(well, -1.0 + 2.0 * a), out_y(well, -1.0 + 2.0 * a));
        let (bx, by) = (in_x(well, -1.0 + 2.0 * b), out_y(well, -1.0 + 2.0 * b));
        c.line(ax, ay, bx, by, 1.0, GRID_MID.with_alpha(140));
    }
}

/// 画当前参数下的传输曲线：输入 -1..1 上取 128 个点，输出夹在 ±1。
fn curve(c: &mut Canvas, well: Rect, v: &[i32]) {
    let kind = v.get(TYPE).copied().unwrap_or(0).clamp(0, 3);
    let drive = v.get(DRIVE).copied().unwrap_or(40) as f64;
    let bias = v.get(BIAS).copied().unwrap_or(0) as f64;

    let mut pts = Vec::with_capacity(128);
    for i in 0..128 {
        let t = i as f32 / 127.0;
        let x = -1.0 + 2.0 * t;
        let y = dsp::shaped(kind, drive, bias, x as f64).clamp(-1.0, 1.0) as f32;
        pts.push((in_x(well, x), out_y(well, y)));
    }
    // 一条带微弱外发光的曲线（和这一族其它插件同一个画法）。
    c.polyline(&pts, 4.0, ACCENT.with_alpha(45));
    c.polyline(&pts, 1.8, ACCENT);
}

/// `Spec::paint`：标题 / 副标题，井（网格 + 坐标轴 + 对角线 + 曲线），标题带右端的当前档位读数。
fn paint(c: &mut Canvas, _area: Rect, v: &[i32], _levels: Levels) {
    c.text(TITLE, 20.0, 5.0, ACCENT, "DS SHAPER");
    c.text(SUB, 20.0, 24.0, FAINT, "WAVESHAPING");

    // 标题带右端：当前曲线名和驱动量，省得在井里再压字。
    let kind = v.get(TYPE).copied().unwrap_or(0).clamp(0, 3) as usize;
    let read = format!("{} · DRIVE {}%", TYPE_NAMES[kind], v.get(DRIVE).copied().unwrap_or(40));
    c.text_right(SUB, 408.0, 5.0, INK, &read);

    well_frame(c, WELL);
    curve(c, WELL, v);
}

struct ShaperSound {
    dsp: dsp::Shaper,
    v: [i32; 4],
}

impl Sound for ShaperSound {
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
        let kind = v[TYPE].clamp(0, 3);
        self.dsp.process(left, right, kind, v[DRIVE] as f64, v[BIAS] as f64, v[MIX] as f64 / 100.0);
    }
}

fn sound(rate: u32, v: &[i32]) -> Box<dyn Sound> {
    let mut s = ShaperSound { dsp: dsp::Shaper::new(rate as f64), v: [0; 4] };
    s.set_sample_rate(rate);
    s.v = std::array::from_fn(|i| SETTINGS[i].start);
    s.set(v);
    Box::new(s)
}

pub struct DsShaperKind;

impl Kind for DsShaperKind {
    const SPEC: &'static Spec = SPEC;
    const CLAP_ID: &'static str = "org.openstudio.ds-shaper";
    const CLAP_DESCRIPTION: &'static str = "DS Studio's waveshaper";
    const CLAP_FEATURES: &'static [ClapFeature] = &[ClapFeature::AudioEffect, ClapFeature::Distortion];
    const VST3_CLASS_ID: [u8; 16] = *b"DSStudioShaper00";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] = &[Vst3SubCategory::Fx, Vst3SubCategory::Distortion];
}

pub type DsShaper = SmallFx<DsShaperKind>;

#[cfg(not(feature = "linked"))]
nih_export_clap!(DsShaper);
#[cfg(not(feature = "linked"))]
nih_export_vst3!(DsShaper);
os_plugkit::linked_clap_entry!(DsShaper);

#[cfg(test)]
mod tests {
    use super::*;

    /// 四个参数、四个控件（一条 Type 分段按钮 + 三个旋钮），每个参数正好一个控件。
    #[test]
    fn one_control_per_setting() {
        assert_eq!(SPEC.size, (420, 256));
        assert_eq!(SPEC.settings.len(), 4);
        assert_eq!(SPEC.controls.len(), SPEC.settings.len(), "控件数必须等于参数数");
        assert!(SPEC.cards.is_empty(), "面板整块自绘，不再套卡片");

        for control in SPEC.controls {
            assert!(
                SPEC.settings.iter().any(|s| s.id == control.id()),
                "{} 没有对应的参数",
                control.id()
            );
        }
        for setting in SPEC.settings {
            assert!(
                SPEC.controls.iter().any(|c| c.id() == setting.id),
                "{} 没有对应控件",
                setting.id
            );
        }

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

    /// 每个控件（含命中区）都在 420×256 面板的可画区里，而且互不压叠：Type 条在井上方，旋钮在井下方。
    #[test]
    fn every_control_is_inside_the_panel() {
        for control in SPEC.controls {
            match control {
                Control::Knob { id, cx, cy, r, .. } => {
                    // 旋钮的命中区是 cx ± (r + 3)、cy ± (r + 3)。
                    let (left, right) = (cx - r - 3.0, cx + r + 3.0);
                    let (top, bottom) = (cy - r - 3.0, cy + r + 3.0);
                    assert!(left >= 8.0 && right <= 412.0, "{id} 的左右出了面板：{left}..{right}");
                    assert!(top >= 8.0 && bottom <= 248.0, "{id} 的上下出了面板：{top}..{bottom}");
                    assert!(top >= WELL.bottom(), "{id} 压到井上了（井到 {} 为止）", WELL.bottom());
                    assert!(cy - r >= LABEL_Y + 12.0, "{id} 压到名字上了");
                }
                Control::Segments { id, x0, x1, y, names } => {
                    assert_eq!(*id, "type");
                    assert_eq!(*names, &TYPE_NAMES[..]);
                    let k = SPEC.settings.iter().position(|s| s.id == *id).expect("type 参数");
                    let (lo, hi) = SPEC.settings[k].range;
                    assert_eq!(names.len() as i32, hi - lo + 1, "档名个数要等于范围");
                    assert!(*x0 >= 8.0 && *x1 <= 412.0, "{id} 的左右出了面板：{x0}..{x1}");
                    assert!(*y >= HEAD_H && *y + 18.0 <= WELL.y, "{id} 应该夹在标题带与井之间");
                }
                _ => panic!("DS Shaper 的控件只该有分段按钮与旋钮"),
            }
        }
        // 旋钮名字也在面板里，而且在井下方、旋钮上方。
        for &(cx, top, name) in SPEC.labels {
            assert!(cx >= 8.0 && cx <= 412.0, "{name} 的名字出了面板");
            assert!(top >= WELL.bottom() && top + 12.0 <= KNOB_Y, "{name} 的名字位置不对");
        }
    }

    /// 界面文字和输入的互相换算：每个参数的每个取值都能 text → parse 回到原值。
    #[test]
    fn text_and_parse_round_trip() {
        // Type：档名与裸数字都认。
        assert_eq!(text(TYPE, 0), "TANH");
        assert_eq!(text(TYPE, 1), "FOLD");
        assert_eq!(text(TYPE, 2), "SINE");
        assert_eq!(text(TYPE, 3), "BIT");
        assert_eq!(parse(TYPE, "FOLD"), Some(1));
        assert_eq!(parse(TYPE, " bit "), Some(3));
        assert_eq!(parse(TYPE, "2"), Some(2));
        assert_eq!(parse(TYPE, "9"), Some(3), "越界要夹回范围");

        // Drive / Mix：百分数。
        assert_eq!(text(DRIVE, 40), "40%");
        assert_eq!(text(MIX, 100), "100%");
        assert_eq!(parse(DRIVE, "40%"), Some(40));
        assert_eq!(parse(DRIVE, "120"), Some(100), "越界要夹回范围");
        assert_eq!(parse(MIX, "35"), Some(35));

        // Bias：正数带 +，负数原样。
        assert_eq!(text(BIAS, 0), "+0%");
        assert_eq!(text(BIAS, -20), "-20%");
        assert_eq!(text(BIAS, 40), "+40%");
        assert_eq!(parse(BIAS, "+0%"), Some(0));
        assert_eq!(parse(BIAS, "-20"), Some(-20));
        assert_eq!(parse(BIAS, "+40%"), Some(40));

        // 全取值范围往返。
        for (k, setting) in SETTINGS.iter().enumerate() {
            for v in setting.range.0..=setting.range.1 {
                let t = text(k, v);
                assert_eq!(parse(k, &t), Some(v), "{} 的 {v} 显示成 {t} 后没能往返", setting.id);
            }
        }

        // 看不懂的输入。
        assert_eq!(parse(DRIVE, "loud"), None);
        assert_eq!(parse(MIX, "1kHz"), Some(1), "单位不搭也只抠数字");
    }
}
