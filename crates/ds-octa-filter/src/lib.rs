//! DS Octa Filter：DS Studio Mobile 的 8 极点滤波器。DSP 内联在本 crate 的 [`dsp`]，不碰 `ds-dsp`。
//!
//! 信号链：左右声道各先过 tanh 前级（Drive，增益 `1 + 9 × drive`），再串 4 级 RBJ 二阶节（8 极点，LP / BP /
//! HP 三档），最后和干声按 Mix 线性混合。每级的基准 Q 依次是 0.54 / 1.31 / 1.31 / 0.54（0.54 × 1.31 ≈ 0.707，
//! 两段一对是 4 阶 Butterworth，两对串成 8 阶）；Resonance（0..100 %）在基准 Q 上乘 1..1.8，Q 有上限
//! （最高 1.31 × 1.8 ≈ 2.36），所以不会自激。
//!
//! 外观是深蓝灰面板（`#1B2430`→`#111822`）+ 青绿强调色（`#5FD0B0`）：顶上一条 34 px 标题带（名字前面一道青绿
//! 竖条、下缘一条青绿分隔线），下面一条 Mode 分段按钮条，中间一块近黑的频响井——井里画 20 Hz..20 kHz 的对数
//! 频率轴与 4 级 biquad 相乘的幅频响应（128 点，纵轴 ±24 dB），截止频率处一道竖线标注频率、右上角写最高一级的
//! Q，最底下一排四个旋钮（Cutoff / Resonance / Drive / Mix）。
//!
//! 面板整块自绘，所以 `cards` 留空（预设按钮不画）；预设仍然在 [`SPEC`] 里，保存 / 载入与宿主预设照常。

mod dsp;

use ds_kit::{Control, Kind, Levels, Mark, Setting, SmallFx, Sound, Spec};
use nih_plug::prelude::*;
use os_ui::{Canvas, Color, Font, Rect};

/// 参数下标：顺序固定（保存状态按顺序读）。
const MODE: usize = 0;
/// 截止频率（Hz）。
const CUTOFF: usize = 1;
/// 共振（%）。
const RES: usize = 2;
/// 过载（%）。
const DRIVE: usize = 3;
/// 干湿比（%）。
const MIX: usize = 4;

/// Mode 的三档名字，顺序就是 DSP 的模式下标（0 = LP / 1 = BP / 2 = HP）。
const MODE_NAMES: [&str; 3] = ["LP", "BP", "HP"];

/// 五个设置：Mode、Cutoff（Hz）、Resonance（%）、Drive（%）、Mix（%）。
const SETTINGS: [Setting; 5] = [
    Setting { id: "mode", name: "Mode", range: (0, 2), start: 0, magnet: None },
    Setting { id: "cutoff", name: "Cutoff", range: (20, 20_000), start: 800, magnet: None },
    Setting { id: "res", name: "Resonance", range: (0, 100), start: 20, magnet: None },
    Setting { id: "drive", name: "Drive", range: (0, 100), start: 0, magnet: None },
    Setting { id: "mix", name: "Mix", range: (0, 100), start: 100, magnet: Some(100) },
];

/// 面板 420×256：标题带 0..34、Mode 按钮条 44..62、频响井 72..158、旋钮名字 174、四个旋钮 204。
const SIZE: (u32, u32) = (420, 256);

/// 标题带的高度。
const HEAD_H: f32 = 34.0;

/// 频响井：左右各留 14，上沿在 Mode 按钮条（44..62）下面。
const WELL: Rect = Rect::new(14.0, 72.0, 392.0, 86.0);

/// 旋钮半径与圆心 y；四个旋钮等距排成一行（Cutoff / Resonance / Drive / Mix）。
const KNOB_R: f32 = 16.0;
const KNOB_Y: f32 = 204.0;

/// 四个旋钮的圆心横坐标。
const KNOB_X: [f32; 4] = [80.0, 180.0, 280.0, 380.0];

