//! DS Mini Scorch：DS Studio Mobile 的带驱动多模滤波器，移植自 Gridline 0.7.9 mini pack
//! 的 Scorch（`gl.miniscorch`）。
//!
//! 参数范围和默认值照抄 `src/packs/mini/mini_info.cpp` 的 `using namespace scorch`：
//!
//! | 参数 | 单位 | 范围 | 默认值 | 本站存储 |
//! | --- | --- | --- | --- | --- |
//! | Type | — | 0..3 | 0 | 档位 0..3（Low pass / Band pass / High pass / Notch） |
//! | Cutoff | Hz | 20..20000 | 1000 | Hz 整数 |
//! | Q | — | 0.5..20 | 0.9 | Q×100，50..2000 |
//! | Drive | % | 0..1 | 0.3 | 0..100 % |
//! | Flavour | — | 0..3 | 0 | 档位 0..3（Soft / Hot / Fold / Lean） |
//! | Mix | % | 0..1 | 1 | 0..100 % |
//!
//! 两处存储上的换算：
//!
//! - `Q` 在 C++ 里是连续浮点（0.5..20），本站参数只能是整数，所以按 `Q×100` 存；DSP 收到的
//!   Q 数值与 C++ 完全相同。
//! - `Cutoff` 在 C++ 里是 `lg`（对数刻度），本站面板的旋钮在存储值上是线性的，但 DSP 收到
//!   的 Hz 数值与 C++ 完全相同（和 ds-minibands 的两个分频点同样处理）。
//!
//! DSP 内联在 [`dsp`] 里，逐行对照 `src/packs/mini/mini_tone_dsp.cpp` 的 `class Scorch`，
//! 不碰 `crates/ds-dsp` 的共享代码；这里只负责参数、编辑器布局和插件外壳。
//!
//! 界面照 EPSM 参考截图 `DS FILTER/…Choongtai Rungs`（同样是「曲线井 + 一排旋钮 + Mode 按钮条」的
//! 驱动滤波器）：深蓝灰面板、石板灰井、lime 强调色。井里画当前 Type / Cutoff / Q 的频响曲线，
//! 下面是 CUTOFF / Q / DRIVE / MIX 四个旋钮，最底两排是 Type 与 Flavour 的横向分段按钮。

mod dsp;

use ds_kit::{Control, Kind, Levels, Mark, Setting, SmallFx, Sound, Spec};
use nih_plug::prelude::*;
use os_ui::{Canvas, Color, Font, Rect};

/// 参数下标，顺序与 C++ `namespace scorch { enum { Type, Cutoff, Q, Drive, Flavour, Mix, Count }; }`
/// 一致。
const TYPE: usize = 0;
/// 截止频率，20..20000 Hz。
const CUTOFF: usize = 1;
/// 谐振 Q，按 Q×100 存（50..2000 即 0.5..20.0）。
const Q: usize = 2;
/// 驱动量，按 % 存（0..100 即 0..1）。
const DRIVE: usize = 3;
/// 饱和曲线档位，0..3。
const FLAVOUR: usize = 4;
/// 干湿比，按 % 存（0..100 即 0..1）。
const MIX: usize = 5;

/// Type 的四档名字，顺序照抄 C++ 的 `kScorchTypes`。
const TYPE_NAMES: [&str; 4] = ["Low pass", "Band pass", "High pass", "Notch"];
/// Flavour 的四档名字，顺序照抄 C++ 的 `kScorchFlavours`。
const FLAVOUR_NAMES: [&str; 4] = ["Soft", "Hot", "Fold", "Lean"];

/// 六个参数，顺序就是 C++ `scorch` 的参数顺序。
const SETTINGS: [Setting; 6] = [
    Setting { id: "type", name: "Type", range: (0, 3), start: 0, magnet: None },
    Setting { id: "cutoff", name: "Cutoff", range: (20, 20_000), start: 1000, magnet: None },
    Setting { id: "q", name: "Q", range: (50, 2000), start: 90, magnet: None },
    Setting { id: "drive", name: "Drive", range: (0, 100), start: 30, magnet: None },
    Setting { id: "flavour", name: "Flavour", range: (0, 3), start: 0, magnet: None },
    Setting { id: "mix", name: "Mix", range: (0, 100), start: 100, magnet: Some(100) },
];

