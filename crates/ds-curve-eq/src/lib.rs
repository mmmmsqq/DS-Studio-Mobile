//! DS Curve EQ：DS Studio Mobile 的五段曲线 EQ。
//!
//! 五个 peaking 段串联（low 80 Hz / low mid 300 Hz / mid 1 kHz / high mid 3.5 kHz / high 10 kHz，Q = 0.9），
//! 每段 ±18 dB，末端一个 ±12 dB 的输出增益。参数都按 0.1 dB 存成整数（±180 / ±120），DSP 在 [`dsp`] 里，
//! 与界面的频响曲线共用同一套 RBJ 系数。
//!
//! 外观照 Curve EQ 的形态：深蓝灰面板（`#1B2430` → `#111822`）、顶上一块标题带与预设条，中间一块近黑的
//! 曲线井——井里画 20 Hz..20 kHz 的对数频率轴、±18 dB 的网格与 0 dB 中线、每段中心频率的竖虚线，以及五段
//! 合成后的频响曲线（曲线下面填一层淡冰蓝）。井下面是六个旋钮排成一行：五段 + Output。

mod dsp;

use ds_kit::{Card, Control, Kind, Levels, Mark, Setting, SmallFx, Sound, Spec};
use nih_plug::prelude::*;
use os_ui::{Canvas, Color, Font, Rect};

/// 参数下标：顺序固定为 low / lowmid / mid / highmid / high / output（保存状态按顺序读）。
const LOW: usize = 0;
const LOWMID: usize = 1;
const MID: usize = 2;
const HIGHMID: usize = 3;
const HIGH: usize = 4;
const OUTPUT: usize = 5;

/// 六个参数：五段增益按 0.1 dB 存（±180 = ±18 dB），输出增益同样按 0.1 dB 存（±120 = ±12 dB）。
const SETTINGS: [Setting; 6] = [
    Setting { id: "low", name: "Low", range: (-180, 180), start: 0, magnet: Some(0) },
    Setting { id: "lowmid", name: "Low Mid", range: (-180, 180), start: 0, magnet: Some(0) },
    Setting { id: "mid", name: "Mid", range: (-180, 180), start: 0, magnet: Some(0) },
    Setting { id: "highmid", name: "High Mid", range: (-180, 180), start: 0, magnet: Some(0) },
    Setting { id: "high", name: "High", range: (-180, 180), start: 0, magnet: Some(0) },
    Setting { id: "output", name: "Output", range: (-120, 120), start: 0, magnet: Some(0) },
];

/// 面板 420×256：标题带 0..34、预设条 34..62、曲线井 70..166、六个旋钮 cy = 210。
const SIZE: (u32, u32) = (420, 256);

/// 一张卡：顶部预设条（预设按钮画在它顶部）。
const CARDS: [Card; 1] = [Card { x0: 8.0, x1: 412.0, y0: 34.0, y1: 62.0, heading: "" }];

/// 六个旋钮排成一行（半径 15，命中区 cx ± 18、cy ± 18）。
const KNOB_Y: f32 = 210.0;
const KNOB_R: f32 = 15.0;
const KNOB_X: [f32; 6] = [40.0, 108.0, 176.0, 244.0, 312.0, 380.0];

/// 控件数与参数数相同，一个参数一个旋钮。
const CONTROLS: [Control; 6] = [
    Control::Knob { id: "low", cx: KNOB_X[0], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: true },
    Control::Knob { id: "lowmid", cx: KNOB_X[1], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: true },
    Control::Knob { id: "mid", cx: KNOB_X[2], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: true },
    Control::Knob { id: "highmid", cx: KNOB_X[3], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: true },
    Control::Knob { id: "high", cx: KNOB_X[4], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: true },
    Control::Knob { id: "output", cx: KNOB_X[5], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: true },
];