/// 控件数与参数数相同，一个参数一个控件：Mode 一条分段按钮 + 四个旋钮。
const CONTROLS: [Control; 5] = [
    Control::Segments { id: "mode", x0: 24.0, x1: 200.0, y: 44.0, names: &MODE_NAMES },
    Control::Knob { id: "cutoff", cx: KNOB_X[0], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "res", cx: KNOB_X[1], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "drive", cx: KNOB_X[2], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "mix", cx: KNOB_X[3], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: false },
];

/// 旋钮名字（旋钮的 caption 留空，好让框架把实时数值画在旋钮下面）。
const LABELS: [(f32, f32, &'static str); 4] = [
    (KNOB_X[0], 174.0, "CUTOFF"),
    (KNOB_X[1], 174.0, "RES"),
    (KNOB_X[2], 174.0, "DRIVE"),
    (KNOB_X[3], 174.0, "MIX"),
];

// ---------------------------------------------------------------------------------------------------------------
// 配色（深蓝灰面板 + 青绿强调色）

/// 面板底色：深蓝灰的竖向渐变。
const PANEL_TOP: Color = Color::rgb(0x1B2430);
const PANEL_BOTTOM: Color = Color::rgb(0x11_1822);
/// 标题带：比面板亮一档。
const HEAD: Color = Color::rgb(0x222E3A);
/// 频响井的底、边框与网格。
const WELL_BG: Color = Color::rgb(0x0C1218);
const WELL_LINE: Color = Color::rgb(0x2A3846);
const GRID: Color = Color::rgb(0x26333F);
const GRID_MID: Color = Color::rgb(0x34434F);
/// 强调色：青绿（标题带的分隔线、竖条、旋钮弧线、曲线、分段按钮的选中格）。
const ACCENT: Color = Color::rgb(0x5FD0B0);
/// 面板上的亮字与淡字。
const INK: Color = Color::rgb(0xD8E4EC);
const FAINT: Color = Color::rgb(0x7E8F9C);

const TITLE: Font = Font::condensed(18, 0).bold();
const SUB: Font = Font::new(8).bold();
const SMALL: Font = Font::new(9).bold();
const TINY: Font = Font::new(7);

/// 四个工厂预设：名字 + 五个整数，顺序同 [`SETTINGS`]（mode, cutoff, res, drive, mix）。
const PRESETS: &[(&str, &[i32])] = &[
    ("Sweep", &[0, 1200, 45, 10, 100]),
    ("Acid", &[0, 600, 80, 35, 100]),
    ("Band", &[1, 1500, 60, 0, 100]),
    ("Thin", &[2, 300, 30, 0, 100]),
];

pub const SPEC: &Spec = &Spec {
    name: "DS Octa Filter",
    word: "OCTA FILTER",
    about: "DS Studio's 8-pole filter",
    settings: &SETTINGS,
    version: None,
    any_version: false,
    fields: &[],
    tail: &[],
    blank: None,
    locate: None,
    size: SIZE,
    // 面板整块自绘，不套卡片（预设按钮也就不画）。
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

/// 频率的显示：1 kHz 以上写成 `8.0kHz`，不到 1 kHz 写 `800Hz`。
fn freq_text(hz: i32) -> String {
    let hz = hz.clamp(20, 20_000);
    if hz < 1000 { format!("{hz}Hz") } else { format!("{:.1}kHz", hz as f64 / 1000.0) }
}

/// 存进去的整数和给人看的文字的换算。
fn text(setting: usize, v: i32) -> String {
    match setting {
        MODE => MODE_NAMES.get(v.clamp(0, 2) as usize).copied().unwrap_or("LP").to_owned(),
        CUTOFF => freq_text(v),
        RES | DRIVE | MIX => format!("{v}%"),
        _ => format!("{v}"),
    }
}

/// 把「数字 + 单位」拆开（先试长单位，`kHz` 必须在 `Hz` 前面）；没有单位时返回空字符串。
///
/// 单位按小写比对，所以 `KHZ` / `%` 混着写也认。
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

/// 档位名（大小写不论）或裸数字 → 夹回范围的下标。
fn choice(names: &[&str], s: &str) -> Option<i32> {
    if let Some(i) = names.iter().position(|n| n.eq_ignore_ascii_case(s)) {
        return Some(i as i32);
    }
    let f: f32 = s.parse().ok()?;
    Some((f.round() as i32).clamp(0, names.len() as i32 - 1))
}

/// `text` 的逆：认档名、kHz / Hz / % 后缀（大小写不论），也认不带后缀的纯数字，最后夹回范围。
fn parse(setting: usize, s: &str) -> Option<i32> {
    let t = s.trim();
    if setting == MODE {
        return choice(&MODE_NAMES, t);
    }
    let (value, unit) = split_unit(t)?;
    if !value.is_finite() {
        return None;
    }
    // 单位不搭（比如给 Cutoff 写 %）就当没看懂。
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

/// 把存着的参数推给 DSP（每块一次，跟这一族插件的做法一致）。
fn push(engine: &mut dsp::OctaFilter, v: &[i32], left: &mut [f32], right: &mut [f32]) {
    let n = |i: usize, d: i32| v.get(i).copied().unwrap_or(d);
    engine.process(
        left,
        right,
        n(MODE, 0).clamp(0, 2),
        n(CUTOFF, 800) as f64,
        n(RES, 20) as f64,
        n(DRIVE, 0) as f64,
        n(MIX, 100) as f64 / 100.0,
    );
}

struct OctaSound {
    dsp: dsp::OctaFilter,
    v: [i32; 5],
}

impl Sound for OctaSound {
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
        push(&mut self.dsp, &v, left, right);
    }
}

fn sound(rate: u32, v: &[i32]) -> Box<dyn Sound> {
    let mut s = OctaSound { dsp: dsp::OctaFilter::new(rate as f64), v: [0; 5] };
    s.set_sample_rate(rate);
    s.v = std::array::from_fn(|i| SETTINGS[i].start);
    s.set(v);
    Box::new(s)
}

/// `Spec::backdrop`：深蓝灰渐变 + 34 px 标题带 + 下缘一条青绿分隔线 + 标题前一道青绿竖条。
fn backdrop(c: &mut Canvas, panel: Rect) {
    c.fill_rect_gradient(panel, PANEL_TOP, PANEL_BOTTOM, 0.0);
    // 标题带：亮一档的横条，下缘一条青绿细线收边。
    c.fill_rect(Rect::new(0.0, 0.0, panel.w, HEAD_H), HEAD);
    c.fill_rect(Rect::new(0.0, HEAD_H - 1.0, panel.w, 1.0), ACCENT.with_alpha(80));
    // 插件名前面一道青绿竖条。
    c.fill_rrect(Rect::new(10.0, 7.0, 3.0, 20.0), 1.5, ACCENT);
}

// ---------------------------------------------------------------------------------------------------------------
// 频响曲线：和 DSP 用同一份 RBJ 系数算幅度（4 级相乘）

/// 画图用的采样率（编辑器里的曲线只是示意，与宿主实际采样率无关；48 kHz 和井里的网格最接近）。
const PLOT_RATE: f64 = 48_000.0;

/// 图上频率的下限 / 上限（Hz）。
const PLOT_MIN_HZ: f32 = 20.0;
const PLOT_MAX_HZ: f32 = 20_000.0;

/// 曲线取多少个点。
const PLOT_POINTS: usize = 320;

/// 井里的 dB 上下限（±24 dB）：曲线超出就贴着边画。
const PLOT_DB: f32 = 24.0;

/// 网格竖线所在的频率（对数轴上每十倍频程十条）。
const GRID_HZ: [f32; 22] = [
    20.0, 30.0, 40.0, 50.0, 60.0, 80.0, 100.0, 200.0, 300.0, 400.0, 500.0, 600.0, 800.0, 1000.0, 2000.0,
    3000.0, 4000.0, 5000.0, 6000.0, 8000.0, 10_000.0, 20_000.0,
];

/// 井底写数字的几个频率（只是刻度，网格线本身更密）。
const AXIS_HZ: [f32; 3] = [100.0, 1000.0, 10_000.0];

/// 频率 → 井里的横坐标（对数刻度）。
fn freq_x(well: Rect, hz: f32) -> f32 {
    let t = (hz.max(PLOT_MIN_HZ) / PLOT_MIN_HZ).log10() / (PLOT_MAX_HZ / PLOT_MIN_HZ).log10();
    well.x + 1.0 + t.clamp(0.0, 1.0) * (well.w - 2.0)
}

/// 把 dB 换成井里的纵坐标（0 dB 在中间）。
fn db_y(well: Rect, db: f32) -> f32 {
    let inner = (well.h - 12.0) / 2.0;
    well.cy() - db.clamp(-PLOT_DB, PLOT_DB) / PLOT_DB * inner
}

/// 井底刻度上的频率文字：`100` / `1k` / `10k`。
fn axis_text(hz: f32) -> String {
    if hz < 1000.0 { format!("{hz:.0}") } else { format!("{}k", hz / 1000.0) }
}

/// 截止频率旁的标注：`800 Hz` / `8.0 kHz`。
fn hz_label(hz: f32) -> String {
    if hz < 1000.0 { format!("{hz:.0} Hz") } else { format!("{:.1} kHz", hz / 1000.0) }
}

/// 画井：圆角深色底 + 1 px 边框。
fn well_frame(c: &mut Canvas, well: Rect) {
    c.fill_rrect(well, 6.0, WELL_BG);
    c.stroke_rrect(well.inset(0.5), 6.0, 1.0, WELL_LINE);
}

/// 画网格：对数频率竖线 + 0 / ±6 / ±12 dB 横线（0 dB 那条亮一档）。
fn grid(c: &mut Canvas, well: Rect) {
    for hz in GRID_HZ {
        let x = freq_x(well, hz).round();
        c.fill_rect(Rect::new(x, well.y + 6.0, 1.0, well.h - 12.0), GRID);
    }
    for db in [-12.0f32, -6.0, 0.0, 6.0, 12.0] {
        let y = db_y(well, db).round();
        let col = if db == 0.0 { GRID_MID } else { GRID };
        c.fill_rect(Rect::new(well.x + 6.0, y, well.w - 12.0, 1.0), col);
    }
}

/// 当前参数下的幅频响应：对数频率上取 [`PLOT_POINTS`] 个点，4 级 biquad 的幅度相乘，夹到 ±24 dB。
fn curve(c: &mut Canvas, well: Rect, mode: i32, cutoff: f32, res: f64) {
    let mut pts = Vec::with_capacity(PLOT_POINTS);
    for i in 0..PLOT_POINTS {
        let t = i as f32 / (PLOT_POINTS - 1) as f32;
        let hz = PLOT_MIN_HZ * (PLOT_MAX_HZ / PLOT_MIN_HZ).powf(t);
        let db = dsp::response_db(mode, cutoff as f64, res, hz as f64, PLOT_RATE)
            .clamp(-PLOT_DB as f64, PLOT_DB as f64) as f32;
        pts.push((freq_x(well, hz), db_y(well, db)));
    }
    // 一条带微弱外发光的曲线（和这一族其它插件同一个画法）。
    c.polyline(&pts, 4.0, ACCENT.with_alpha(45));
    c.polyline(&pts, 1.6, ACCENT);
}

/// `Spec::paint`：标题 / 副标题、井（网格 + 频响 + 截止频率竖线 + Q 读数 + 频率刻度）。
///
/// 旋钮的名字由 [`LABELS`] 画在旋钮上方，数值由框架用强调色画在旋钮下面。
fn paint(c: &mut Canvas, _area: Rect, v: &[i32], _levels: Levels) {
    // 标题带上的两行字（标题带本身的底在 backdrop 里画）。
    c.text(TITLE, 20.0, 5.0, ACCENT, "DS OCTA FILTER");
    c.text(SUB, 20.0, 24.0, FAINT, "8-POLE");

    let mode = v.get(MODE).copied().unwrap_or(0).clamp(0, 2);
    let cutoff = v.get(CUTOFF).copied().unwrap_or(800).clamp(20, 20_000) as f32;
    let res = v.get(RES).copied().unwrap_or(20).clamp(0, 100) as f64;

    // 井：底、网格、曲线。
    well_frame(c, WELL);
    grid(c, WELL);
    curve(c, WELL, mode, cutoff, res);

    // 截止频率：一道竖线 + 贴着它的频率小字（靠右时往左让，免得写出井外）。
    let cx = freq_x(WELL, cutoff).round();
    c.fill_rect(Rect::new(cx, WELL.y + 6.0, 1.0, WELL.h - 12.0), ACCENT.with_alpha(90));
    let label = hz_label(cutoff);
    let tw = c.text_width(SMALL, &label);
    let lx = if cx + 4.0 + tw <= WELL.right() - 6.0 { cx + 4.0 } else { (cx - 4.0 - tw).max(WELL.x + 6.0) };
    c.text(SMALL, lx, WELL.y + 17.0, ACCENT, &label);

    // 井右上角最高一级（1.31 那两级）的 Q。
    c.text_right(SMALL, WELL.right() - 8.0, WELL.y + 5.0, INK, &format!("Q {:.1}", dsp::resonant_q(res)));

    // 左边的 dB 刻度（+12 / 0 / -12）。
    for (db, s) in [(12.0f32, "+12"), (0.0, "0"), (-12.0, "-12")] {
        c.text(TINY, WELL.x + 6.0, db_y(WELL, db) - 9.0, FAINT.with_alpha(180), s);
    }

    // 井底的频率刻度（100 / 1k / 10k）。
    for hz in AXIS_HZ {
        let x = freq_x(WELL, hz).round();
        let s = axis_text(hz);
        let w = c.text_width(TINY, &s);
        c.text(TINY, (x - w / 2.0).round(), WELL.bottom() - 13.0, FAINT.with_alpha(170), &s);
    }
}

pub struct DsOctaFilterKind;

impl Kind for DsOctaFilterKind {
    const SPEC: &'static Spec = SPEC;
    const CLAP_ID: &'static str = "org.openstudio.ds-octa-filter";
    const CLAP_DESCRIPTION: &'static str = "DS Studio's 8-pole filter";
    const CLAP_FEATURES: &'static [ClapFeature] = &[ClapFeature::AudioEffect, ClapFeature::Filter];
    const VST3_CLASS_ID: [u8; 16] = *b"DSStudioOctaFil0";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] = &[Vst3SubCategory::Fx, Vst3SubCategory::Filter];
}

pub type DsOctaFilter = SmallFx<DsOctaFilterKind>;

#[cfg(not(feature = "linked"))]
nih_export_clap!(DsOctaFilter);
#[cfg(not(feature = "linked"))]
nih_export_vst3!(DsOctaFilter);
os_plugkit::linked_clap_entry!(DsOctaFilter);

#[cfg(test)]
mod tests {
    use super::*;

    /// 五个参数、五个控件（一条分段按钮 + 四个旋钮），每个参数都有对应控件、每个控件都对得上参数。
    #[test]
    fn one_control_per_setting() {
        assert_eq!(SPEC.size, (420, 256));
        assert_eq!(SPEC.settings.len(), 5);
        assert_eq!(SPEC.controls.len(), SPEC.settings.len(), "控件数必须等于参数数");
        assert_eq!(SPEC.labels.len(), 4, "四个旋钮各一个名字");
        assert!(SPEC.cards.is_empty(), "面板整块自绘，预设卡片会压住 Mode 按钮条");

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

        // 预设：每个都按参数顺序给满五个值，而且都在范围里。
        assert_eq!(SPEC.presets.len(), 4);
        for (name, values) in SPEC.presets {
            assert_eq!(values.len(), SETTINGS.len(), "{name} 的值的个数不对");
            for (k, &v) in values.iter().enumerate() {
                let (lo, hi) = SETTINGS[k].range;
                assert!((lo..=hi).contains(&v), "{name} 的第 {k} 个值 {v} 越界");
            }
        }
    }

    /// 每个控件（含命中区）都在 420×256 面板里，而且互不压叠：Mode 按钮条在井上方，旋钮在井下方。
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
                Control::Segments { id, x0, x1, y, names } => {
                    assert_eq!(*id, "mode");
                    assert_eq!(*names, &MODE_NAMES[..]);
                    assert!(*x0 >= 8.0 && *x1 <= 412.0, "{id} 的左右出了面板：{x0}..{x1}");
                    assert!(*y >= HEAD_H && *y + 18.0 <= WELL.y, "{id} 应该夹在标题带与井之间");
                }
                _ => panic!("DS Octa Filter 的控件只该有分段按钮与旋钮"),
            }
        }
        // 旋钮名字也在面板里，而且在旋钮上方。
        for &(cx, top, name) in SPEC.labels {
            assert!(cx >= 8.0 && cx <= 412.0, "{name} 的名字出了面板");
            assert!(top >= WELL.bottom() && top + 12.0 <= KNOB_Y, "{name} 的名字挡住了旋钮");
        }
    }

    /// 界面文字和输入的互相换算（含 text → parse 的往返）。
    #[test]
    fn text_and_parse_round_trip() {
        // Mode：档名与裸数字都认。
        assert_eq!(text(MODE, 0), "LP");
        assert_eq!(text(MODE, 1), "BP");
        assert_eq!(text(MODE, 2), "HP");
        assert_eq!(parse(MODE, "LP"), Some(0));
        assert_eq!(parse(MODE, "bp"), Some(1));
        assert_eq!(parse(MODE, " 2 "), Some(2));
        assert_eq!(parse(MODE, "7"), Some(2), "越界要夹回范围");

        // Cutoff：1 kHz 以上是 kHz，下面是 Hz；parse 认两种后缀与纯数字。
        assert_eq!(text(CUTOFF, 20), "20Hz");
        assert_eq!(text(CUTOFF, 800), "800Hz");
        assert_eq!(text(CUTOFF, 1000), "1.0kHz");
        assert_eq!(text(CUTOFF, 8000), "8.0kHz");
        assert_eq!(text(CUTOFF, 20_000), "20.0kHz");
        assert_eq!(parse(CUTOFF, "800Hz"), Some(800));
        assert_eq!(parse(CUTOFF, "1.0kHz"), Some(1000));
        assert_eq!(parse(CUTOFF, "8.0 KHZ"), Some(8000));
        assert_eq!(parse(CUTOFF, "1500"), Some(1500));
        assert_eq!(parse(CUTOFF, "5"), Some(20), "越界要夹回范围");
        assert_eq!(parse(CUTOFF, "40kHz"), Some(20_000), "越界要夹回范围");

        // Resonance / Drive / Mix：百分数。
        assert_eq!(text(RES, 0), "0%");
        assert_eq!(text(RES, 45), "45%");
        assert_eq!(text(DRIVE, 35), "35%");
        assert_eq!(text(MIX, 100), "100%");
        assert_eq!(parse(RES, "45%"), Some(45));
        assert_eq!(parse(DRIVE, "35"), Some(35));
        assert_eq!(parse(MIX, "100%"), Some(100));
        assert_eq!(parse(MIX, "-5"), Some(0), "越界要夹回范围");

        // 单位不搭的输入当作看不懂。
        assert_eq!(parse(CUTOFF, "12%"), None);
        assert_eq!(parse(RES, "1kHz"), None);
        assert_eq!(parse(MODE, "2kHz"), None);
        assert_eq!(parse(MODE, ""), None);

        // 往返：显示得下整数值的那几个点，text → parse 应该回到原值。
        let cases: [(usize, &[i32]); 5] = [
            (MODE, &[0, 1, 2]),
            (CUTOFF, &[20, 100, 800, 1000, 1500, 8000, 20_000]),
            (RES, &[0, 20, 45, 100]),
            (DRIVE, &[0, 35, 100]),
            (MIX, &[0, 45, 100]),
        ];
        for (setting, values) in cases {
            for &v in values {
                assert_eq!(parse(setting, &text(setting, v)), Some(v), "{} 的 {v} 没能往返", SETTINGS[setting].id);
            }
        }
    }
}
