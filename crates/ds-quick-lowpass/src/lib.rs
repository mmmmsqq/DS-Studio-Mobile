//! DS Quick Lowpass：DS Studio Mobile 的快速低通。两级 RBJ 低通串联成 24 dB/oct，前面挂一级 tanh
//! 过载；DSP 内联在本 crate 的 [`dsp`]，不碰 `ds-dsp`。
//!
//! 三个参数：Cutoff（20 Hz..20 kHz）、Resonance（共振 %，决定两级共用的 Q）、Drive（过载 %）。信号链是
//! 「输入 → tanh 前级 → 两级低通」，左右声道各一套状态；系数每块按参数重算一次。共振把截止点顶起来，
//! 所以默认（cutoff 2 kHz、res 30）听上去是「稍微有点峰的低通」，res = 0 时才是干净的 Butterworth。
//!
//! 外观沿用这一族的深蓝灰面板（`#1B2430`→`#111822`）+ 琥珀强调色（`#E0B050`）：顶上一条 34 px 标题带
//! （名字前面一道琥珀竖条、下缘一条琥珀细线），标题带下面一排预设按钮，中间一块近黑的频响井——井里画
//! 20 Hz..20 kHz 的对数频率轴与两级低通的幅频响应（128 点，纵轴 ±24 dB），截止频率处一道竖线标注频率，
//! 共振峰上一颗琥珀点，最底下一排三个大旋钮（`cy = 204`、`r = 26`）。
//!
//! 面板整块自绘，所以 `display` 留空，井和曲线都在 [`Spec::paint`] 里画；`cards` 只有顶上那张预设条
//! （框架把预设按钮画在它的顶部）。

mod dsp;

use ds_kit::{Card, Control, Kind, Levels, Mark, Setting, SmallFx, Sound, Spec};
use nih_plug::prelude::*;
use os_ui::{Canvas, Color, Font, Rect};

/// 参数下标：顺序固定（保存状态按顺序读）。
const CUTOFF: usize = 0;
const RES: usize = 1;
const DRIVE: usize = 2;

/// 三个设置：截止频率（Hz）、共振（%）、过载（%）。
const SETTINGS: [Setting; 3] = [
    Setting { id: "cutoff", name: "Cutoff", range: (20, 20_000), start: 2000, magnet: None },
    Setting { id: "res", name: "Resonance", range: (0, 100), start: 30, magnet: None },
    Setting { id: "drive", name: "Drive", range: (0, 100), start: 0, magnet: None },
];

/// 面板 420×256：标题带 0..34、预设卡片 34..62、频响井 72..168、旋钮名字 170、三个旋钮 204。
const SIZE: (u32, u32) = (420, 256);

/// 标题带的高度。
const HEAD_H: f32 = 34.0;

/// 顶部预设条：框架把三个预设按钮画在这张卡的顶部。
const CARDS: [Card; 1] = [Card { x0: 8.0, x1: 412.0, y0: 34.0, y1: 62.0, heading: "" }];

/// 旋钮半径与圆心 y；三个大旋钮等距排成一行（Cutoff / Resonance / Drive）。
const KNOB_R: f32 = 26.0;
const KNOB_Y: f32 = 204.0;

/// 三个旋钮的圆心横坐标。
const KNOB_X: [f32; 3] = [110.0, 210.0, 310.0];

/// 控件数与参数数相同，一个参数一个旋钮。
const CONTROLS: [Control; 3] = [
    Control::Knob { id: "cutoff", cx: KNOB_X[0], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "res", cx: KNOB_X[1], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "drive", cx: KNOB_X[2], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: false },
];

