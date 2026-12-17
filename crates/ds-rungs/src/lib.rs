//! DS Rungs：DS Studio Mobile 的梯形（ladder）低通。DSP 内联在本 crate 的 [`dsp`]，不碰 `ds-dsp`。
//!
//! 信号链：左右声道各先过 tanh 前级（Drive，增益 `1 + 7 × drive`），再进 4 级一阶低通串联的梯子——末级输出
//! 乘上反馈量（`res / 100 × 3.9`，夹在 3.9 以内）取负送回第一级，每级之后一道 tanh。4 级在截止以上是
//! -24 dB/oct；Resonance 越大反馈越深，截止点上的峰越高，100 % 时贴着自激的边但不会叫起来（环路增益
//! `k / 4 < 1`，非线性又压着幅度）。最后和干声按 Mix 线性混合。
//!
//! 外观是深蓝灰面板（`#171E26`→`#0E1319`）+ 琥珀强调色（`#E0A030`）：顶上一条 34 px 标题带（名字前面一道
//! 琥珀竖条、下缘一条琥珀分隔线），下面一条预设卡片，中间一块近黑的频响井——井里画 20 Hz..20 kHz 的对数
//! 频率轴与 4 级低通的幅频响应（128 点，-24 dB/oct，纵轴 ±24 dB），共振峰上一颗琥珀点，截止频率处一道竖线
//! 标注频率，右上角写 Resonance 读数，最底下一排四个旋钮（Cutoff / Resonance / Drive / Mix）。
//!
//! 面板整块自绘，所以 `display` 留空，井和曲线都在 [`Spec::paint`] 里画；`cards` 只有顶上那张预设卡片
//! （框架把预设按钮画在它的顶部）。

mod dsp;

use ds_kit::{Card, Control, Kind, Levels, Mark, Setting, SmallFx, Sound, Spec};
use nih_plug::prelude::*;
use os_ui::{Canvas, Color, Font, Rect};

/// 参数下标：顺序固定（保存状态按顺序读）。
const CUTOFF: usize = 0;
const RES: usize = 1;
const DRIVE: usize = 2;
const MIX: usize = 3;

/// 四个设置：截止频率（Hz）、共振（%）、过载（%）、干湿比（%）。
const SETTINGS: [Setting; 4] = [
    Setting { id: "cutoff", name: "Cutoff", range: (20, 20_000), start: 600, magnet: None },
    Setting { id: "res", name: "Resonance", range: (0, 100), start: 40, magnet: None },
    Setting { id: "drive", name: "Drive", range: (0, 100), start: 30, magnet: None },
    Setting { id: "mix", name: "Mix", range: (0, 100), start: 100, magnet: Some(100) },
];

/// 面板 420×256：标题带 0..34、预设卡片 34..62、频响井 72..160、旋钮名字 172、四个旋钮 206。
const SIZE: (u32, u32) = (420, 256);

/// 标题带的高度。
const HEAD_H: f32 = 34.0;

/// 顶部预设卡片：框架把四个预设按钮画在这张卡的顶部。
const CARDS: [Card; 1] = [Card { x0: 8.0, x1: 412.0, y0: 34.0, y1: 62.0, heading: "" }];

/// 频响井：左右各留 14，上面让开预设卡片，下面让开旋钮名字。
const WELL: Rect = Rect::new(14.0, 72.0, 392.0, 88.0);

/// 旋钮半径与圆心 y；四个旋钮排成一行（Cutoff / Resonance / Drive / Mix）。
const KNOB_R: f32 = 20.0;
const KNOB_Y: f32 = 206.0;

/// 四个旋钮的圆心横坐标。
const KNOB_X: [f32; 4] = [70.0, 170.0, 270.0, 380.0];

/// 控件数与参数数相同，一个参数一个旋钮。
const CONTROLS: [Control; 4] = [
    Control::Knob { id: "cutoff", cx: KNOB_X[0], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "res", cx: KNOB_X[1], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "drive", cx: KNOB_X[2], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "mix", cx: KNOB_X[3], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: false },
];

