//! DS Maag EQ：DS Studio Mobile 的五段 Maag 风格 EQ（对齐 Mäag EQ4）。
//!
//! 五段一串：10 Hz 低搁架（Sub，最多 +10 dB）、40 Hz 低搁架（Low，最多 +8 dB）、160 Hz 峰值（Mid，最多
//! +6 dB）、650 Hz 峰值（High，最多 +6 dB）、2.5 k～40 kHz 高搁架（Air，最多 +12 dB，五档可扫），末端一个
//! ±12 dB 的输出增益。四段提升参数都是 0..100 的提升比例，Air 频点按档位存（0..4 = 2.5/5/10/20/40 kHz），
//! 输出按 0.1 dB 存成整数（±120 = ±12 dB）；DSP 在 [`dsp`] 里，与界面的频响曲线共用同一套 RBJ 系数。
//!
//! 外观是深蓝黑面板（`#1C2026` → `#11151A`）：顶上一条 34 px 标题带（金竖条 + 金色分隔线）、下面一条预设
//! 卡片，中间一块近黑的频响井——井里画 20 Hz..20 kHz 的对数频率轴、±18 dB 的网格与 0 dB 中线，五段合成的
//! 频响曲线，Air 段铺一层淡金并标出当前的 Air 提升量；井下面一排 Air 频点分段条 + 六个旋钮排成一行。
//!
//! `Spec::backdrop` 画面板与标题带，`Spec::paint` 画井里的曲线与文字；参数 id / 范围 / 默认值见 [`SETTINGS`]。

mod dsp;

use ds_kit::{Card, Control, Kind, Levels, Mark, Setting, SmallFx, Sound, Spec};
use nih_plug::prelude::*;
use os_ui::{Canvas, Color, Font, Rect};

/// 参数下标：顺序固定为 sub / low / mid / high / air / output / air_freq（保存状态按顺序读）。
const SUB: usize = 0;
const LOW: usize = 1;
const MID: usize = 2;
const HIGH: usize = 3;
const AIR: usize = 4;
const OUTPUT: usize = 5;
const AIR_FREQ: usize = 6;

/// Air 频点的档位名（顺序同 [`dsp::AIR_HZ`]）。
const AIR_FREQ_NAMES: [&str; 5] = ["2.5k", "5k", "10k", "20k", "40k"];

/// 七个设置：五段提升比例（0..100）、输出增益（按 0.1 dB 存，±120 = ±12 dB）、Air 频点档位（0..4）。
const SETTINGS: [Setting; 7] = [
    Setting { id: "sub", name: "Sub", range: (0, 100), start: 0, magnet: Some(0) },
    Setting { id: "low", name: "Low", range: (0, 100), start: 30, magnet: Some(0) },
    Setting { id: "mid", name: "Mid", range: (0, 100), start: 20, magnet: Some(0) },
    Setting { id: "high", name: "High", range: (0, 100), start: 0, magnet: Some(0) },
    Setting { id: "air", name: "Air", range: (0, 100), start: 40, magnet: Some(0) },
    Setting { id: "output", name: "Output", range: (-120, 120), start: 0, magnet: Some(0) },
    Setting { id: "air_freq", name: "Air Freq", range: (0, 4), start: 2, magnet: None },
];

/// 面板 420×280：标题带 0..34、预设卡片 34..62、频响井 68..150、Air 频点条 158..176、六个旋钮 cy = 224。
const SIZE: (u32, u32) = (420, 280);

/// 一张卡：顶部预设条（预设按钮画在它顶部）。
const CARDS: [Card; 1] = [Card { x0: 8.0, x1: 412.0, y0: 34.0, y1: 62.0, heading: "" }];

/// 六个旋钮排成一行（半径 17，命中区 cx ± 20、cy ± 20）。
const KNOB_Y: f32 = 224.0;
const KNOB_R: f32 = 17.0;
const KNOB_X: [f32; 6] = [44.0, 110.0, 176.0, 242.0, 308.0, 376.0];