/// 旋钮名字（旋钮的 caption 留空，好让框架把实时数值画在旋钮下面）。
const LABELS: [(f32, f32, &'static str); 6] = [
    (KNOB_X[0], 180.0, "LOW"),
    (KNOB_X[1], 180.0, "LOW MID"),
    (KNOB_X[2], 180.0, "MID"),
    (KNOB_X[3], 180.0, "HIGH MID"),
    (KNOB_X[4], 180.0, "HIGH"),
    (KNOB_X[5], 180.0, "OUTPUT"),
];

/// 曲线井：整块面板宽的近黑井，画频响曲线。
const WELL: Rect = Rect::new(14.0, 70.0, 392.0, 96.0);

/// 井里的增益量程（dB）：上下各 18，0 dB 在井的中间。
const PLOT_DB: f32 = 18.0;

/// 图上频率的下限 / 上限（Hz）。
const PLOT_MIN_HZ: f32 = 20.0;
const PLOT_MAX_HZ: f32 = 20_000.0;

/// 频响曲线的点数（两端都算）。
const POINTS: usize = 160;

/// 网格竖线的频率：对数轴上每个十倍频程约十条。
const GRID_HZ: [f32; 13] = [
    20.0, 30.0, 50.0, 100.0, 200.0, 300.0, 500.0, 1_000.0, 2_000.0, 3_000.0, 5_000.0, 10_000.0, 20_000.0,
];

/// 标题带的高度（预设条从 34 开始，正好接在标题带下面）。
const HEAD_H: f32 = 34.0;

// ---------------------------------------------------------------------------------------------------------------
// 配色（深蓝灰面板 + 冰蓝强调，同 DS Biquad）

/// 面板底色：深蓝灰的竖向渐变。
const PANEL_TOP: Color = Color::rgb(0x1B2430);
const PANEL_BOTTOM: Color = Color::rgb(0x111822);
/// 标题带。
const HEADER: Color = Color::rgb(0x222E3A);
/// 曲线井的底。
const WELL_BG: Color = Color::rgb(0x0C1218);
/// 网格。
const GRID: Color = Color::rgb(0x26333F);
/// 井的边框：比网格亮一档。
const WELL_LINE: Color = Color::rgb(0x2A3846);
/// 强调色：冰蓝（曲线、旋钮弧线、数值、0 dB 中线、每段的中心频率竖线）。
const ACCENT: Color = Color::rgb(0x7FC8E8);
/// 面板上的亮字 / 淡字。
const INK: Color = Color::rgb(0xD8E4EC);
const FAINT: Color = Color::rgb(0x7E8F9C);

const TITLE: Font = Font::condensed(18, 0).bold();
const SUB: Font = Font::new(8).bold();
const TINY: Font = Font::new(8);

/// 四个工厂预设：名字 + 六个整数，顺序同 [`SETTINGS`]（low, lowmid, mid, highmid, high, output）。
const PRESETS: &[(&str, &[i32])] = &[
    ("Flat", &[0, 0, 0, 0, 0, 0]),
    ("Warm", &[30, 15, 0, -10, 0, 0]),
    ("Bright", &[0, 0, 0, 20, 40, 0]),
    ("Scoop", &[20, -10, -20, 10, 15, 0]),
];

pub const SPEC: &Spec = &Spec {
    name: "DS Curve EQ",
    word: "CURVE EQ",
    about: "DS Studio's five-band curve EQ",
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
    mark: Mark { x: 412.0, y: 14.0, anchor: 1.0, stacked: false },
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

/// 面板底色：深蓝灰的竖向渐变 + 顶上一条略亮的标题带 + 下缘一道淡冰蓝细线 + 名字前面一道冰蓝竖条
/// （与 DS Biquad 同一套底）。
fn backdrop(c: &mut Canvas, panel: Rect) {
    c.fill_rect_gradient(panel, PANEL_TOP, PANEL_BOTTOM, 0.0);
    c.fill_rect(Rect::new(0.0, 0.0, panel.w, HEAD_H), HEADER);
    c.fill_rect(Rect::new(0.0, HEAD_H - 1.0, panel.w, 1.0), ACCENT.with_alpha(80));
    c.fill_rrect(Rect::new(10.0, 7.0, 3.0, 20.0), 1.5, ACCENT);
}

/// 频率 → 井里的横坐标（对数刻度）。
fn freq_x(hz: f32) -> f32 {
    let t = (hz.max(PLOT_MIN_HZ) / PLOT_MIN_HZ).log10() / (PLOT_MAX_HZ / PLOT_MIN_HZ).log10();
    WELL.x + 4.0 + t.clamp(0.0, 1.0) * (WELL.w - 8.0)
}

/// 把 dB 换成井里的纵坐标（0 dB 在井的中间）。
fn db_y(db: f32) -> f32 {
    let inner = (WELL.h - 12.0) / 2.0;
    WELL.cy() - db.clamp(-PLOT_DB, PLOT_DB) / PLOT_DB * inner
}

/// 井里的网格：对数频率竖线 + 每 6 dB 一条横线，0 dB 那条用淡冰蓝。
fn grid(c: &mut Canvas) {
    for hz in GRID_HZ {
        let x = freq_x(hz).round();
        c.fill_rect(Rect::new(x, WELL.y + 6.0, 1.0, WELL.h - 12.0), GRID);
    }
    for db in [-18.0f32, -12.0, -6.0, 0.0, 6.0, 12.0, 18.0] {
        let y = db_y(db).round();
        let col = if db == 0.0 { ACCENT.with_alpha(46) } else { GRID };
        c.fill_rect(Rect::new(WELL.x + 6.0, y, WELL.w - 12.0, 1.0), col);
    }
}

/// 井底刻度上的频率文字：`100` / `1k` / `10k`。
fn axis_text(hz: f32) -> String {
    if hz < 1_000.0 { format!("{hz:.0}") } else { format!("{}k", hz / 1_000.0) }
}

/// 五段合成后的频响曲线：和 DSP 相同的 RBJ 公式，对数频率上取 [`POINTS`] 个点。
fn curve(gains: &[f64; 5]) -> Vec<(f32, f32)> {
    let mut pts = Vec::with_capacity(POINTS);
    for i in 0..POINTS {
        let t = i as f32 / (POINTS - 1) as f32;
        let hz = PLOT_MIN_HZ * (PLOT_MAX_HZ / PLOT_MIN_HZ).powf(t);
        let db = dsp::response_db(gains, f64::from(hz)) as f32;
        pts.push((freq_x(hz), db_y(db)));
    }
    pts
}

/// 曲线下面填一层淡冰蓝：从曲线两端垂到井底。
fn fill_under(c: &mut Canvas, pts: &[(f32, f32)]) {
    let (Some(first), Some(last)) = (pts.first(), pts.last()) else { return };
    let floor = (WELL.bottom() - 5.0).round();
    let mut poly = Vec::with_capacity(pts.len() + 2);
    poly.extend_from_slice(pts);
    poly.push((last.0, floor));
    poly.push((first.0, floor));
    c.fill_polygon(&poly, ACCENT.with_alpha(34));
}

/// 每段中心频率处一条竖虚线。
fn centres(c: &mut Canvas) {
    let (top, bot) = (WELL.y + 6.0, WELL.bottom() - 6.0);
    for f0 in dsp::CENTERS {
        let x = freq_x(f0 as f32).round();
        let mut y = top;
        while y < bot {
            let h = 3.0f32.min(bot - y);
            if h > 0.0 {
                c.fill_rect(Rect::new(x, y, 1.0, h), ACCENT.with_alpha(80));
            }
            y += 6.0;
        }
    }
}

/// `Spec::paint`：标题、曲线井（网格 + 0 dB 中线 + 频响曲线 + 每段中心频率的竖虚线）与轴上的刻度。
fn paint(c: &mut Canvas, _area: Rect, v: &[i32], _levels: Levels) {
    // 标题带上的两行字（标题带本身的底在 [`backdrop`] 里画）。
    c.text(TITLE, 20.0, 5.0, INK, "DS CURVE EQ");
    c.text(SUB, 20.0, 24.0, FAINT, "FIVE-BAND CURVE");

    // 井：圆角深色底 + 一像素边框。
    c.fill_rrect(WELL, 6.0, WELL_BG);
    c.stroke_rrect(WELL.inset(0.5), 6.0, 1.0, WELL_LINE);

    // 五段的增益：存的是 0.1 dB 整数，这里换成 dB。
    let gains: [f64; 5] = std::array::from_fn(|i| f64::from(v.get(i).copied().unwrap_or(0)) / 10.0);

    grid(c);

    // 合成频响：曲线下面填淡冰蓝，曲线本身先铺一层半透明粗线当柔光，再压一条细的。
    let pts = curve(&gains);
    fill_under(c, &pts);
    c.polyline(&pts, 4.0, ACCENT.with_alpha(45));
    c.polyline(&pts, 1.6, ACCENT);

    centres(c);

    // 左边的 dB 刻度（+12 / 0 / -12）与井底的频率刻度（100 / 1k / 10k）。
    for (db, s) in [(12.0f32, "+12"), (0.0, "0"), (-12.0, "-12")] {
        c.text(TINY, WELL.x + 6.0, db_y(db) - 9.0, FAINT.with_alpha(180), s);
    }
    for hz in [100.0f32, 1_000.0, 10_000.0] {
        let x = freq_x(hz).round();
        let s = axis_text(hz);
        let w = c.text_width(TINY, &s);
        c.text(TINY, (x - w / 2.0).round(), WELL.bottom() - 13.0, FAINT.with_alpha(170), &s);
    }
    // 井右上角的量程。
    c.text_right(TINY, WELL.right() - 8.0, WELL.y + 5.0, FAINT.with_alpha(170), "±18 dB");
}

/// 存进去的整数和给人看的文字：六个参数都是 `+3.0dB` / `-3.0dB` / `+0.0dB`。
fn text(_setting: usize, v: i32) -> String {
    format!("{:+.1}dB", v as f32 / 10.0)
}

/// 只留数字、小数点和正负号，其余（"dB"）都丢掉。
fn number(s: &str) -> Option<f32> {
    let t: String = s.chars().filter(|c| c.is_ascii_digit() || *c == '.' || *c == '-' || *c == '+').collect();
    t.parse().ok()
}

/// `text` 的逆：认 `dB` 后缀，也认不带后缀的纯数字，最后夹回该参数的范围。
fn parse(setting: usize, s: &str) -> Option<i32> {
    let db = number(s)?;
    let (lo, hi) = SETTINGS.get(setting)?.range;
    Some((db * 10.0).round().clamp(lo as f32, hi as f32) as i32)
}

/// 插件外壳：参数存成整数，交给 [`dsp::CurveEq`] 时换成 dB。
struct CurveEqSound {
    dsp: dsp::CurveEq,
    v: [i32; 6],
}

impl Sound for CurveEqSound {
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
        self.dsp.process(
            left,
            right,
            f64::from(v[LOW]) / 10.0,
            f64::from(v[LOWMID]) / 10.0,
            f64::from(v[MID]) / 10.0,
            f64::from(v[HIGHMID]) / 10.0,
            f64::from(v[HIGH]) / 10.0,
            f64::from(v[OUTPUT]) / 10.0,
        );
    }
}

fn sound(rate: u32, v: &[i32]) -> Box<dyn Sound> {
    let mut s = CurveEqSound { dsp: dsp::CurveEq::new(f64::from(rate)), v: [0; 6] };
    s.set_sample_rate(rate);
    s.v = std::array::from_fn(|i| SETTINGS[i].start);
    s.set(v);
    Box::new(s)
}

pub struct DsCurveEqKind;

impl Kind for DsCurveEqKind {
    const SPEC: &'static Spec = SPEC;
    const CLAP_ID: &'static str = "org.openstudio.ds-curve-eq";
    const CLAP_DESCRIPTION: &'static str = "DS Studio's five-band curve EQ";
    const CLAP_FEATURES: &'static [ClapFeature] = &[ClapFeature::AudioEffect, ClapFeature::Equalizer];
    const VST3_CLASS_ID: [u8; 16] = *b"DSStudioCurveEq0";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] = &[Vst3SubCategory::Fx, Vst3SubCategory::Eq];
}