/// 旋钮名字（旋钮的 caption 留空，好让框架把实时数值画在旋钮下面）。
const LABELS: [(f32, f32, &'static str); 4] = [
    (KNOB_X[0], 172.0, "CUTOFF"),
    (KNOB_X[1], 172.0, "RESONANCE"),
    (KNOB_X[2], 172.0, "DRIVE"),
    (KNOB_X[3], 172.0, "MIX"),
];

// ---------------------------------------------------------------------------------------------------------------
// 配色（深蓝灰面板 + 琥珀强调色）

/// 面板底色：深蓝灰的竖向渐变。
const PANEL_TOP: Color = Color::rgb(0x171E26);
const PANEL_BOTTOM: Color = Color::rgb(0x0E1319);
/// 标题带：比面板亮一档。
const HEAD: Color = Color::rgb(0x1F2832);
/// 频响井的底、边框与网格。
const WELL_BG: Color = Color::rgb(0x090D11);
const WELL_LINE: Color = Color::rgb(0x25303B);
const GRID: Color = Color::rgb(0x25303B);
/// 强调色：琥珀（标题、竖条、分隔线、曲线、共振峰、截止频率竖线）。
const ACCENT: Color = Color::rgb(0xE0A030);
/// 面板上的亮字与淡字。
const INK: Color = Color::rgb(0xDDE4EA);
const FAINT: Color = Color::rgb(0x7E8B96);

const TITLE: Font = Font::condensed(18, 0).bold();
const SUB: Font = Font::new(8).bold();
const SMALL: Font = Font::new(9).bold();
const TINY: Font = Font::new(7);

/// 四个工厂预设：名字 + 四个整数，顺序同 [`SETTINGS`]（cutoff, res, drive, mix）。
const PRESETS: &[(&str, &[i32])] = &[
    ("Smooth", &[2000, 20, 0, 100]),
    ("Acid", &[500, 85, 40, 100]),
    ("Bass", &[250, 30, 20, 100]),
    ("Scream", &[1200, 95, 70, 100]),
];

pub const SPEC: &Spec = &Spec {
    name: "DS Rungs",
    word: "RUNGS",
    about: "DS Studio's ladder filter",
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

/// 频率的显示：1 kHz 以上写成 `6.0kHz`，不到 1 kHz 写 `600Hz`。
fn freq_text(hz: i32) -> String {
    let hz = hz.clamp(20, 20_000);
    if hz < 1000 { format!("{hz}Hz") } else { format!("{:.1}kHz", hz as f64 / 1000.0) }
}

/// 存进去的整数和给人看的文字的换算。
fn text(setting: usize, v: i32) -> String {
    match setting {
        CUTOFF => freq_text(v),
        RES | DRIVE | MIX => format!("{v}%"),
        _ => format!("{v}"),
    }
}

/// 把「数字 + 单位」拆开（先试长单位，`kHz` 必须在 `Hz` 前面）；没有单位时返回空字符串。
///
/// 单位按小写比对，所以 `KHZ` / `Hz` / `%` 混着写也认。
fn split_unit(s: &str) -> Option<(f32, &'static str)> {
    let lower = s.to_ascii_lowercase();
    for unit in ["khz", "hz", "%"] {
        if lower.ends_with(unit) {
            let cut = s.len().checked_sub(unit.len())?;
            if !s.is_char_boundary(cut) {
                return None;
            }
            let head = s[..cut].trim();
            if head.is_empty() {
                return None;
            }
            let v: f32 = head.parse().ok()?;
            return Some((v, unit));
        }
    }
    let v: f32 = s.parse().ok()?;
    Some((v, ""))
}

/// `text` 的逆：Cutoff 认 kHz / Hz（大小写不论），其余认 `%`，都也认不带后缀的纯数字，最后夹回范围。
fn parse(setting: usize, s: &str) -> Option<i32> {
    let (value, unit) = split_unit(s.trim())?;
    if !value.is_finite() {
        return None;
    }
    // 单位不搭（比如给 Cutoff 写 %、给 Resonance 写 kHz）就当没看懂。
    let scaled = match setting {
        CUTOFF => match unit {
            "khz" => value * 1000.0,
            "hz" | "" => value,
            _ => return None,
        },
        RES | DRIVE | MIX => match unit {
            "%" | "" => value,
            _ => return None,
        },
        _ => return None,
    };
    let (lo, hi) = SETTINGS.get(setting)?.range;
    Some((scaled.round() as i32).clamp(lo, hi))
}

struct RungsSound {
    dsp: dsp::Rungs,
    v: [i32; 4],
}

impl Sound for RungsSound {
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
            v[CUTOFF] as f64,          // Hz
            v[RES] as f64,             // 0..100 %
            v[DRIVE] as f64,           // 0..100 %
            v[MIX] as f64 / 100.0,     // % 换成 0..1
        );
    }
}