/// 面板 420×256。卡片留空：整块面板、标题、示波井都由 [`backdrop`] 与 [`paint`] 自绘。
const SIZE: (u32, u32) = (420, 256);

/// 频响井：宽 392、高 86。
const WELL: Rect = Rect::new(14.0, 34.0, 392.0, 86.0);

/// 四个旋钮的圆心与半径；名字画在旋钮上方，数值由框架画在下方。
const KNOB_Y: f32 = 160.0;
const KNOB_R: f32 = 21.0;
const KNOB_X: [f32; 4] = [75.0, 165.0, 255.0, 345.0];

/// 控件数与参数数相同：四个旋钮 + 两排横向分段按钮。
const CONTROLS: [Control; 6] = [
    Control::Knob { id: "cutoff", cx: KNOB_X[0], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "q", cx: KNOB_X[1], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "drive", cx: KNOB_X[2], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "mix", cx: KNOB_X[3], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Segments { id: "type", x0: 66.0, x1: 408.0, y: 203.0, names: &TYPE_NAMES },
    Control::Segments { id: "flavour", x0: 66.0, x1: 408.0, y: 225.0, names: &FLAVOUR_NAMES },
];

/// 旋钮名字（caption 留空，好让框架把实时数值画在旋钮下面）。
const LABELS: [(f32, f32, &'static str); 4] = [
    (KNOB_X[0], 124.0, "CUTOFF"),
    (KNOB_X[1], 124.0, "Q"),
    (KNOB_X[2], 124.0, "DRIVE"),
    (KNOB_X[3], 124.0, "MIX"),
];

// ---------------------------------------------------------------------------------------------------------------
// 配色（照 Choongtai Rungs 截图：深蓝灰面板 + 石板灰井 + lime 强调色）

const PANEL_TOP: Color = Color::rgb(0x272F38);
const PANEL_BOTTOM: Color = Color::rgb(0x1D242B);
const HEADER: Color = Color::rgb(0x2C353F);
const BODY_FILL: Color = Color::rgb(0x2A323B);
const BODY_LINE: Color = Color::rgb(0x35404A);
const WELL_FILL: Color = Color::rgb(0x141A21);
const WELL_LINE: Color = Color::rgb(0x35414C);
const GRID: Color = Color::rgb(0x2A343E);
const GRID_MID: Color = Color::rgb(0x3C4854);
const ACCENT: Color = Color::rgb(0xC7DC6A);
const CURVE: Color = Color::rgb(0xA9CC4F);
const INK: Color = Color::rgb(0xD8DFE6);
const DIM: Color = Color::rgb(0x8C98A4);
const FAINT: Color = Color::rgb(0x66727D);

const TITLE: Font = Font::condensed(18, 0).bold();
const SUBTITLE: Font = Font::new(8).bold();
const SMALL: Font = Font::new(9).bold();

pub const SPEC: &Spec = &Spec {
    name: "DS Mini Scorch",
    word: "SCORCH",
    about: "DS Studio's driven multimode filter",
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

/// 面板底色：深蓝灰的竖向渐变，顶上一条略亮的标题带，下面一条淡 lime 分隔线。
fn backdrop(c: &mut Canvas, panel: Rect) {
    c.fill_rect_gradient(panel, PANEL_TOP, PANEL_BOTTOM, 0.0);
    c.fill_rect(Rect::new(0.0, 0.0, panel.w, 30.0), HEADER);
    c.fill_rect(Rect::new(0.0, 30.0, panel.w, 1.0), ACCENT.with_alpha(70));
    // 机身：一块比外框略亮的圆角面板，井和旋钮都落在它上面（截图里的卡片就是这个层次）。
    let body = Rect::new(8.0, 31.0, panel.w - 16.0, panel.h - 43.0);
    c.fill_rrect(body, 8.0, BODY_FILL);
    c.stroke_rrect(body.inset(0.5), 8.0, 1.0, BODY_LINE);
}

/// 档位名字，越界时夹回最后一项（和 C++ 的 `std::clamp` 一致）。
fn choice_name(names: &'static [&'static str], v: i32) -> String {
    let i = v.clamp(0, names.len() as i32 - 1) as usize;
    names.get(i).copied().unwrap_or("").to_owned()
}

/// 存进去的整数和给人看的文字的换算。
fn text(setting: usize, v: i32) -> String {
    match setting {
        TYPE => choice_name(&TYPE_NAMES, v),
        CUTOFF => format!("{v}Hz"),
        Q => format!("{:.2}", v as f32 / 100.0),
        DRIVE => format!("{v}%"),
        FLAVOUR => choice_name(&FLAVOUR_NAMES, v),
        MIX => format!("{v}%"),
        _ => format!("{v}"),
    }
}

/// 去掉尾巴上的单位字母（Hz、%），剩下的当数字。
fn strip_unit(s: &str) -> &str {
    s.trim().trim_end_matches(|c: char| c.is_ascii_alphabetic() || c == '%' || c == ' ').trim()
}

/// `text` 的逆：档位认名字（大小写不敏感）也认序号，数值认 Hz / % 后缀和纯数字，
/// 最后夹回范围。
fn parse(setting: usize, s: &str) -> Option<i32> {
    let t = s.trim();
    let (lo, hi) = SETTINGS[setting].range;

    if setting == TYPE || setting == FLAVOUR {
        let names: &[&str] = if setting == TYPE { &TYPE_NAMES } else { &FLAVOUR_NAMES };
        if let Some(i) = names.iter().position(|n| n.eq_ignore_ascii_case(t)) {
            return Some(i as i32);
        }
    }

    let f: f32 = strip_unit(t).parse().ok()?;
    // Q 按 0.01 一格存，其余按 1 一格存。
    let scaled = if setting == Q { f * 100.0 } else { f };
    Some((scaled.round() as i32).clamp(lo, hi))
}

// ---------------------------------------------------------------------------------------------------------------
// 频响曲线：RBJ 二阶（Type / Cutoff / Q）

/// 画图用的采样率（曲线只是示意）。
const PLOT_RATE: f64 = 48_000.0;

/// 图上频率的下限 / 上限（Hz）。
const PLOT_MIN_HZ: f32 = 20.0;
const PLOT_MAX_HZ: f32 = 20_000.0;

/// 网格竖线的频率。
const GRID_HZ: [f32; 21] = [
    20.0, 30.0, 40.0, 50.0, 60.0, 80.0, 100.0, 200.0, 300.0, 400.0, 500.0, 600.0, 800.0, 1000.0, 2000.0,
    3000.0, 4000.0, 5000.0, 6000.0, 8000.0, 10_000.0,
];

/// 频率 → 井里的横坐标（对数刻度）。
fn freq_x(well: Rect, hz: f32) -> f32 {
    let t = (hz.max(PLOT_MIN_HZ) / PLOT_MIN_HZ).log10() / (PLOT_MAX_HZ / PLOT_MIN_HZ).log10();
    well.x + 1.0 + t.clamp(0.0, 1.0) * (well.w - 2.0)
}

/// 井里的 dB 上下限：曲线超出就贴着边画。
const PLOT_DB: f32 = 18.0;

/// 把 dB 换成井里的纵坐标（0 dB 在中间）。
fn db_y(well: Rect, db: f32) -> f32 {
    let inner = (well.h - 12.0) / 2.0;
    well.cy() - db.clamp(-PLOT_DB, PLOT_DB) / PLOT_DB * inner
}

/// 一个 RBJ 二阶节的幅度（dB）。`kind` 0..3 = Low pass / Band pass / High pass / Notch。
fn biquad_db(kind: i32, f0: f64, q: f64, f: f64) -> f64 {
    let w0 = 2.0 * std::f64::consts::PI * f0 / PLOT_RATE;
    let (sn, cs) = (w0.sin(), w0.cos());
    let alpha = sn / (2.0 * q.max(0.0001));
    let (b0, b1, b2, a0, a1, a2) = match kind.clamp(0, 3) {
        0 => ((1.0 - cs) / 2.0, 1.0 - cs, (1.0 - cs) / 2.0, 1.0 + alpha, -2.0 * cs, 1.0 - alpha),
        1 => (alpha, 0.0, -alpha, 1.0 + alpha, -2.0 * cs, 1.0 - alpha),
        2 => ((1.0 + cs) / 2.0, -(1.0 + cs), (1.0 + cs) / 2.0, 1.0 + alpha, -2.0 * cs, 1.0 - alpha),
        _ => (1.0, -2.0 * cs, 1.0, 1.0 + alpha, -2.0 * cs, 1.0 - alpha),
    };
    let w = 2.0 * std::f64::consts::PI * f / PLOT_RATE;
    let (sw, cw) = (w.sin(), w.cos());
    let (c2, s2) = ((2.0 * w).cos(), (2.0 * w).sin());
    let nr = b0 + b1 * cw + b2 * c2;
    let ni = -(b1 * sw + b2 * s2);
    let dr = a0 + a1 * cw + a2 * c2;
    let di = -(a1 * sw + a2 * s2);
    let mag = ((nr * nr + ni * ni) / (dr * dr + di * di).max(1e-30)).sqrt();
    20.0 * mag.max(1e-9).log10()
}

/// 当前参数下的频响。Drive / Flavour / Mix 是饱和与干湿，不改变线性频响，所以曲线只跟
/// Type / Cutoff / Q 走（和截图里 Rungs 的曲线一样）。
fn response_db(v: &[i32], f: f64) -> f64 {
    let kind = v.get(TYPE).copied().unwrap_or(0).clamp(0, 3);
    let f0 = v.get(CUTOFF).copied().unwrap_or(1000).clamp(20, 20_000) as f64;
    let q = (v.get(Q).copied().unwrap_or(90).max(1) as f64 / 100.0).clamp(0.5, 20.0);
    biquad_db(kind, f0, q, f)
}

/// 画井：圆角深色底 + 1 px 边框。
fn well_frame(c: &mut Canvas, well: Rect) {
    c.fill_rrect(well, 6.0, WELL_FILL);
    c.stroke_rrect(well.inset(0.5), 6.0, 1.0, WELL_LINE);
}

/// 画网格：对数频率竖线 + 0 / ±6 / ±12 dB 横线。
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

/// 一条带微弱外发光的折线（截图里的曲线有一圈柔光）。
fn glow_curve(c: &mut Canvas, pts: &[(f32, f32)]) {
    c.polyline(pts, 4.0, CURVE.with_alpha(45));
    c.polyline(pts, 1.6, CURVE);
}

/// `Spec::paint`：标题、示波井（网格 + 频响曲线 + cutoff 竖线）、两排分段按钮的小标和驱动量读数。
fn paint(c: &mut Canvas, _area: Rect, v: &[i32], _levels: Levels) {
    c.text(TITLE, 14.0, 3.0, ACCENT, "SCORCH");
    c.text(SUBTITLE, 14.0, 22.0, FAINT, "DRIVEN MULTIMODE FILTER");

    well_frame(c, WELL);
    grid(c, WELL);

    // 频响曲线：对数频率上取 192 个点。
    let mut pts = Vec::with_capacity(193);
    for i in 0..=192 {
        let t = i as f32 / 192.0;
        let hz = PLOT_MIN_HZ * (PLOT_MAX_HZ / PLOT_MIN_HZ).powf(t);
        let db = response_db(v, hz as f64).clamp(-PLOT_DB as f64, PLOT_DB as f64) as f32;
        pts.push((freq_x(WELL, hz), db_y(WELL, db)));
    }
    glow_curve(c, &pts);

    // Cutoff 竖线。
    let f0 = v.get(CUTOFF).copied().unwrap_or(1000).clamp(20, 20_000) as f32;
    let cx = freq_x(WELL, f0).round();
    c.fill_rect(Rect::new(cx, WELL.y + 6.0, 1.0, WELL.h - 12.0), ACCENT.with_alpha(70));

    // dB 刻度（+12 / 0 / -12），画在井的左边。
    for (db, s) in [(12.0f32, "+12"), (0.0, "0"), (-12.0, "-12")] {
        c.text(SMALL, WELL.x + 6.0, db_y(WELL, db) - 11.0, FAINT.with_alpha(180), s);
    }

    // 两排分段按钮左边的小标。
    c.text(SMALL, 14.0, 207.0, DIM, "TYPE");
    c.text(SMALL, 14.0, 229.0, DIM, "FLAVOUR");

    // 右上角读数：模式 + 驱动量 + 干湿。
    let read = format!(
        "{} · DRIVE {}% · MIX {}%",
        choice_name(&TYPE_NAMES, v.get(TYPE).copied().unwrap_or(0)),
        v.get(DRIVE).copied().unwrap_or(30).clamp(0, 100),
        v.get(MIX).copied().unwrap_or(100).clamp(0, 100),
    );
    let w = c.text_width(SMALL, &read);
    c.text(SMALL, 408.0 - w, 10.0, INK, &read);
}

struct ScorchSound {
    dsp: dsp::Scorch,
    v: [i32; 6],
}

impl Sound for ScorchSound {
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
            v[TYPE],                  // 0..3，DSP 里再夹一次
            v[CUTOFF] as f64,         // 本来就是 Hz
            v[Q] as f64 / 100.0,      // 0.01 一格换成 0.5..20.0
            v[DRIVE] as f64 / 100.0,  // % 换成 0..1
            v[FLAVOUR],               // 0..3
            v[MIX] as f64 / 100.0,    // % 换成 0..1
        );
    }
}