/// 旋钮名字（旋钮的 caption 留空，好让框架把数值画在旋钮下面）。
const LABELS: [(f32, f32, &'static str); 3] = [
    (KNOB_X[0], 170.0, "CUTOFF"),
    (KNOB_X[1], 170.0, "RESONANCE"),
    (KNOB_X[2], 170.0, "DRIVE"),
];

/// 频响井：左右各留 14，上面让开预设条，下面让开旋钮名字。
const WELL: Rect = Rect::new(14.0, 72.0, 392.0, 96.0);

// ---------------------------------------------------------------------------------------------------------------
// 配色（深蓝灰面板 + 琥珀强调色）

/// 面板底色：深蓝灰的竖向渐变。
const PANEL_TOP: Color = Color::rgb(0x1B2430);
const PANEL_BOTTOM: Color = Color::rgb(0x11_1822);
/// 标题带：比面板亮一档。
const HEAD: Color = Color::rgb(0x222E3A);
/// 频响井的底与网格。
const WELL_BG: Color = Color::rgb(0x0C1218);
const WELL_LINE: Color = Color::rgb(0x2A3846);
const GRID: Color = Color::rgb(0x26333F);
const GRID_MID: Color = Color::rgb(0x34434F);
/// 强调色：琥珀（标题、竖条、分隔线、曲线、截止频率竖线、共振峰）。
const ACCENT: Color = Color::rgb(0xE0B050);
/// 面板上的亮字与淡字。
const INK: Color = Color::rgb(0xD8E4EC);
const FAINT: Color = Color::rgb(0x7E8F9C);

const TITLE: Font = Font::condensed(18, 0).bold();
const SUB: Font = Font::new(8).bold();
const SMALL: Font = Font::new(9).bold();
const TINY: Font = Font::new(7);

/// 三个工厂预设：名字 + 三个整数，顺序同 [`SETTINGS`]（cutoff, res, drive）。
const PRESETS: &[(&str, &[i32])] = &[
    ("Warm", &[3000, 20, 0]),
    ("Dark", &[800, 40, 10]),
    ("Crush", &[400, 70, 50]),
];

pub const SPEC: &Spec = &Spec {
    name: "DS Quick Lowpass",
    word: "QUICK LOWPASS",
    about: "DS Studio's quick lowpass",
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
    mark: Mark { x: 406.0, y: 250.0, anchor: 1.0, stacked: false },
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

/// 频率的显示：1 kHz 以上写成 `2.00kHz`，不到 1 kHz 写 `250Hz`。
fn freq_text(v: i32) -> String {
    let hz = v.clamp(20, 20_000);
    if hz < 1000 { format!("{hz}Hz") } else { format!("{:.2}kHz", hz as f64 / 1000.0) }
}

/// 存进去的整数和给人看的文字的换算。
fn text(setting: usize, v: i32) -> String {
    match setting {
        CUTOFF => freq_text(v),
        RES | DRIVE => format!("{v}%"),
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

/// `text` 的逆：Cutoff 认 kHz / Hz（大小写不论），Resonance / Drive 认 `%`，都也认不带后缀的纯数字，
/// 最后夹回范围。
fn parse(setting: usize, s: &str) -> Option<i32> {
    let (value, unit) = split_unit(s.trim())?;
    if !value.is_finite() {
        return None;
    }
    let scaled = match setting {
        CUTOFF => match unit {
            "khz" => value * 1000.0,
            "hz" | "" => value,
            _ => return None,
        },
        RES | DRIVE => match unit {
            "%" | "" => value,
            _ => return None,
        },
        _ => return None,
    };
    let (lo, hi) = SETTINGS.get(setting)?.range;
    Some((scaled.round() as i32).clamp(lo, hi))
}

struct QuickLowpassSound {
    dsp: dsp::QuickLowpass,
    v: [i32; 3],
}

impl Sound for QuickLowpassSound {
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
        self.dsp.process(left, right, v[CUTOFF] as f64, v[RES] as f64, v[DRIVE] as f64);
    }
}

fn sound(rate: u32, v: &[i32]) -> Box<dyn Sound> {
    let mut s = QuickLowpassSound { dsp: dsp::QuickLowpass::new(rate as f64), v: [0; 3] };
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
// 频响井：和 DSP 用同一份 RBJ 系数算幅度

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

/// 画网格：对数频率竖线 + 0 / ±12 / ±24 dB 横线（0 dB 那条亮一档）。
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
        let col = if db == 0.0 { GRID_MID } else { GRID };
        c.fill_rect(Rect::new(a.x, y, a.w, 1.0), col);
    }
}

/// 当前参数下的幅频响应：对数频率上取 [`PLOT_POINTS`] 个点，夹到 ±24 dB。
///
/// 曲线画两道（一道带微弱外发光），共振峰（曲线的最高点）用一颗琥珀点标出来；res = 0 时曲线是平的，
/// 没有峰可标。
fn curve(c: &mut Canvas, well: Rect, cutoff: i32, res: i32) {
    let a = plot(well);
    if a.w < 4.0 || a.h < 4.0 {
        return;
    }
    let mut pts = Vec::with_capacity(PLOT_POINTS);
    let mut peak: Option<(f32, f32, f32)> = None;
    for i in 0..PLOT_POINTS {
        let t = i as f32 / (PLOT_POINTS - 1) as f32;
        let hz = PLOT_MIN_HZ * (PLOT_MAX_HZ / PLOT_MIN_HZ).powf(t);
        let db = dsp::response_db(cutoff as f64, res as f64, hz as f64, PLOT_RATE);
        let db = if db.is_finite() { db.clamp(-PLOT_DB as f64, PLOT_DB as f64) as f32 } else { -PLOT_DB };
        let p = (freq_x(well, hz).round(), db_y(well, db).round());
        if peak.is_none_or(|(_, _, best)| db > best) {
            peak = Some((p.0, p.1, db));
        }
        pts.push(p);
    }
    // 一条带微弱外发光的曲线（和这一族其它插件同一个画法）。
    c.polyline(&pts, 4.0, ACCENT.with_alpha(45));
    c.polyline(&pts, 1.6, ACCENT);
    if res > 0 {
        if let Some((x, y, _)) = peak {
            c.fill_circle(x, y, 4.5, ACCENT.with_alpha(50));
            c.fill_circle(x, y, 2.4, ACCENT);
        }
    }
}

/// 井里标注截止频率的文字：1 kHz 以上写成 `2.0 kHz`，不到 1 kHz 写 `400 Hz`。
fn cutoff_label(hz: i32) -> String {
    if hz < 1000 { format!("{hz} Hz") } else { format!("{:.1} kHz", hz as f32 / 1000.0) }
}

/// `Spec::paint`：标题 / 副标题、井（网格 + 频响 + 截止频率竖线 + 共振峰 + 频率刻度 + 读数）。
///
/// 旋钮的名字由 [`LABELS`] 画在旋钮上方，数值由框架用强调色画在旋钮下面。
fn paint(c: &mut Canvas, _area: Rect, v: &[i32], _levels: Levels) {
    let cutoff = v.get(CUTOFF).copied().unwrap_or(2000).clamp(20, 20_000);
    let res = v.get(RES).copied().unwrap_or(30).clamp(0, 100);
    let drive = v.get(DRIVE).copied().unwrap_or(0).clamp(0, 100);

    // 标题带上的两行字（标题带的底在 backdrop 里画）。
    c.text(TITLE, 20.0, 5.0, ACCENT, "DS QUICK LOWPASS");
    c.text(SUB, 20.0, 24.0, FAINT, "24 dB / OCT");

    // 井：底、网格、曲线、共振峰。
    well_frame(c, WELL);
    grid(c, WELL);
    curve(c, WELL, cutoff, res);

    let a = plot(WELL);
    if a.w >= 4.0 && a.h >= 4.0 {
        // 井顶一行小字：对数轴范围、纵轴刻度与两级共用的 Q。
        let q = 0.707 + res as f32 / 100.0 * 1.2;
        let head = format!("LOG 20 Hz – 20 kHz · ±24 dB · Q {q:.2}");
        c.text(TINY, WELL.x + 9.0, WELL.y + 5.0, FAINT, &head);
        // 井右上角的共振 / 过载读数。
        let read = format!("RES {res}% · DRIVE {drive}%");
        c.text_right(TINY, WELL.right() - 9.0, WELL.y + 5.0, INK, &read);

        // 截止频率：一道竖线 + 贴着它的频率小字（靠右时往左让，免得写出井外）。
        let cx = freq_x(WELL, cutoff as f32).round();
        c.fill_rect(Rect::new(cx, a.y, 1.0, a.h), ACCENT.with_alpha(90));
        let label = cutoff_label(cutoff);
        let tw = c.text_width(SMALL, &label);
        let lx = if cx + 4.0 + tw <= WELL.right() - 6.0 { cx + 4.0 } else { (cx - 4.0 - tw).max(WELL.x + 6.0) };
        c.text(SMALL, lx.round(), a.y + 1.0, ACCENT, &label);

        // 井底的频率刻度。
        c.text(TINY, WELL.x + 9.0, WELL.bottom() - 13.0, FAINT.with_alpha(170), "20 Hz");
        c.text_right(TINY, WELL.right() - 9.0, WELL.bottom() - 13.0, FAINT.with_alpha(170), "20 kHz");
    }
}

pub struct DsQuickLowpassKind;

impl Kind for DsQuickLowpassKind {
    const SPEC: &'static Spec = SPEC;
    const CLAP_ID: &'static str = "org.openstudio.ds-quick-lowpass";
    const CLAP_DESCRIPTION: &'static str = "DS Studio's quick lowpass";
    const CLAP_FEATURES: &'static [ClapFeature] = &[ClapFeature::AudioEffect, ClapFeature::Filter];
    const VST3_CLASS_ID: [u8; 16] = *b"DSStudioQuickLp0";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] = &[Vst3SubCategory::Fx, Vst3SubCategory::Filter];
}

pub type DsQuickLowpass = SmallFx<DsQuickLowpassKind>;

#[cfg(not(feature = "linked"))]
nih_export_clap!(DsQuickLowpass);
#[cfg(not(feature = "linked"))]
nih_export_vst3!(DsQuickLowpass);
os_plugkit::linked_clap_entry!(DsQuickLowpass);

#[cfg(test)]
mod tests {
    use super::*;

    /// 三个参数、三个旋钮：每个参数一个控件，每个控件都指向一个参数；预设按参数顺序给满三个值。
    #[test]
    fn one_control_per_setting() {
        assert_eq!(SPEC.size, (420, 256));
        assert_eq!(SPEC.settings.len(), 3);
        assert_eq!(SPEC.controls.len(), SPEC.settings.len(), "控件数必须等于参数数");
        assert_eq!(SPEC.labels.len(), 3, "三个旋钮各一个名字");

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

        // 预设：每个都按参数顺序给满三个值，而且都在范围里。
        assert_eq!(SPEC.presets.len(), 3);
        for (name, values) in SPEC.presets {
            assert_eq!(values.len(), SETTINGS.len(), "{name} 的值的个数不对");
            for (k, &v) in values.iter().enumerate() {
                let (lo, hi) = SETTINGS[k].range;
                assert!((lo..=hi).contains(&v), "{name} 的第 {k} 个值 {v} 越界");
            }
        }
    }

    /// 每个控件（含命中区）都在 420×256 面板里，而且旋钮在井下面、名字在旋钮上面。
    #[test]
    fn every_control_is_inside_the_panel() {
        for control in SPEC.controls {
            match control {
                Control::Knob { id, cx, cy, r, .. } => {
                    // 旋钮的命中区是 cx ± (r + 3)、cy ± (r + 3)。
                    let (left, right) = (cx - r - 3.0, cx + r + 3.0);
                    let (top, bottom) = (cy - r - 3.0, cy + r + 3.0);
                    assert!(left >= 8.0 && right <= 412.0, "{id} 的左右出了面板：{left}..{right}");
                    assert!(top >= 0.0 && bottom <= 256.0, "{id} 的上下出了面板：{top}..{bottom}");
                    assert!(top >= WELL.bottom(), "{id} 压到井上了（井到 {} 为止）", WELL.bottom());
                }
                _ => panic!("DS Quick Lowpass 的控件只该有旋钮"),
            }
        }
        // 预设卡片在标题带下面、井上面。
        for card in SPEC.cards {
            let (x0, x1, y0, y1) = (card.x0, card.x1, card.y0, card.y1);
            assert!(x0 >= 8.0 && x1 <= 412.0, "卡片的左右出了面板：{x0}..{x1}");
            assert!(y0 >= HEAD_H && y1 <= WELL.y, "卡片应该夹在标题带与井之间：{y0}..{y1}");
        }
        // 旋钮名字也在面板里，而且在旋钮上方。
        for &(cx, top, name) in SPEC.labels {
            assert!(cx >= 8.0 && cx <= 412.0, "{name} 的名字出了面板");
            assert!(top >= WELL.bottom() && top + 8.0 <= KNOB_Y, "{name} 的名字挡住了旋钮");
        }
    }

    /// 界面文字和输入的互相换算（含 text → parse 的往返）。
    #[test]
    fn text_and_parse_round_trip() {
        // Cutoff：1 kHz 以上是 kHz，下面是 Hz；parse 认两种后缀与纯数字。
        assert_eq!(text(CUTOFF, 2000), "2.00kHz");
        assert_eq!(text(CUTOFF, 250), "250Hz");
        assert_eq!(text(CUTOFF, 20_000), "20.00kHz");
        assert_eq!(parse(CUTOFF, "2.00kHz"), Some(2000));
        assert_eq!(parse(CUTOFF, "1.5 KHZ"), Some(1500));
        assert_eq!(parse(CUTOFF, "250Hz"), Some(250));
        assert_eq!(parse(CUTOFF, "800"), Some(800));
        assert_eq!(parse(CUTOFF, "5"), Some(20), "越界要夹回范围");

        // Resonance / Drive：百分数。
        assert_eq!(text(RES, 30), "30%");
        assert_eq!(text(DRIVE, 0), "0%");
        assert_eq!(parse(RES, "70%"), Some(70));
        assert_eq!(parse(RES, "40"), Some(40));
        assert_eq!(parse(DRIVE, "100%"), Some(100));
        assert_eq!(parse(DRIVE, "-10"), Some(0), "越界要夹回范围");

        // 单位不搭的输入当作看不懂。
        assert_eq!(parse(CUTOFF, "12%"), None);
        assert_eq!(parse(RES, "1kHz"), None);

        // 往返：显示得下整数值的那些点，text → parse 应该回到原值。
        let cases: [(usize, &[i32]); 3] = [
            (CUTOFF, &[20, 250, 1000, 1500, 2000, 20_000]),
            (RES, &[0, 30, 100]),
            (DRIVE, &[0, 50, 100]),
        ];
        for (setting, values) in cases {
            for &v in values {
                assert_eq!(parse(setting, &text(setting, v)), Some(v), "{} 的 {v} 没能往返", SETTINGS[setting].id);
            }
        }
    }
}