fn sound(rate: u32, v: &[i32]) -> Box<dyn Sound> {
    let mut s = RungsSound { dsp: dsp::Rungs::new(rate as f64), v: [0; 4] };
    s.set_sample_rate(rate);
    s.v = std::array::from_fn(|i| SETTINGS[i].start);
    s.set(v);
    Box::new(s)
}

/// `Spec::backdrop`：深蓝灰渐变 + 34 px 标题带 + 下缘一条琥珀分隔线 + 标题前一道琥珀竖条。
fn backdrop(c: &mut Canvas, panel: Rect) {
    c.fill_rect_gradient(panel, PANEL_TOP, PANEL_BOTTOM, 0.0);
    // 标题带：亮一档的横条，下缘一条琥珀细线收边。
    c.fill_rect(Rect::new(0.0, 0.0, panel.w, HEAD_H), HEAD);
    c.fill_rect(Rect::new(0.0, HEAD_H - 1.0, panel.w, 1.0), ACCENT.with_alpha(80));
    // 插件名前面一道琥珀竖条。
    c.fill_rrect(Rect::new(10.0, 7.0, 3.0, 20.0), 1.5, ACCENT);
}

// ---------------------------------------------------------------------------------------------------------------
// 频响井：参数与曲线

/// 画图用的采样率（编辑器里的曲线只是示意，与宿主实际采样率无关；48 kHz 和井里的网格最接近）。
const PLOT_RATE: f64 = 48_000.0;

/// 图上频率的下限 / 上限（Hz）。
const PLOT_MIN_HZ: f32 = 20.0;
const PLOT_MAX_HZ: f32 = 20_000.0;

/// 曲线取多少个点。
const PLOT_POINTS: usize = 320;

/// 井里的 dB 上下限（±24 dB）：曲线超出就贴着边画。
const PLOT_DB: f32 = 24.0;

/// 网格竖线所在的频率（对数轴上每倍频程都有）。
const GRID_HZ: [f32; 10] = [20.0, 50.0, 100.0, 200.0, 500.0, 1000.0, 2000.0, 5000.0, 10_000.0, 20_000.0];

/// 井里留给曲线的那块：上面留一行小字，底下留出频率刻度那一行。
fn plot(well: Rect) -> Rect {
    Rect::new(well.x + 12.0, well.y + 18.0, well.w - 24.0, well.h - 34.0)
}

/// 频率 → 井里的横坐标（对数刻度）。
fn freq_x(well: Rect, hz: f32) -> f32 {
    let a = plot(well);
    let t = (hz.max(PLOT_MIN_HZ) / PLOT_MIN_HZ).log10() / (PLOT_MAX_HZ / PLOT_MIN_HZ).log10();
    a.x + t.clamp(0.0, 1.0) * a.w
}

/// 把 dB 换成井里的纵坐标（0 dB 在中间）。
fn db_y(well: Rect, db: f32) -> f32 {
    let a = plot(well);
    a.cy() - db.clamp(-PLOT_DB, PLOT_DB) / PLOT_DB * (a.h / 2.0)
}