fn sound(rate: u32, v: &[i32]) -> Box<dyn Sound> {
    let mut s = ScorchSound { dsp: dsp::Scorch::new(rate as f64), v: [0; 6] };
    let mut starts = [0i32; 6];
    for (i, slot) in starts.iter_mut().enumerate() {
        *slot = SETTINGS[i].start;
    }
    s.v = starts;
    s.set(v);
    Box::new(s)
}

pub struct DsMiniScorchKind;

impl Kind for DsMiniScorchKind {
    const SPEC: &'static Spec = SPEC;
    const CLAP_ID: &'static str = "org.openstudio.ds-miniscorch";
    const CLAP_DESCRIPTION: &'static str = "DS Studio's driven multimode filter";
    const CLAP_FEATURES: &'static [ClapFeature] =
        &[ClapFeature::AudioEffect, ClapFeature::Distortion, ClapFeature::Filter];
    const VST3_CLASS_ID: [u8; 16] = *b"DSMiniScorch0000";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] =
        &[Vst3SubCategory::Fx, Vst3SubCategory::Distortion, Vst3SubCategory::Filter];
}

pub type DsMiniScorch = SmallFx<DsMiniScorchKind>;

#[cfg(not(feature = "linked"))]
nih_export_clap!(DsMiniScorch);
#[cfg(not(feature = "linked"))]
nih_export_vst3!(DsMiniScorch);
os_plugkit::linked_clap_entry!(DsMiniScorch);

