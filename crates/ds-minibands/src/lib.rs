//! DS Mini Bands：DS Studio Mobile 的三段 EQ，移植自 Gridline mini pack 的 "Bands"。
//!
//! 信号链：两级 4 阶 Linkwitz-Riley 分频（低/中在 Low Split、中/高在 High Split，且中/高分频点至少是
//! 低/中分频点的 1.5 倍）→ 低 / 中 / 高三段各乘增益 → 相加。低段带全通补偿，0 dB 时幅度平直。
//!
//! 参数范围与默认值逐项照抄 `mini_info.cpp`（`using namespace bands`）：
//!
//! | 参数 | 单位 | 范围 | 默认值 | 本站存储 |
//! | --- | --- | --- | --- | --- |
//! | Low | dB | -18..18 | 0 | 0.1 dB 整数，-180..180 |
//! | Mid | dB | -18..18 | 0 | 0.1 dB 整数，-180..180 |
//! | High | dB | -18..18 | 0 | 0.1 dB 整数，-180..180 |
//! | Low Split | Hz | 40..1000 | 250 | Hz 整数 |
//! | High Split | Hz | 1000..12000 | 2500 | Hz 整数 |
//!
//! C++ 里三个增益是连续浮点，本站的参数只能是整数，所以按 0.1 dB 存（与 ds-drive / ds-multiband
//! 这一族一致）；两个分频点在 C++ 里是 log 刻度，本站面板的旋钮在存储值上是线性的，但 DSP 收到的
//! Hz 数值与 C++ 完全相同。
//!
//! DSP 就在本 crate 的 `dsp` 模块里（`crates/ds-dsp` 不动）。
//!
//! 界面照 EPSM 参考截图 `DS FILTER/…Choongtai Bands`：深蓝灰面板、石板灰的示波井、黄绿色（lime）
//! 曲线和强调色。井里画三段合成频响（两条分频点竖线 + 对数频率网格），下面五个旋钮排成一行：
//! LOW / MID / HIGH / LOW SPLIT / HIGH SPLIT。

mod dsp;

use ds_kit::{Control, Kind, Levels, Mark, Setting, SmallFx, Sound, Spec};
use nih_plug::prelude::*;
use os_ui::{Canvas, Color, Font, Rect};

/// 低段增益：按 0.1 dB 存，范围 -18.0..18.0 dB。
const LOW: usize = 0;
/// 中段增益：按 0.1 dB 存。
const MID: usize = 1;
/// 高段增益：按 0.1 dB 存。
const HIGH: usize = 2;
/// 低/中分频点，40..1000 Hz。
const LOW_SPLIT: usize = 3;
/// 中/高分频点，1000..12000 Hz（实际还会被抬到低/中分频点的 1.5 倍以上）。
const HIGH_SPLIT: usize = 4;

/// 五个参数，顺序与 C++ `namespace bands { enum { Low, Mid, High, LowSplit, HighSplit, Count }; }` 一致。
///
/// 三个增益在 C++ 里是 `lin(..., -18, 18, 0)`，这里为了旋钮手感按 0.1 dB 存；
/// 两个分频点是 `lg(...)`，范围与默认值原样照抄（旋钮在存储值上是线性的，DSP 数值不受影响）。
const SETTINGS: [Setting; 5] = [
    Setting { id: "low", name: "Low", range: (-180, 180), start: 0, magnet: Some(0) },
    Setting { id: "mid", name: "Mid", range: (-180, 180), start: 0, magnet: Some(0) },
    Setting { id: "high", name: "High", range: (-180, 180), start: 0, magnet: Some(0) },
    Setting { id: "low_split", name: "Low Split", range: (40, 1000), start: 250, magnet: None },
    Setting { id: "high_split", name: "High Split", range: (1000, 12_000), start: 2500, magnet: None },
];