pub type DsCurveEq = SmallFx<DsCurveEqKind>;

#[cfg(not(feature = "linked"))]
nih_export_clap!(DsCurveEq);
#[cfg(not(feature = "linked"))]
nih_export_vst3!(DsCurveEq);
os_plugkit::linked_clap_entry!(DsCurveEq);

#[cfg(test)]
mod tests {
    use super::*;

    /// 六个参数、六个旋钮；旋钮（含 3 px 命中区）全在 420×256 面板里，每个参数都有控件、每个控件都有参数。
    #[test]
    fn one_control_per_setting_and_every_knob_is_inside_the_panel() {
        assert_eq!(SPEC.size, (420, 256));
        assert_eq!(SPEC.settings.len(), 6);
        assert_eq!(SPEC.controls.len(), SPEC.settings.len(), "控件数必须等于参数数");

        for c in SPEC.controls {
            let Control::Knob { id, cx, cy, r, .. } = c else {
                panic!("Curve EQ 的每个参数都该是旋钮");
            };
            // 旋钮的命中区是 cx ± (r + 3)、cy ± (r + 3)。
            let (left, right) = (*cx - *r - 3.0, *cx + *r + 3.0);
            let (top, bottom) = (*cy - *r - 3.0, *cy + *r + 3.0);
            assert!(left >= 8.0 && right <= 412.0, "{id} 的左右出了面板：{left}..{right}");
            assert!(top >= 168.0 && bottom <= 246.0, "{id} 的上下出了面板：{top}..{bottom}");
            assert!(SPEC.settings.iter().any(|s| s.id == *id), "{id} 没有对应的参数");
        }

        // 反过来：每个参数也都能找到一个控件。
        for setting in SPEC.settings {
            assert!(SPEC.controls.iter().any(|c| c.id() == setting.id), "{} 没有对应控件", setting.id);
        }
        // 六个名字也都对得上。
        for (i, (cx, _, name)) in LABELS.iter().enumerate() {
            assert_eq!(*cx, KNOB_X[i], "{name} 的名字不在旋钮正上方");
            assert_eq!(SPEC.settings[i].name.to_uppercase(), *name);
        }
    }