#[cfg(test)]
mod tests {
    use super::*;

    /// 六个参数、六个控件；面板 420×256，控件全在可画区里，每个参数正好一个控件。
    #[test]
    fn one_control_per_setting_and_all_inside_the_panel() {
        assert_eq!(SPEC.size, (420, 256));
        assert_eq!(SPEC.settings.len(), 6);
        assert_eq!(SPEC.controls.len(), SPEC.settings.len(), "控件数必须等于参数数");
        assert!(SPEC.cards.is_empty(), "面板整块自绘，不再套卡片");

        for control in SPEC.controls {
            match control {
                Control::Knob { id, cx, cy, r, .. } => {
                    // 旋钮的命中区是 cx ± (r + 3)、cy ± (r + 3)。
                    let (l, rr) = (*cx - *r - 3.0, *cx + *r + 3.0);
                    let (t, b) = (*cy - *r - 3.0, *cy + *r + 3.0);
                    assert!(l >= 8.0 && rr <= 412.0, "{id} 的左右出了面板：{l}..{rr}");
                    assert!(t >= 28.0 && b <= 244.0, "{id} 的上下出了面板：{t}..{b}");
                    assert!(SPEC.settings.iter().any(|s| s.id == *id), "{id} 没有对应的参数");
                }
                Control::Segments { id, x0, x1, y, names } => {
                    let setting = SPEC
                        .settings
                        .iter()
                        .position(|s| s.id == *id)
                        .unwrap_or_else(|| panic!("{id} 没有对应的参数"));
                    let (lo, hi) = SPEC.settings[setting].range;
                    assert_eq!(names.len() as i32, hi - lo + 1, "{id} 的档数与参数的 {lo}..{hi} 对不上");
                    assert!(*x0 >= 8.0 && *x1 <= 412.0, "{id} 的按钮条左右出了面板");
                    assert!(*y >= 31.0 && *y + 18.0 <= 244.0, "{id} 的按钮条上下出了面板");
                }
                _ => panic!("DS Mini Scorch 只应有旋钮和两排分段按钮"),
            }
        }

        for setting in SPEC.settings {
            assert!(SPEC.controls.iter().any(|c| c.id() == setting.id), "{} 没有对应控件", setting.id);
        }
    }