/// 画井：圆角深色底 + 1 px 边框。
fn well_frame(c: &mut Canvas, well: Rect) {
    c.fill_rrect(well, 6.0, WELL_BG);
    c.stroke_rrect(well.inset(0.5), 6.0, 1.0, WELL_LINE);
}

/// 画网格：对数频率竖线 + ±24 / ±12 / 0 dB 横线（0 dB 那条亮一档）。
fn grid(c: &mut Canvas, well: Rect) {
    let a = plot(well);
    if a.w < 4.0 || a.h < 4.0 {
        return;
    }
    for hz in GRID_HZ {
        let x = freq_x(well, hz).round();
        c.fill_rect(Rect::new(x, a.y, 1.0, a.h), GRID);
    }
    for db in [-24.0f32, -12.0, 0.0, 12.0, 24.0] {
        let y = db_y(well, db).round();
        let col = if db == 0.0 { INK.with_alpha(34) } else { GRID };
        c.fill_rect(Rect::new(a.x, y, a.w, 1.0), col);
    }
}

/// 当前参数下的幅频响应：对数频率上取 [`PLOT_POINTS`] 个点，夹到 ±24 dB。
///
/// 曲线画两道（一道带微弱外发光），最高点（共振峰）用一颗琥珀点标出来；res = 0 时曲线是平的，没有峰可标。
fn curve(c: &mut Canvas, well: Rect, cutoff: i32, res: i32) {
    let a = plot(well);
    if a.w < 4.0 || a.h < 4.0 {
        return;
    }
    let mut pts = [(0.0f32, 0.0f32); PLOT_POINTS];
    let mut peak = (0.0f32, 0.0f32);
    let mut best = f32::MIN;
    for (i, p) in pts.iter_mut().enumerate() {
        let t = i as f32 / (PLOT_POINTS - 1) as f32;
        let hz = PLOT_MIN_HZ * (PLOT_MAX_HZ / PLOT_MIN_HZ).powf(t);
        let db = dsp::response_db(cutoff as f64, res as f64, hz as f64, PLOT_RATE);
        let db = if db.is_finite() { db.clamp(-PLOT_DB as f64, PLOT_DB as f64) as f32 } else { -PLOT_DB };
        *p = (freq_x(well, hz).round(), db_y(well, db).round());
        if db > best {
            best = db;
            peak = *p;
        }
    }
    // 一条带微弱外发光的曲线（和这一族其它插件同一个画法）。
    c.polyline(&pts, 4.0, ACCENT.with_alpha(45));
    c.polyline(&pts, 1.6, ACCENT);
    if res > 0 {
        c.fill_circle(peak.0, peak.1, 4.5, ACCENT.with_alpha(50));
        c.fill_circle(peak.0, peak.1, 2.4, ACCENT);
    }
}

/// 井里标注截止频率的文字：1 kHz 以上写成 `6.0 kHz`，不到 1 kHz 写 `600 Hz`。
fn cutoff_label(hz: i32) -> String {
    if hz < 1000 { format!("{hz} Hz") } else { format!("{:.1} kHz", hz as f32 / 1000.0) }
}