/// 控件数与参数数相同，五个提升段 + 输出各一个旋钮，Air 频点一排分段按钮。
const CONTROLS: [Control; 7] = [
    Control::Knob { id: "sub", cx: KNOB_X[0], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "low", cx: KNOB_X[1], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "mid", cx: KNOB_X[2], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "high", cx: KNOB_X[3], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "air", cx: KNOB_X[4], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Segments { id: "air_freq", x0: 110.0, x1: 310.0, y: 158.0, names: &AIR_FREQ_NAMES },
    Control::Knob { id: "output", cx: KNOB_X[5], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: true },
];

/// 旋钮名字（旋钮的 caption 留空，好让框架把实时数值画在旋钮下面）。
const LABELS: [(f32, f32, &'static str); 6] = [
    (KNOB_X[0], 194.0, "SUB"),
    (KNOB_X[1], 194.0, "LOW"),
    (KNOB_X[2], 194.0, "MID"),
    (KNOB_X[3], 194.0, "HIGH"),
    (KNOB_X[4], 194.0, "AIR"),
    (KNOB_X[5], 194.0, "OUTPUT"),
];

/// 频响井：整块面板宽的近黑井，画五段合成的频响曲线。
const WELL: Rect = Rect::new(14.0, 68.0, 392.0, 82.0);

/// 井里的增益量程（dB）：上下各 18，0 dB 在井的中间。
const PLOT_DB: f32 = 18.0;

/// 图上频率的下限 / 上限（Hz）。
const PLOT_MIN_HZ: f32 = 20.0;
const PLOT_MAX_HZ: f32 = 20_000.0;

/// 频响曲线的点数（两端都算）。
const POINTS: usize = 180;

/// 网格竖线的频率：对数轴上每个十倍频程约十条。
const GRID_HZ: [f32; 13] = [
    20.0, 30.0, 50.0, 100.0, 200.0, 300.0, 500.0, 1_000.0, 2_000.0, 3_000.0, 5_000.0, 10_000.0, 20_000.0,
];

/// 标题带的高度（预设卡片从 34 开始，正好接在标题带下面）。
const HEAD_H: f32 = 34.0;

// ---------------------------------------------------------------------------------------------------------------
// 配色（深蓝黑面板 + 金强调）

/// 面板底色：深蓝黑的竖向渐变。
const PANEL_TOP: Color = Color::rgb(0x1C2026);
const PANEL_BOTTOM: Color = Color::rgb(0x11151A);
/// 标题带。
const HEADER: Color = Color::rgb(0x242A32);
/// 频响井的底、边框与网格。
const WELL_BG: Color = Color::rgb(0x0B0F13);
const WELL_LINE: Color = Color::rgb(0x2A323C);
const GRID: Color = Color::rgb(0x2A323C);
/// 强调色：金（曲线、Air 段高亮、标题竖条、数值、分隔线）。
const ACCENT: Color = Color::rgb(0xE0C060);
/// 面板上的亮字 / 淡字。
const INK: Color = Color::rgb(0xE2E6EC);
const DIM: Color = Color::rgb(0x848E9A);

const TITLE: Font = Font::new(18).bold();
const SUBTITLE: Font = Font::new(8).bold();
const TINY: Font = Font::new(7);

/// 四个工厂预设：名字 + 七个整数，顺序同 [`SETTINGS`]（sub, low, mid, high, air, output, air_freq）。
const PRESETS: &[(&str, &[i32])] = &[
    ("Air", &[0, 20, 0, 0, 60, 0, 2]),
    ("Warm", &[20, 50, 10, 10, 20, 0, 1]),
    ("Vocal", &[0, 30, 30, 20, 45, 0, 2]),
    ("Sub", &[60, 0, 0, 0, 10, 0, 2]),
];

pub const SPEC: &Spec = &Spec {
    name: "DS Maag EQ",
    word: "MAAG EQ",
    about: "DS Studio's Maag-style EQ",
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

/// `Spec::backdrop`：深蓝黑渐变 + 顶上一条 34 px 标题带 + 金色分隔线 + 名字前面一道金竖条。
fn backdrop(c: &mut Canvas, panel: Rect) {
    c.fill_rect_gradient(panel, PANEL_TOP, PANEL_BOTTOM, 0.0);
    c.fill_rect(Rect::new(0.0, 0.0, panel.w, HEAD_H), HEADER);
    // 标题带下缘一道金色分隔线。
    c.fill_rect(Rect::new(0.0, HEAD_H - 1.0, panel.w, 1.0), ACCENT.with_alpha(120));
    // 插件名前面一道金竖条。
    c.fill_rrect(Rect::new(10.0, 7.0, 3.0, 20.0), 1.5, ACCENT);
}

/// 井里留给曲线的那块：左边让出 dB 刻度，底下让出频率刻度与 Air 读数。
fn plot(w: Rect) -> Rect {
    Rect::new(w.x + 24.0, w.y + 9.0, w.w - 34.0, w.h - 32.0)
}

/// 频率 → 井里的横坐标（对数刻度）。
fn freq_x(hz: f32) -> f32 {
    let p = plot(WELL);
    let t = (hz.max(PLOT_MIN_HZ) / PLOT_MIN_HZ).log10() / (PLOT_MAX_HZ / PLOT_MIN_HZ).log10();
    p.x + t.clamp(0.0, 1.0) * p.w
}

/// 把 dB 换成井里的纵坐标（0 dB 在井的中间）。
fn db_y(db: f32) -> f32 {
    let p = plot(WELL);
    p.cy() - db.clamp(-PLOT_DB, PLOT_DB) / PLOT_DB * (p.h / 2.0)
}

/// 井里的网格：对数频率竖线 + 每 6 dB 一条横线，0 dB 那条用淡金色。
fn grid(c: &mut Canvas) {
    let p = plot(WELL);
    for hz in GRID_HZ {
        let x = freq_x(hz).round();
        c.fill_rect(Rect::new(x, p.y, 1.0, p.h), GRID);
    }
    for db in [-18.0f32, -12.0, -6.0, 0.0, 6.0, 12.0, 18.0] {
        let y = db_y(db).round();
        let col = if db == 0.0 { ACCENT.with_alpha(42) } else { GRID };
        c.fill_rect(Rect::new(p.x, y, p.w, 1.0), col);
    }
}

/// 井底刻度上的频率文字：`100` / `1k` / `10k`。
fn axis_text(hz: f32) -> String {
    if hz < 1_000.0 { format!("{hz:.0}") } else { format!("{}k", hz / 1_000.0) }
}

/// 取一个参数值（状态里缺项时按 0 算，不 panic）。
fn value(v: &[i32], i: usize) -> i32 {
    match v.get(i) {
        Some(&x) => x,
        None => 0,
    }
}

/// 五段合成后的频响曲线：和 DSP 相同的 RBJ 公式，对数频率上取 [`POINTS`] 个点。
fn curve(v: &[i32]) -> Vec<(f32, f32)> {
    let boosts: [f64; 5] = std::array::from_fn(|i| dsp::band_db(i, f64::from(value(v, i))));
    let air_hz = air_freq_hz(value(v, AIR_FREQ));
    let mut pts = Vec::with_capacity(POINTS);
    for i in 0..POINTS {
        let t = i as f32 / (POINTS - 1) as f32;
        let hz = PLOT_MIN_HZ * (PLOT_MAX_HZ / PLOT_MIN_HZ).powf(t);
        let db = dsp::response_db(&boosts, air_hz, f64::from(hz)) as f32;
        pts.push((freq_x(hz), db_y(db)));
    }
    pts
}

/// Air 频点档位 → 频率（Hz），越界退回 10 kHz。
fn air_freq_hz(index: i32) -> f64 {
    dsp::AIR_HZ.get(index.clamp(0, 4) as usize).copied().unwrap_or(10_000.0)
}

/// 曲线下面填一层淡金：从曲线两端垂到井底。
fn fill_under(c: &mut Canvas, pts: &[(f32, f32)]) {
    let (Some(first), Some(last)) = (pts.first(), pts.last()) else { return };
    let floor = plot(WELL).bottom().round();
    let mut poly = Vec::with_capacity(pts.len() + 2);
    poly.extend_from_slice(pts);
    poly.push((last.0, floor));
    poly.push((first.0, floor));
    c.fill_polygon(&poly, ACCENT.with_alpha(28));
}

/// 某段中心频率处一条竖虚线（10 kHz 那条画成金色边界，其余两段是淡金）。
fn centre_line(c: &mut Canvas, hz: f32, col: Color) {
    let p = plot(WELL);
    let x = freq_x(hz).round();
    let mut y = p.y;
    while y < p.bottom() {
        let h = 3.0f32.min(p.bottom() - y);
        if h > 0.0 {
            c.fill_rect(Rect::new(x, y, 1.0, h), col);
        }
        y += 6.0;
    }
}

/// `Spec::paint`：标题、频响井（网格 + 0 dB 中线 + Air 段高亮 + 频响曲线）与轴上的刻度。
fn paint(c: &mut Canvas, _area: Rect, v: &[i32], _levels: Levels) {
    // 标题带上的两行字（标题带本身的底在 [`backdrop`] 里画）。
    c.text(TITLE, 20.0, 5.0, INK, "DS MAAG EQ");
    c.text(SUBTITLE, 20.0, 24.0, DIM, "AIR BAND");

    // 井：圆角深色底 + 一像素边框。
    c.fill_rrect(WELL, 6.0, WELL_BG);
    c.stroke_rrect(WELL.inset(0.5), 6.0, 1.0, WELL_LINE);

    let p = plot(WELL);
    grid(c);

    // Air 频点以上是 Air 段：铺一层淡金，并在 Air 频点处留一道金边。
    let air_hz_f = air_freq_hz(value(v, AIR_FREQ)) as f32;
    let air_x = freq_x(air_hz_f).round();
    let air_w = (p.right() - air_x).max(0.0);
    if air_w > 0.0 {
        c.fill_rect(Rect::new(air_x, p.y, air_w, p.h), ACCENT.with_alpha(16));
        c.fill_rect(Rect::new(air_x, p.y, 1.0, p.h), ACCENT.with_alpha(96));
    }

    // 合成频响：曲线下面填淡金，曲线本身先铺一层半透明粗线当柔光，再压一条细的。
    let pts = curve(v);
    fill_under(c, &pts);
    c.polyline(&pts, 4.0, ACCENT.with_alpha(45));
    c.polyline(&pts, 1.6, ACCENT);

    // 每段的中心频率：10 Hz 在 20 Hz 轴外不画，画 40 Hz / 160 Hz / 650 Hz 与当前 Air 频点四条。
    centre_line(c, 40.0, ACCENT.with_alpha(50));
    centre_line(c, 160.0, ACCENT.with_alpha(50));
    centre_line(c, 650.0, ACCENT.with_alpha(50));
    centre_line(c, air_hz_f, ACCENT.with_alpha(110));

    // 左边的 dB 刻度（+12 / 0 / -12）与井底的频率刻度（100 / 1k / 10k）。
    for (db, s) in [(12.0f32, "+12"), (0.0, "0"), (-12.0, "-12")] {
        c.text(TINY, WELL.x + 6.0, db_y(db) - 9.0, DIM.with_alpha(190), s);
    }
    for hz in [100.0f32, 1_000.0, 10_000.0] {
        let x = freq_x(hz).round();
        let s = axis_text(hz);
        let w = c.text_width(TINY, &s);
        c.text(TINY, (x - w / 2.0).round(), WELL.bottom() - 12.0, DIM.with_alpha(180), &s);
    }

    // Air 段当前的提升量与频点：默认 40% / 10 kHz 时就是 “AIR +4.8 dB · 10k”。
    let air_db = dsp::band_db(AIR, f64::from(value(v, AIR)));
    c.text_right(
        TINY,
        p.right() - 1.0,
        WELL.y + 5.0,
        ACCENT,
        &format!("AIR {air_db:+.1} dB · {}", AIR_FREQ_NAMES[value(v, AIR_FREQ).clamp(0, 4) as usize]),
    );
}

/// 存进去的整数和给人看的文字：五段是 `40%`，Air 频点是 `10 kHz`，输出是 `+0.0dB` / `-12.0dB`。
fn text(setting: usize, v: i32) -> String {
    match setting {
        OUTPUT => format!("{:+.1}dB", v as f32 / 10.0),
        AIR_FREQ => format!("{} kHz", AIR_FREQ_NAMES[v.clamp(0, 4) as usize].trim_end_matches('k')),
        _ => format!("{v}%"),
    }
}

/// 只留数字、小数点和正负号，其余（"%"，"dB"，"kHz"）都丢掉。
fn number(s: &str) -> Option<f32> {
    let t: String = s.chars().filter(|c| c.is_ascii_digit() || *c == '.' || *c == '-' || *c == '+').collect();
    t.parse::<f32>().ok().filter(|f| f.is_finite())
}

/// `text` 的逆：认 `%` 与 `dB` 后缀，也认不带后缀的纯数字，Air 频点按最近档位认（`2.5` / `5` / `10` / `20` / `40`），
/// 最后夹回该参数的范围。
fn parse(setting: usize, s: &str) -> Option<i32> {
    let f = number(s)?;
    let (lo, hi) = SETTINGS.get(setting)?.range;
    let scaled = match setting {
        OUTPUT => f * 10.0,
        AIR_FREQ => {
            let hz = if s.contains('k') || f <= 40.0 { f * 1_000.0 } else { f };
            let idx = dsp::AIR_HZ
                .iter()
                .enumerate()
                .min_by(|a, b| (a.1 - f64::from(hz)).abs().total_cmp(&(b.1 - f64::from(hz)).abs()))
                .map(|(i, _)| i as f32)
                .unwrap_or(2.0);
            return Some((idx as i32).clamp(lo, hi));
        }
        _ => f,
    };
    Some((scaled.round() as i32).clamp(lo, hi))
}

/// 插件外壳：参数存成整数，交给 [`dsp::MaagEq`] 时五段直接给 0..100，Air 频点换成 Hz，输出换成 dB。
struct MaagEqSound {
    dsp: dsp::MaagEq,
    v: [i32; 7],
}

impl Sound for MaagEqSound {
    fn set(&mut self, v: &[i32]) {
        for (i, slot) in self.v.iter_mut().enumerate() {
            if let Some(x) = v.get(i) {
                *slot = *x;
            }
        }
    }

    fn set_sample_rate(&mut self, rate: u32) {
        self.dsp.set_sample_rate(f64::from(rate));
    }

    fn reset(&mut self) {
        self.dsp.reset();
    }

    fn process(&mut self, left: &mut [f32], right: &mut [f32]) {
        let v = self.v;
        let gains = [
            f64::from(v[SUB]),
            f64::from(v[LOW]),
            f64::from(v[MID]),
            f64::from(v[HIGH]),
            f64::from(v[AIR]),
        ];
        self.dsp.process(
            left,
            right,
            gains,
            air_freq_hz(v[AIR_FREQ]),
            f64::from(v[OUTPUT]) / 10.0,
        );
    }
}

fn sound(rate: u32, v: &[i32]) -> Box<dyn Sound> {
    let mut s = MaagEqSound { dsp: dsp::MaagEq::new(f64::from(rate)), v: [0; 7] };
    s.set_sample_rate(rate);
    s.v = std::array::from_fn(|i| SETTINGS[i].start);
    s.set(v);
    Box::new(s)
}

pub struct DsMaagEqKind;

impl Kind for DsMaagEqKind {
    const SPEC: &'static Spec = SPEC;
    const CLAP_ID: &'static str = "org.openstudio.ds-maag-eq";
    const CLAP_DESCRIPTION: &'static str = "DS Studio's Maag-style EQ";
    const CLAP_FEATURES: &'static [ClapFeature] = &[ClapFeature::AudioEffect, ClapFeature::Equalizer];
    const VST3_CLASS_ID: [u8; 16] = *b"DSStudioMaagEq00";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] = &[Vst3SubCategory::Fx, Vst3SubCategory::Eq];
}

pub type DsMaagEq = SmallFx<DsMaagEqKind>;

#[cfg(not(feature = "linked"))]
nih_export_clap!(DsMaagEq);
#[cfg(not(feature = "linked"))]
nih_export_vst3!(DsMaagEq);
os_plugkit::linked_clap_entry!(DsMaagEq);

#[cfg(test)]
mod tests {
    use super::*;

    /// 七个参数、七个控件；六个提升/输出参数各一个旋钮，Air 频点是一排分段按钮。
    #[test]
    fn one_control_per_setting() {
        assert_eq!(SPEC.settings.len(), 7);
        assert_eq!(SPEC.controls.len(), SPEC.settings.len(), "控件数必须等于参数数");
        for c in SPEC.controls {
            match c {
                Control::Knob { id, .. } => assert!(SPEC.settings.iter().any(|s| s.id == *id), "{id} 没有对应参数"),
                Control::Segments { id, .. } => assert_eq!(*id, "air_freq", "只有 Air 频点该是分段按钮"),
                _ => panic!("Maag EQ 只有旋钮和分段按钮"),
            }
        }
        for setting in SPEC.settings {
            assert!(SPEC.controls.iter().any(|c| c.id() == setting.id), "{} 没有对应控件", setting.id);
        }
        // 六个旋钮名字都在旋钮正上方，且和参数名一致（air_freq 是分段按钮，不在 LABELS 里）。
        for (i, (cx, _, name)) in LABELS.iter().enumerate() {
            assert_eq!(*cx, KNOB_X[i], "{name} 的名字不在旋钮正上方");
            assert_eq!(SPEC.settings[i].name.to_uppercase(), *name);
        }
    }

    /// 六个旋钮（含 3 px 命中区）全在 420×280 面板里，而且都落在 Air 频点条下面的旋钮区。
    #[test]
    fn every_knob_is_inside_the_panel() {
        assert_eq!(SPEC.size, (420, 280));
        for c in SPEC.controls {
            let Control::Knob { id, cx, cy, r, .. } = c else { continue };
            // 旋钮的命中区是 cx ± (r + 3)、cy ± (r + 3)。
            let (left, right) = (*cx - *r - 3.0, *cx + *r + 3.0);
            let (top, bottom) = (*cy - *r - 3.0, *cy + *r + 3.0);
            assert!(left >= 8.0 && right <= 412.0, "{id} 的左右出了面板：{left}..{right}");
            assert!(top >= 190.0 && bottom <= 270.0, "{id} 的上下出了面板：{top}..{bottom}");
        }
    }

    /// 界面文字和输入的互相换算：五段是百分比，Air 频点是 kHz，输出是 dB。
    #[test]
    fn text_and_parse_round_trip() {
        assert_eq!(SPEC.start(), vec![0, 30, 20, 0, 40, 0, 2]);
        assert_eq!(text(SUB, 0), "0%");
        assert_eq!(text(LOW, 30), "30%");
        assert_eq!(text(HIGH, 100), "100%");
        assert_eq!(text(AIR_FREQ, 2), "10 kHz");
        assert_eq!(text(AIR_FREQ, 0), "2.5 kHz");
        assert_eq!(text(OUTPUT, 0), "+0.0dB");
        assert_eq!(text(OUTPUT, -120), "-12.0dB");

        assert_eq!(parse(LOW, "40%"), Some(40));
        assert_eq!(parse(LOW, " 0 "), Some(0));
        assert_eq!(parse(HIGH, "100"), Some(100));
        assert_eq!(parse(HIGH, "250"), Some(100));
        assert_eq!(parse(MID, "-5%"), Some(0));
        assert_eq!(parse(AIR_FREQ, "10"), Some(2));
        assert_eq!(parse(AIR_FREQ, "2.5 kHz"), Some(0));
        assert_eq!(parse(OUTPUT, "+3.5dB"), Some(35));
        assert_eq!(parse(OUTPUT, "-12.0 dB"), Some(-120));
        assert_eq!(parse(OUTPUT, "999"), Some(120));
        assert_eq!(parse(OUTPUT, "abc"), None);

        // 整个范围跑一遍：text → parse → text 不变。
        for (k, s) in SETTINGS.iter().enumerate() {
            for v in s.range.0..=s.range.1 {
                let t = text(k, v);
                let back = parse(k, &t).unwrap_or_else(|| panic!("{} {v}: {t}", s.id));
                assert_eq!(text(k, back), t, "{} {v}", s.id);
            }
        }
    }
}