    /// 参数范围和默认值照抄 C++ `mini_info.cpp` 的 `using namespace scorch`。
    #[test]
    fn ranges_and_defaults_match_the_cpp() {
        assert_eq!(SETTINGS[TYPE].range, (0, 3));
        assert_eq!(SETTINGS[TYPE].start, 0);
        assert_eq!(SETTINGS[CUTOFF].range, (20, 20_000));
        assert_eq!(SETTINGS[CUTOFF].start, 1000);
        // C++ 的 Q 是 0.5..20、默认 0.9；这里存 Q×100
        assert_eq!(SETTINGS[Q].range, (50, 2000));
        assert_eq!(SETTINGS[Q].start, 90);
        assert!(
            (SETTINGS[Q].start as f64 / 100.0 - 0.9).abs() < 1e-12,
            "Q 的默认值应是 0.9"
        );
        assert_eq!(SETTINGS[DRIVE].range, (0, 100));
        assert_eq!(SETTINGS[DRIVE].start, 30);
        assert_eq!(SETTINGS[FLAVOUR].range, (0, 3));
        assert_eq!(SETTINGS[FLAVOUR].start, 0);
        assert_eq!(SETTINGS[MIX].range, (0, 100));
        assert_eq!(SETTINGS[MIX].start, 100);
    }