    /// 范围与默认值：五段 ±180（±18 dB）、Output ±120（±12 dB），全部默认 0、磁吸在 0。
    #[test]
    fn parameter_ranges_and_defaults() {
        for id in ["low", "lowmid", "mid", "highmid", "high"] {
            let k = SPEC.index(id).unwrap_or_else(|| panic!("缺少参数 {id}"));
            assert_eq!(SETTINGS[k].range, (-180, 180), "{id}");
            assert_eq!(SETTINGS[k].start, 0, "{id}");
            assert_eq!(SETTINGS[k].magnet, Some(0), "{id}");
        }
        let k = SPEC.index("output").unwrap_or_else(|| panic!("缺少参数 output"));
        assert_eq!(SETTINGS[k].range, (-120, 120));
        assert_eq!(SETTINGS[k].start, 0);
        // 顺序固定：low / lowmid / mid / highmid / high / output。
        let ids: Vec<&str> = SPEC.settings.iter().map(|s| s.id).collect();
        assert_eq!(ids, ["low", "lowmid", "mid", "highmid", "high", "output"]);
    }

    /// 界面文字和输入的互相换算。
    #[test]
    fn text_and_parse_round_trip() {
        assert_eq!(text(LOW, 0), "+0.0dB");
        assert_eq!(text(LOW, -30), "-3.0dB");
        assert_eq!(text(MID, 35), "+3.5dB");
        assert_eq!(text(OUTPUT, -120), "-12.0dB");

        assert_eq!(parse(LOW, "+3.5dB"), Some(35));
        assert_eq!(parse(LOWMID, "-3.0 dB"), Some(-30));
        assert_eq!(parse(MID, "-18"), Some(-180));
        assert_eq!(parse(HIGH, "18.0"), Some(180));
        assert_eq!(parse(OUTPUT, "-12dB"), Some(-120));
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

    /// 预设：每个都写满六个值，而且都在范围内。
    #[test]
    fn presets_hold_one_value_per_setting() {
        assert_eq!(PRESETS.len(), 4);
        for (name, values) in PRESETS {
            assert_eq!(values.len(), SETTINGS.len(), "{name} 的条数不对");
            for (k, &v) in values.iter().enumerate() {
                let (lo, hi) = SETTINGS[k].range;
                assert!((lo..=hi).contains(&v), "{name} 的 {} = {v} 越界", SETTINGS[k].id);
            }
        }
        // Flat 就是新实例的默认值。
        assert_eq!(PRESETS[0].1, SPEC.start().as_slice());
    }

    /// 画一遍：标题带、井底与井里的曲线都在正确的位置上。
    #[test]
    fn the_curve_well_is_painted_on_the_panel() {
        assert_eq!(SPEC.accent, Some(ACCENT));
        assert!(!SPEC.brand, "不画 LEMON 水印");
        let panel = Rect::new(0.0, 0.0, SIZE.0 as f32, SIZE.1 as f32);
        let mut c = Canvas::new(SPEC.size.0, SPEC.size.1, 1.0).unwrap_or_else(|e| panic!("{e}"));
        c.begin_frame(None);
        c.clear(Color::rgb(0x000000));
        (SPEC.backdrop.unwrap_or_else(|| panic!("应有自定义底色")))(&mut c, panel);
        (SPEC.paint.unwrap_or_else(|| panic!("应有自定义绘制")))(&mut c, panel, &SPEC.start(), Levels::default());

        let mut px = vec![0u32; (SIZE.0 * SIZE.1) as usize];
        c.copy_to_xrgb(&mut px);
        let at = |x: usize, y: usize| px[y * SIZE.0 as usize + x] & 0xff_ffff;
        let rgb = |c: Color| ((c.r as u32) << 16) | ((c.g as u32) << 8) | c.b as u32;

        // 标题带铺满顶上 30 px。
        assert_eq!(at(5, 5), rgb(HEADER), "标题带没画到");
        // 井里 0 dB 线以上的空白处是井底色。
        assert_eq!(at(30, 100), rgb(WELL_BG), "井底没画成 #0C1218");
        // 0 dB 以下的区域填了淡冰蓝，和井底不一样。
        assert_ne!(at(200, 140), rgb(WELL_BG), "曲线下面应该填色");
    }
}