/// `Spec::paint`：标题 / 副标题、井（网格 + 频响 + 共振峰 + 截止频率竖线 + Resonance 读数 + 频率刻度）。
///
/// 旋钮的名字由 [`LABELS`] 画在旋钮上方，数值由框架用强调色画在旋钮下面。
fn paint(c: &mut Canvas, _area: Rect, v: &[i32], _levels: Levels) {
    let cutoff = v.get(CUTOFF).copied().unwrap_or(600).clamp(20, 20_000);
    let res = v.get(RES).copied().unwrap_or(40).clamp(0, 100);
    let drive = v.get(DRIVE).copied().unwrap_or(30).clamp(0, 100);

    // 标题带上的两行字（标题带的底在 backdrop 里画）。
    c.text(TITLE, 20.0, 5.0, ACCENT, "DS RUNGS");
    c.text(SUB, 20.0, 24.0, FAINT, "LADDER LOWPASS");

    // 井：底、网格、曲线、共振峰。
    well_frame(c, WELL);
    grid(c, WELL);
    curve(c, WELL, cutoff, res);

    let a = plot(WELL);
    if a.w < 4.0 || a.h < 4.0 {
        return;
    }
    // 井顶一行小字：结构、斜率与 Drive 读数；右上角是 Resonance 读数。
    let head = format!("4-POLE LADDER · -24 dB/OCT · DRIVE {drive}%");
    c.text(TINY, WELL.x + 9.0, WELL.y + 5.0, FAINT, &head);
    c.text_right(TINY, WELL.right() - 9.0, WELL.y + 5.0, INK, &format!("RES {res}%"));

    // 截止频率：一道竖线 + 贴着它的频率小字（靠右时往左让，免得写出井外）。
    let cx = freq_x(WELL, cutoff as f32).round();
    c.fill_rect(Rect::new(cx, a.y, 1.0, a.h), ACCENT.with_alpha(90));
    let label = cutoff_label(cutoff);
    let tw = c.text_width(SMALL, &label);
    let lx = if cx + 4.0 + tw <= WELL.right() - 6.0 { cx + 4.0 } else { (cx - 4.0 - tw).max(WELL.x + 6.0) };
    c.text(SMALL, lx.round(), a.y + 1.0, ACCENT, &label);

    // 井底的频率刻度。
    c.text(TINY, WELL.x + 9.0, WELL.bottom() - 12.0, FAINT.with_alpha(170), "20 Hz");
    c.text_right(TINY, WELL.right() - 9.0, WELL.bottom() - 12.0, FAINT.with_alpha(170), "20 kHz");
}

pub struct DsRungsKind;

impl Kind for DsRungsKind {
    const SPEC: &'static Spec = SPEC;
    const CLAP_ID: &'static str = "org.openstudio.ds-rungs";
    const CLAP_DESCRIPTION: &'static str = "DS Studio's ladder filter";
    const CLAP_FEATURES: &'static [ClapFeature] = &[ClapFeature::AudioEffect, ClapFeature::Filter];
    const VST3_CLASS_ID: [u8; 16] = *b"DSStudioRungs000";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] = &[Vst3SubCategory::Fx, Vst3SubCategory::Filter];
}

pub type DsRungs = SmallFx<DsRungsKind>;

#[cfg(not(feature = "linked"))]
nih_export_clap!(DsRungs);
#[cfg(not(feature = "linked"))]
nih_export_vst3!(DsRungs);
os_plugkit::linked_clap_entry!(DsRungs);

#[cfg(test)]
mod tests {
    use super::*;