    /// 档名、单位文字和打字输入能来回对上，上下限与默认值都能解析回原值。
    #[test]
    fn values_round_trip_through_text() {
        assert_eq!(text(TYPE, 0), "Low pass");
        assert_eq!(text(TYPE, 1), "Band pass");
        assert_eq!(text(TYPE, 2), "High pass");
        assert_eq!(text(TYPE, 3), "Notch");
        assert_eq!(text(FLAVOUR, 0), "Soft");
        assert_eq!(text(FLAVOUR, 1), "Hot");
        assert_eq!(text(FLAVOUR, 2), "Fold");
        assert_eq!(text(FLAVOUR, 3), "Lean");
        assert_eq!(text(CUTOFF, 1000), "1000Hz");
        assert_eq!(text(Q, 90), "0.90");
        assert_eq!(text(DRIVE, 30), "30%");
        assert_eq!(text(MIX, 100), "100%");

        assert_eq!(parse(TYPE, "high pass"), Some(2));
        assert_eq!(parse(TYPE, "NOTCH"), Some(3));
        assert_eq!(parse(TYPE, "1"), Some(1));
        assert_eq!(parse(FLAVOUR, "fold"), Some(2));
        assert_eq!(parse(CUTOFF, "20000Hz"), Some(20_000));
        assert_eq!(parse(CUTOFF, "200"), Some(200));
        assert_eq!(parse(Q, "0.9"), Some(90));
        assert_eq!(parse(Q, "20"), Some(2000));
        assert_eq!(parse(DRIVE, "30%"), Some(30));
        assert_eq!(parse(MIX, "0"), Some(0));
        // 超范围的要夹回来
        assert_eq!(parse(CUTOFF, "99999"), Some(20_000));
        assert_eq!(parse(Q, "100"), Some(2000));
        assert_eq!(parse(DRIVE, "-5"), Some(0));

        for setting in 0..SETTINGS.len() {
            let (lo, hi) = SETTINGS[setting].range;
            for v in [lo, SETTINGS[setting].start, hi] {
                let shown = text(setting, v);
                assert_eq!(
                    parse(setting, &shown),
                    Some(v),
                    "参数 {setting} 的值 {v} 显示为 {shown} 后解析不回来"
                );
            }
        }
    }