/// 面板 420×256。卡片留空：整块面板、标题、示波井都由 [`backdrop`] 与 [`paint`] 自绘。
const SIZE: (u32, u32) = (420, 256);

/// 三段合成频响的井：标题下面，宽 392、高 106。
const WELL: Rect = Rect::new(14.0, 34.0, 392.0, 106.0);

/// 五个旋钮一行排开，半径 22；名字画在旋钮上方，数值由框架画在下方。
const KNOB_Y: f32 = 180.0;
const KNOB_R: f32 = 22.0;
const KNOB_X: [f32; 5] = [56.0, 133.0, 210.0, 287.0, 364.0];

/// 控件数与参数数相同，一个参数一个旋钮。
const CONTROLS: [Control; 5] = [
    Control::Knob { id: "low", cx: KNOB_X[0], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: true },
    Control::Knob { id: "mid", cx: KNOB_X[1], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: true },
    Control::Knob { id: "high", cx: KNOB_X[2], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: true },
    Control::Knob { id: "low_split", cx: KNOB_X[3], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "high_split", cx: KNOB_X[4], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: false },
];

/// 旋钮名字（旋钮的 caption 留空，好让框架把实时数值画在旋钮下面）。
const LABELS: [(f32, f32, &'static str); 5] = [
    (KNOB_X[0], 144.0, "LOW"),
    (KNOB_X[1], 144.0, "MID"),
    (KNOB_X[2], 144.0, "HIGH"),
    (KNOB_X[3], 144.0, "LOW SPLIT"),
    (KNOB_X[4], 144.0, "HIGH SPLIT"),
];

// ---------------------------------------------------------------------------------------------------------------
// 配色（照 Choongtai Bands 截图：深蓝灰面板 + 石板灰井 + lime 强调色）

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
const FAINT: Color = Color::rgb(0x66727D);

const TITLE: Font = Font::condensed(18, 0).bold();
const SUBTITLE: Font = Font::new(8).bold();
const SMALL: Font = Font::new(9).bold();

pub const SPEC: &Spec = &Spec {
    name: "DS Mini Bands",
    word: "BANDS",
    about: "DS Studio's three-band tone EQ",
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

/// 存进去的整数和给人看的文字的换算。
fn text(setting: usize, v: i32) -> String {
    match setting {
        LOW | MID | HIGH => {
            let db = v as f32 / 10.0;
            if db == 0.0 { "0.0dB".to_owned() } else { format!("{db:+.1}dB") }
        }
        LOW_SPLIT | HIGH_SPLIT => format!("{v}Hz"),
        _ => format!("{v}"),
    }
}

/// 只留数字、小数点和正负号，其余（"dB"、"Hz"）都丢掉，免得每种单位写一遍。
fn number(s: &str) -> Option<f32> {
    let t: String = s.chars().filter(|c| c.is_ascii_digit() || *c == '.' || *c == '-' || *c == '+').collect();
    t.parse().ok()
}

/// `text` 的逆：认 dB / Hz 后缀，也认不带后缀的纯数字，最后夹回范围。
fn parse(setting: usize, s: &str) -> Option<i32> {
    let f = number(s)?;
    // 三个增益按 0.1 dB 一格存，分频点按 1 Hz 存。
    let scaled = match setting {
        LOW | MID | HIGH => f * 10.0,
        _ => f,
    };
    let (lo, hi) = SETTINGS[setting].range;
    Some((scaled.round() as i32).clamp(lo, hi))
}

// ---------------------------------------------------------------------------------------------------------------
// 三段合成频响：两个 4 阶 LR 分频的幅度近似（低频段 1/(1+x⁴)、高频段 x⁴/(1+x⁴)），三段各自乘增益再相加

/// 图上频率的下限 / 上限（Hz）。
const PLOT_MIN_HZ: f32 = 20.0;
const PLOT_MAX_HZ: f32 = 20_000.0;

/// 网格竖线的频率（与 Sieve 一致：每十倍频程十条）。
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

/// 4 阶 Linkwitz-Riley 低通 / 高通在 `f` 处的幅度（相对分频点 `split`）。
fn lr4(f: f64, split: f64) -> (f64, f64) {
    let x = (f / split.max(1.0)).powi(4);
    (1.0 / (1.0 + x), x / (1.0 + x))
}

/// 三段合成后的幅度（dB）。三个增益都是 0 时三段互补，和正好是 1（0 dB 平直）。
fn response_db(v: &[i32], f: f64) -> f64 {
    let gl = 10f64.powf(v.get(LOW).copied().unwrap_or(0) as f64 / 200.0);
    let gm = 10f64.powf(v.get(MID).copied().unwrap_or(0) as f64 / 200.0);
    let gh = 10f64.powf(v.get(HIGH).copied().unwrap_or(0) as f64 / 200.0);
    let fl = v.get(LOW_SPLIT).copied().unwrap_or(250).clamp(40, 1000) as f64;
    let fh = v.get(HIGH_SPLIT).copied().unwrap_or(2500).clamp(1000, 12_000) as f64;
    let (low_of_l, high_of_l) = lr4(f, fl);
    let (low_of_h, high_of_h) = lr4(f, fh);
    let low = low_of_l;
    let mid = high_of_l * low_of_h;
    let high = high_of_h;
    let total = low * gl + mid * gm + high * gh;
    20.0 * total.max(1e-9).log10()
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

/// `Spec::paint`：标题、示波井（网格 + 三段合成曲线 + 两条分频点竖线）、底部两个分频点的数字。
fn paint(c: &mut Canvas, _area: Rect, v: &[i32], _levels: Levels) {
    c.text(TITLE, 14.0, 3.0, ACCENT, "BANDS");
    c.text(SUBTITLE, 14.0, 22.0, FAINT, "3-BAND TONE EQ · LR4 SPLITS");

    well_frame(c, WELL);
    grid(c, WELL);

    // 三段合成曲线：对数频率上取 192 个点。
    let mut pts = Vec::with_capacity(193);
    for i in 0..=192 {
        let t = i as f32 / 192.0;
        let hz = PLOT_MIN_HZ * (PLOT_MAX_HZ / PLOT_MIN_HZ).powf(t);
        let db = response_db(v, hz as f64).clamp(-PLOT_DB as f64, PLOT_DB as f64) as f32;
        pts.push((freq_x(WELL, hz), db_y(WELL, db)));
    }
    glow_curve(c, &pts);

    // 两个分频点：竖线 + 井底的频率数字（曲线在这里换段）。
    let fl = v.get(LOW_SPLIT).copied().unwrap_or(250).clamp(40, 1000) as f32;
    let fh = v.get(HIGH_SPLIT).copied().unwrap_or(2500).clamp(1000, 12_000) as f32;
    for (hz, s) in [(fl, format!("{fl:.0}")), (fh, format!("{fh:.0}"))] {
        let x = freq_x(WELL, hz).round();
        c.fill_rect(Rect::new(x, WELL.y + 6.0, 1.0, WELL.h - 12.0), ACCENT.with_alpha(70));
        c.text_center(SMALL, Rect::new(x - 20.0, WELL.y + 3.0, 40.0, 11.0), ACCENT.with_alpha(190), &s);
    }

    // dB 刻度（+12 / 0 / -12）：三段的分频点数字已经占了井底，频率刻度就不再重复。
    for (db, s) in [(12.0f32, "+12"), (0.0, "0"), (-12.0, "-12")] {
        c.text(SMALL, WELL.x + 6.0, db_y(WELL, db) - 11.0, FAINT.with_alpha(180), s);
    }

    // 右上角的三段增益读数。
    let read = format!(
        "L {:+.1}  M {:+.1}  H {:+.1} dB",
        v.get(LOW).copied().unwrap_or(0) as f32 / 10.0,
        v.get(MID).copied().unwrap_or(0) as f32 / 10.0,
        v.get(HIGH).copied().unwrap_or(0) as f32 / 10.0,
    );
    let w = c.text_width(SMALL, &read);
    c.text(SMALL, 408.0 - w, 10.0, INK, &read);

    // 底部一行小字：把「4 阶 LR 分频」这件事说清楚（截图里的 Bands 底部也有一行说明）。
    let note = "LR4 SPLITS · LOW / MID / HIGH";
    let nw = c.text_width(SMALL, note);
    c.text(SMALL, ((420.0 - nw) / 2.0).round(), 234.0, FAINT.with_alpha(170), note);
}

struct BandsSound {
    dsp: dsp::Bands,
    v: [i32; 5],
}

impl BandsSound {
    /// 把存着的参数推给 DSP：没有值变化时只是几个浮点比较，每块调一次也很便宜。
    fn push(&mut self) {
        let v = self.v;
        self.dsp.set(
            v[LOW] as f64 / 10.0,
            v[MID] as f64 / 10.0,
            v[HIGH] as f64 / 10.0,
            v[LOW_SPLIT] as f64,
            v[HIGH_SPLIT] as f64,
        );
    }
}

impl Sound for BandsSound {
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
        self.push();
        self.dsp.process(left, right);
    }
}

fn sound(rate: u32, v: &[i32]) -> Box<dyn Sound> {
    let mut s = BandsSound { dsp: dsp::Bands::new(rate as f64), v: [0; 5] };
    let mut starts = [0i32; 5];
    for (i, slot) in starts.iter_mut().enumerate() {
        *slot = SETTINGS[i].start;
    }
    s.set_sample_rate(rate);
    s.v = starts;
    s.set(v);
    s.push();
    Box::new(s)
}

pub struct DsMiniBandsKind;

impl Kind for DsMiniBandsKind {
    const SPEC: &'static Spec = SPEC;
    const CLAP_ID: &'static str = "org.openstudio.ds-minibands";
    const CLAP_DESCRIPTION: &'static str = "DS Studio's three-band tone EQ";
    const CLAP_FEATURES: &'static [ClapFeature] =
        &[ClapFeature::AudioEffect, ClapFeature::Equalizer, ClapFeature::Filter];
    const VST3_CLASS_ID: [u8; 16] = *b"DSStudioMiniBnds";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] =
        &[Vst3SubCategory::Fx, Vst3SubCategory::Eq];
}

pub type DsMiniBands = SmallFx<DsMiniBandsKind>;

#[cfg(not(feature = "linked"))]
nih_export_clap!(DsMiniBands);
#[cfg(not(feature = "linked"))]
nih_export_vst3!(DsMiniBands);
os_plugkit::linked_clap_entry!(DsMiniBands);

#[cfg(test)]
mod tests {
    use super::*;

    /// 五个参数、五个旋钮，旋钮（含命中区）全在 420×256 面板的可画区里，每个参数都有对应控件。
    #[test]
    fn one_control_per_setting_and_every_knob_is_inside_the_panel() {
        assert_eq!(SPEC.size, (420, 256));
        assert_eq!(SPEC.settings.len(), 5);
        assert_eq!(SPEC.controls.len(), SPEC.settings.len(), "控件数必须等于参数数");
        assert!(SPEC.cards.is_empty(), "面板整块自绘，不再套卡片");

        for c in SPEC.controls {
            let Control::Knob { id, cx, cy, r, .. } = c else {
                panic!("Bands 的每个参数都该是旋钮");
            };
            // 旋钮的命中区是 cx ± (r + 3)、cy ± (r + 3)。
            let (left, right) = (*cx - *r - 3.0, *cx + *r + 3.0);
            let (top, bottom) = (*cy - *r - 3.0, *cy + *r + 3.0);
            assert!(left >= 8.0 && right <= 412.0, "{id} 的左右出了面板：{left}..{right}");
            assert!(top >= 28.0 && bottom <= 244.0, "{id} 的上下出了面板：{top}..{bottom}");
            assert!(SPEC.settings.iter().any(|s| s.id == *id), "{id} 没有对应的参数");
        }

        // 反过来：每个参数也都能找到一个控件。
        for setting in SPEC.settings {
            assert!(SPEC.controls.iter().any(|c| c.id() == setting.id), "{} 没有对应控件", setting.id);
        }
    }

    /// 参数范围、默认值与 C++ `mini_info.cpp` 的 `bands` 条目逐项一致。
    #[test]
    fn parameter_ranges_and_defaults_copy_the_original() {
        assert_eq!(SETTINGS[LOW].range, (-180, 180));
        assert_eq!(SETTINGS[MID].range, (-180, 180));
        assert_eq!(SETTINGS[HIGH].range, (-180, 180));
        assert_eq!((SETTINGS[LOW].start, SETTINGS[MID].start, SETTINGS[HIGH].start), (0, 0, 0));

        assert_eq!(SETTINGS[LOW_SPLIT].range, (40, 1000));
        assert_eq!(SETTINGS[LOW_SPLIT].start, 250);
        assert_eq!(SETTINGS[HIGH_SPLIT].range, (1000, 12_000));
        assert_eq!(SETTINGS[HIGH_SPLIT].start, 2500);
    }

    /// 界面文字和输入的互相换算。
    #[test]
    fn text_and_parse_round_trip() {
        assert_eq!(text(LOW, 0), "0.0dB");
        assert_eq!(text(LOW, 35), "+3.5dB");
        assert_eq!(parse(LOW, "+3.5dB"), Some(35));
        assert_eq!(parse(MID, "-18.0"), Some(-180));
        assert_eq!(text(LOW_SPLIT, 250), "250Hz");
        assert_eq!(parse(LOW_SPLIT, "250Hz"), Some(250));
        assert_eq!(parse(HIGH_SPLIT, "2500Hz"), Some(2500));
    }

    /// 画的三段合成曲线：0 dB 时全频平直；低段 +12 dB 只抬低端；高段 -12 dB 只压低端。
    #[test]
    fn the_plotted_response_is_flat_at_zero_and_follows_each_band() {
        // 默认参数：0 dB。
        for hz in [30.0f64, 100.0, 1000.0, 5000.0, 15_000.0] {
            let db = response_db(&[0, 0, 0, 250, 2500], hz);
            assert!(db.abs() < 0.05, "{hz} Hz 处应该平直，算到 {db:+.3} dB");
        }
        // 低段 +12 dB：30 Hz 抬起来，10 kHz 几乎不变。
        let low = response_db(&[120, 0, 0, 250, 2500], 30.0);
        let high_side = response_db(&[120, 0, 0, 250, 2500], 10_000.0);
        assert!((low - 12.0).abs() < 6.0, "30 Hz 应被低段抬到 +12 dB 附近，算到 {low:+.2}");
        assert!(high_side.abs() < 0.5, "10 kHz 不该被低段影响，算到 {high_side:+.2}");
        // 高段 -12 dB：10 kHz 掉下去，30 Hz 几乎不变。
        let top = response_db(&[0, 0, -120, 250, 2500], 10_000.0);
        assert!((top + 12.0).abs() < 6.0, "10 kHz 应被高段压到 -12 dB 附近，算到 {top:+.2}");
        assert!(response_db(&[0, 0, -120, 250, 2500], 30.0).abs() < 0.5);
        // 中段 +6 dB：分频点之间抬起来。
        let mid = response_db(&[0, 60, 0, 250, 2500], 800.0);
        assert!(mid > 2.0, "中段 +6 dB 在 800 Hz 应抬起来，算到 {mid:+.2}");
    }
}