    /// 四个参数、四个旋钮：每个参数一个控件，每个控件都指向一个参数；预设按参数顺序给满四个值。
    #[test]
    fn one_control_per_setting() {
        assert_eq!(SPEC.size, (420, 256));
        assert_eq!(SPEC.settings.len(), 4);
        assert_eq!(SPEC.controls.len(), SPEC.settings.len(), "控件数必须等于参数数");
        assert_eq!(SPEC.labels.len(), 4, "四个旋钮各一个名字");
        assert_eq!(SPEC.cards.len(), 1, "只有顶上那张预设卡片");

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

    /// 每个控件（含命中区）、每个名字、每张卡片都在 420×256 面板里，而且互不压叠：
    /// 预设卡片在标题带与井之间，井在卡片与名字之间，旋钮在名字下面。
    #[test]
    fn every_control_is_inside_the_panel() {
        let (pw, ph) = (SPEC.size.0 as f32, SPEC.size.1 as f32);
        for control in SPEC.controls {
            match control {
                Control::Knob { id, cx, cy, r, .. } => {
                    // 旋钮的命中区是 cx ± (r + 3)、cy ± (r + 3)。
                    let (left, right) = (cx - r - 3.0, cx + r + 3.0);
                    let (top, bottom) = (cy - r - 3.0, cy + r + 3.0);
                    assert!(left >= 8.0 && right <= pw - 8.0, "{id} 的左右出了面板：{left}..{right}");
                    assert!(top >= 0.0 && bottom <= ph, "{id} 的上下出了面板：{top}..{bottom}");
                    assert!(top >= WELL.bottom(), "{id} 压到井上了（井到 {} 为止）", WELL.bottom());
                }
                _ => panic!("DS Rungs 的控件只该有旋钮"),
            }
        }
        // 旋钮名字也在面板里，而且在井下面、旋钮上方。
        for &(cx, top, name) in SPEC.labels {
            assert!(cx >= 8.0 && cx <= pw - 8.0, "{name} 的名字出了面板");
            assert!(top >= WELL.bottom() && top + 12.0 <= KNOB_Y, "{name} 的名字挡住了旋钮");
        }
        // 卡片在标题带与井之间，不压井；井本身也在面板里。
        for card in SPEC.cards {
            assert!(card.x0 >= 0.0 && card.x1 <= pw, "卡片的左右出了面板：{}..{}", card.x0, card.x1);
            assert!(card.y0 >= HEAD_H && card.y1 <= WELL.y, "卡片的上下压到标题带或井：{}..{}", card.y0, card.y1);
        }
        assert!(WELL.x >= 0.0 && WELL.right() <= pw && WELL.y >= HEAD_H && WELL.bottom() <= ph);
    }

    /// 界面文字和输入的互相换算（含 text → parse 的往返）。
    #[test]
    fn text_and_parse_round_trip() {
        // Cutoff：1 kHz 以上是 kHz，下面是 Hz；parse 认两种后缀与纯数字。
        assert_eq!(text(CUTOFF, 20), "20Hz");
        assert_eq!(text(CUTOFF, 600), "600Hz");
        assert_eq!(text(CUTOFF, 1000), "1.0kHz");
        assert_eq!(text(CUTOFF, 6000), "6.0kHz");
        assert_eq!(text(CUTOFF, 20_000), "20.0kHz");
        assert_eq!(parse(CUTOFF, "600Hz"), Some(600));
        assert_eq!(parse(CUTOFF, "6.0kHz"), Some(6000));
        assert_eq!(parse(CUTOFF, "6.0 KHZ"), Some(6000));
        assert_eq!(parse(CUTOFF, "1500"), Some(1500));
        assert_eq!(parse(CUTOFF, "5"), Some(20), "越界要夹回范围");
        assert_eq!(parse(CUTOFF, "40kHz"), Some(20_000), "越界要夹回范围");

        // Resonance / Drive / Mix：百分数。
        assert_eq!(text(RES, 0), "0%");
        assert_eq!(text(RES, 40), "40%");
        assert_eq!(text(DRIVE, 30), "30%");
        assert_eq!(text(MIX, 100), "100%");
        assert_eq!(parse(RES, "40%"), Some(40));
        assert_eq!(parse(DRIVE, "30"), Some(30));
        assert_eq!(parse(MIX, "100%"), Some(100));
        assert_eq!(parse(MIX, "-5"), Some(0), "越界要夹回范围");

        // 单位不搭的输入当作看不懂。
        assert_eq!(parse(CUTOFF, "12%"), None);
        assert_eq!(parse(RES, "1kHz"), None);
        assert_eq!(parse(RES, ""), None);

        // 往返：显示得下整数值的那几个点，text → parse 应该回到原值。
        let cases: [(usize, &[i32]); 4] = [
            (CUTOFF, &[20, 100, 600, 800, 1000, 1500, 6000, 20_000]),
            (RES, &[0, 40, 85, 100]),
            (DRIVE, &[0, 30, 70, 100]),
            (MIX, &[0, 45, 100]),
        ];
        for (setting, values) in cases {
            for &v in values {
                assert_eq!(parse(setting, &text(setting, v)), Some(v), "{} 的 {v} 没能往返", SETTINGS[setting].id);
            }
        }
    }
}