    /// 画出来的频响：低通在 cutoff 处约 -3 dB，高通在 cutoff 处也约 -3 dB，Q 越高越鼓。
    #[test]
    fn the_plotted_response_follows_the_filter() {
        // RBJ 二阶在 cutoff 处的增益就是 Q：Q=0.707 时约 -3 dB。
        let lp = response_db(&[0, 1000, 71, 30, 0, 100], 1000.0);
        assert!((lp + 3.0).abs() < 0.3, "1 kHz 低通在 1 kHz 应约 -3 dB，算到 {lp:+.2}");
        let hp = response_db(&[2, 1000, 71, 30, 0, 100], 1000.0);
        assert!((hp + 3.0).abs() < 0.3, "1 kHz 高通在 1 kHz 应约 -3 dB，算到 {hp:+.2}");
        let low_q = response_db(&[0, 1000, 50, 30, 0, 100], 1000.0);
        let high_q = response_db(&[0, 1000, 2000, 30, 0, 100], 1000.0);
        assert!(high_q > low_q, "Q 20 在 cutoff 处应比 Q 0.5 高：{low_q:+.2} vs {high_q:+.2}");
    }

    /// lib 到 dsp 的参数映射：默认值能正常出声，Mix 0 逐样本原样直通。
    #[test]
    fn sound_maps_the_settings_and_passes_dry_at_mix_zero() {
        let n = 4_800;
        let src: Vec<f32> = (0..n)
            .map(|i| ((i as f64 * 0.021).sin() * 0.4) as f32)
            .collect();

        // 默认：Low pass、1 kHz、Q 0.9、Drive 30%、Soft、Mix 100%
        let mut fx = sound(48_000, &SPEC.start());
        let (mut l, mut r) = (src.clone(), src.clone());
        fx.process(&mut l, &mut r);
        assert!(l.iter().all(|v| v.is_finite()), "默认参数下输出出现 NaN / inf");
        assert!(
            l.iter().fold(0.0f32, |m, v| m.max(v.abs())) > 0.05,
            "默认参数下不该是静音"
        );

        // Mix 0：x*(1-0) + y*comp*0，应该一个样点都不差
        let mut v = SPEC.start();
        v[MIX] = 0;
        let mut fx = sound(48_000, &v);
        let (mut l, mut r) = (src.clone(), src.clone());
        fx.process(&mut l, &mut r);
        assert_eq!(l, src, "Mix 0 时左声道应原样直通");
        assert_eq!(r, src, "Mix 0 时右声道应原样直通");
    }
}
