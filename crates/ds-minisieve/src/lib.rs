//! DS Mini Sieve：DS Studio Mobile 的多模式滤波器，移植自 Gridline 0.7.9 mini pack 的
//! "Sieve"（`gl.minisieve`）。
//!
//! 一个 RBJ 二阶滤波器，可切七个模式；低通 / 高通 / 带通 / 陷波还能把 1..4 级串起来
//! （12 / 24 / 36 / 48 dB per octave）。Peak 与两个 shelf 只用一级，斜率不影响它们——和
//! C++ 编辑器里把 Gain / Slope 按模式变灰是同一件事。
//!
//! 参数范围与默认值逐项照抄 `mini_info.cpp`（`using namespace sieve`）：
//!
//! | 参数 | 单位 | 范围 | 默认值 | 本站存储 |
//! | --- | --- | --- | --- | --- |
//! | Type | — | 0..6（七个模式） | 0（Low pass） | 0..6 |
//! | Cutoff | Hz | 20..20000 | 1000 | Hz 整数 |
//! | Q | — | 0.1..18 | 0.707 | 千分之一，100..18000 |
//! | Gain | dB | -24..24 | 0 | 0.1 dB 整数，-240..240 |
//! | Slope | — | 0..3（四个斜率） | 0（12 dB） | 0..3 |
//!
//! C++ 里 Gain 是连续浮点，本站的参数只能是整数，所以按 0.1 dB 存（与 ds-drive / ds-1176
//! 这一族一致）；Q 按千分之一存，这样默认的 0.707 是精确的，而不是四舍五入到 0.71。
//!
//! Cutoff 和 Q 在 C++ 里是 log 刻度，本站的旋钮在存储值上是线性的（和 ds-minibands 的两个分频点
//! 一样），但 DSP 收到的 Hz / Q 数值与 C++ 完全相同。
//!
//! DSP 内联在本 crate 的 [`dsp`] 模块里（`crates/ds-dsp` 不动）。
//!
//! 界面换成 `ds-kit` 的编辑器，外观照 EPSM 参考截图 `DS FILTER/…Choongtai Sieve`：深蓝灰面板、
//! 石板灰的示波井、黄绿色（lime）强调色。井里画频响曲线（对数频率网格 + 折线，按 Type / Cutoff /
//! Q / Gain / Slope 现算），下面三个旋钮（CUTOFF / Q / GAIN），最底两排是 Type 与 Slope 的横向
//! 分段按钮，选中的一档用 lime 填底（这和截图里的按钮条一致）。

pub mod dsp;

use ds_kit::{Control, Kind, Levels, Mark, Setting, SmallFx, Sound, Spec};
use nih_plug::prelude::*;
use os_ui::{Canvas, Color, Font, Rect};

/// 参数下标，顺序与 C++ `namespace sieve { enum { Type, Cutoff, Q, Gain, Slope, Count }; }` 一致。
const TYPE: usize = 0;
/// 截止 / 中心频率（Hz）。
const CUTOFF: usize = 1;
/// Q，按千分之一存。
const Q: usize = 2;
/// 峰值 / shelf 的增益，按 0.1 dB 存。
const GAIN: usize = 3;
/// 斜率档位，0..3。
const SLOPE: usize = 4;

/// 七个模式，顺序照抄 `mini.h` 的 `kSieveTypes`，也是 C++ `Sieve::typeOf` 映射表的顺序。
const TYPE_NAMES: [&str; 7] = [
    "Low pass",
    "High pass",
    "Band pass",
    "Notch",
    "Peak",
    "Low shelf",
    "High shelf",
];

/// 四个斜率，顺序照抄 `mini.h` 的 `kSieveSlopes`（0 档是一级，3 档是四级）。
const SLOPE_NAMES: [&str; 4] = ["12 dB", "24 dB", "36 dB", "48 dB"];

/// 五个参数，范围与默认值照抄 `mini_info.cpp` 的 `sieve` 条目。
///
/// C++：`Type = ch("Type", kSieveTypes, 0)`、`Cutoff = lg("Cutoff", "Hz", 20, 20000, 1000)`、
/// `Q = lg("Q", "", 0.1, 18, 0.707)`、`Gain = lin("Gain", "dB", -24, 24, 0)`、
/// `Slope = ch("Slope", kSieveSlopes, 0)`。
const SETTINGS: [Setting; 5] = [
    Setting { id: "type", name: "Type", range: (0, 6), start: 0, magnet: None },
    Setting { id: "cutoff", name: "Cutoff", range: (20, 20_000), start: 1000, magnet: None },
    Setting { id: "q", name: "Q", range: (100, 18_000), start: 707, magnet: None },
    Setting { id: "gain", name: "Gain", range: (-240, 240), start: 0, magnet: Some(0) },
    Setting { id: "slope", name: "Slope", range: (0, 3), start: 0, magnet: None },
];

/// 面板 420×256（和这一族其它插件同一个尺寸）。卡片留空：深色外框、标题、示波井全由
/// [`backdrop`] 与 [`paint`] 自己画，好让深蓝灰底整片露出来（截图里也是一整块面板）。
const SIZE: (u32, u32) = (420, 256);

/// 频响井：上沿在标题下面，宽 392、高 92，左右各留 14。
const WELL: Rect = Rect::new(14.0, 34.0, 392.0, 92.0);

/// 三个旋钮的圆心横坐标（等距），半径 20；标签画在旋钮上方，数值文字由框架画在下方。
const KNOB_CUTOFF: f32 = 140.0;
const KNOB_Q: f32 = 262.0;
const KNOB_GAIN: f32 = 384.0;
const KNOB_Y: f32 = 162.0;
const KNOB_R: f32 = 20.0;

/// 控件数与参数数相同，一个参数一个控件：三个旋钮 + 两排横向分段按钮。
///
/// 分段按钮左边宽 42 的地方留给出「TYPE」「SLOPE」两个小标（在 [`paint`] 里画），按钮条本身
/// 从 x=56 铺到 x=408。两排分别在 y=203 / 225，各 18 px 高。
const CONTROLS: [Control; 5] = [
    Control::Knob { id: "cutoff", cx: KNOB_CUTOFF, cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "q", cx: KNOB_Q, cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "gain", cx: KNOB_GAIN, cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: true },
    Control::Segments { id: "type", x0: 56.0, x1: 408.0, y: 203.0, names: &TYPE_NAMES },
    Control::Segments { id: "slope", x0: 56.0, x1: 408.0, y: 225.0, names: &SLOPE_NAMES },
];

/// 旋钮名字（旋钮的 caption 留空，好让框架把实时数值画在旋钮下面）。
const LABELS: [(f32, f32, &'static str); 3] =
    [(KNOB_CUTOFF, 130.0, "CUTOFF"), (KNOB_Q, 130.0, "Q"), (KNOB_GAIN, 130.0, "GAIN")];

// ---------------------------------------------------------------------------------------------------------------
// 配色（照 Choongtai Sieve 截图：深蓝灰面板 + 石板灰井 + lime 强调色）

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
    name: "DS Mini Sieve",
    word: "SIEVE",
    about: "DS Studio's multi-mode filter",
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

/// 面板底色：深蓝灰的竖向渐变，顶上一条略亮的标题带（下面压一条淡 lime 的分隔线）。
fn backdrop(c: &mut Canvas, panel: Rect) {
    c.fill_rect_gradient(panel, PANEL_TOP, PANEL_BOTTOM, 0.0);
    c.fill_rect(Rect::new(0.0, 0.0, panel.w, 30.0), HEADER);
    c.fill_rect(Rect::new(0.0, 30.0, panel.w, 1.0), ACCENT.with_alpha(70));
    // 机身：一块比外框略亮的圆角面板，井和旋钮都落在它上面（截图里的卡片就是这个层次）。
    let body = Rect::new(8.0, 31.0, panel.w - 16.0, panel.h - 43.0);
    c.fill_rrect(body, 8.0, BODY_FILL);
    c.stroke_rrect(body.inset(0.5), 8.0, 1.0, BODY_LINE);
}

/// Q 存的是千分之一：0.707 显示成 "0.707"，1.0 显示成 "1"，18.0 显示成 "18"。
fn q_text(v: i32) -> String {
    let s = format!("{:.3}", v as f64 / 1000.0);
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s.is_empty() { "0".to_owned() } else { s.to_owned() }
}

/// 存进去的整数和给人看的文字的换算。
fn text(setting: usize, v: i32) -> String {
    match setting {
        TYPE => TYPE_NAMES.get(v.clamp(0, 6) as usize).copied().unwrap_or("Low pass").to_owned(),
        CUTOFF => format!("{v}Hz"),
        Q => q_text(v),
        GAIN => {
            let db = v as f32 / 10.0;
            if db == 0.0 { "0.0dB".to_owned() } else { format!("{db:+.1}dB") }
        }
        SLOPE => SLOPE_NAMES.get(v.clamp(0, 3) as usize).copied().unwrap_or("12 dB").to_owned(),
        _ => format!("{v}"),
    }
}

/// 把「数字 + 单位」拆开（先试长单位，"kHz" 必须在 "Hz" 前面）；没有单位时返回空字符串。
fn split_unit(s: &str) -> Option<(f32, &str)> {
    for unit in ["kHz", "Hz", "dB", "Q", "%"] {
        if let Some(head) = s.strip_suffix(unit) {
            let v: f32 = head.trim().parse().ok()?;
            return Some((v, unit));
        }
    }
    let v: f32 = s.parse().ok()?;
    Some((v, ""))
}

/// 档位名或裸数字 → 夹回范围的下标。
fn choice(names: &[&str], s: &str) -> Option<i32> {
    if let Some(i) = names.iter().position(|n| n.eq_ignore_ascii_case(s)) {
        return Some(i as i32);
    }
    let f: f32 = s.parse().ok()?;
    Some((f.round() as i32).clamp(0, names.len() as i32 - 1))
}

/// `text` 的逆：认档名、kHz / Hz / dB 后缀和裸数字，最后夹回范围。
fn parse(setting: usize, s: &str) -> Option<i32> {
    let t = s.trim();
    match setting {
        TYPE => choice(&TYPE_NAMES, t),
        SLOPE => choice(&SLOPE_NAMES, t),
        _ => {
            let (value, unit) = split_unit(t)?;
            match setting {
                CUTOFF => {
                    let hz = match unit {
                        "kHz" => value * 1000.0,
                        "Hz" | "" => value,
                        _ => return None,
                    };
                    Some(hz.round().clamp(20.0, 20_000.0) as i32)
                }
                Q => match unit {
                    "Q" | "" => Some((value * 1000.0).round().clamp(100.0, 18_000.0) as i32),
                    _ => None,
                },
                GAIN => match unit {
                    "dB" | "" => Some((value * 10.0).round().clamp(-240.0, 240.0) as i32),
                    _ => None,
                },
                _ => None,
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// 频响曲线：按 RBJ 二阶系数现算，再把级数乘上去

/// 画图用的采样率（编辑器里的曲线只是示意，与宿主实际采样率无关；48 kHz 和截图里的网格最接近）。
const PLOT_RATE: f64 = 48_000.0;

/// 图上频率的下限 / 上限（Hz）。
const PLOT_MIN_HZ: f32 = 20.0;
const PLOT_MAX_HZ: f32 = 20_000.0;

/// 网格竖线所在的频率（对数轴上每十倍频程十条，和截图里的密网格一样）。
const GRID_HZ: [f32; 21] = [
    20.0, 30.0, 40.0, 50.0, 60.0, 80.0, 100.0, 200.0, 300.0, 400.0, 500.0, 600.0, 800.0, 1000.0, 2000.0,
    3000.0, 4000.0, 5000.0, 6000.0, 8000.0, 10_000.0,
];

/// 频率 → 井里的横坐标（对数刻度）。
fn freq_x(well: Rect, hz: f32) -> f32 {
    let t = (hz.max(PLOT_MIN_HZ) / PLOT_MIN_HZ).log10() / (PLOT_MAX_HZ / PLOT_MIN_HZ).log10();
    well.x + 1.0 + t.clamp(0.0, 1.0) * (well.w - 2.0)
}

/// 一个 RBJ 二阶节在频率 `f` 处的幅度（dB）。`kind` 的顺序同 [`TYPE_NAMES`]。
fn biquad_db(kind: i32, f0: f64, q: f64, gain_db: f64, f: f64) -> f64 {
    let w0 = 2.0 * std::f64::consts::PI * f0 / PLOT_RATE;
    let (sn, cs) = (w0.sin(), w0.cos());
    let alpha = sn / (2.0 * q.max(0.0001));
    let a = 10f64.powf(gain_db / 40.0);
    // 每个模式给一组（未归一化的）RBJ 系数，下面按同一个 H(z) 求幅度。
    let (b0, b1, b2, a0, a1, a2): (f64, f64, f64, f64, f64, f64) = match kind.clamp(0, 6) {
        0 => {
            // Low pass
            ((1.0 - cs) / 2.0, 1.0 - cs, (1.0 - cs) / 2.0, 1.0 + alpha, -2.0 * cs, 1.0 - alpha)
        }
        1 => {
            // High pass
            ((1.0 + cs) / 2.0, -(1.0 + cs), (1.0 + cs) / 2.0, 1.0 + alpha, -2.0 * cs, 1.0 - alpha)
        }
        2 => {
            // Band pass（0 dB 峰值那种）
            (alpha, 0.0, -alpha, 1.0 + alpha, -2.0 * cs, 1.0 - alpha)
        }
        3 => {
            // Notch
            (1.0, -2.0 * cs, 1.0, 1.0 + alpha, -2.0 * cs, 1.0 - alpha)
        }
        4 => {
            // Peak
            (1.0 + alpha * a, -2.0 * cs, 1.0 - alpha * a, 1.0 + alpha / a, -2.0 * cs, 1.0 - alpha / a)
        }
        5 => {
            // Low shelf
            let two = 2.0 * a.sqrt() * alpha;
            (
                a * ((a + 1.0) - (a - 1.0) * cs + two),
                2.0 * a * ((a - 1.0) - (a + 1.0) * cs),
                a * ((a + 1.0) - (a - 1.0) * cs - two),
                (a + 1.0) + (a - 1.0) * cs + two,
                -2.0 * ((a - 1.0) + (a + 1.0) * cs),
                (a + 1.0) + (a - 1.0) * cs - two,
            )
        }
        _ => {
            // High shelf
            let two = 2.0 * a.sqrt() * alpha;
            (
                a * ((a + 1.0) + (a - 1.0) * cs + two),
                -2.0 * a * ((a - 1.0) + (a + 1.0) * cs),
                a * ((a + 1.0) + (a - 1.0) * cs - two),
                (a + 1.0) - (a - 1.0) * cs + two,
                2.0 * ((a - 1.0) - (a + 1.0) * cs),
                (a + 1.0) - (a - 1.0) * cs - two,
            )
        }
    };
    // 幅度只关心分子 / 分母的模长，a0 不必归一化。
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

/// 当前参数下某个频率的响应（dB）。级数只加在低通 / 高通 / 带通 / 陷波上，和 DSP 一样。
fn response_db(v: &[i32], f: f64) -> f64 {
    let kind = v.get(TYPE).copied().unwrap_or(0).clamp(0, 6);
    let f0 = v.get(CUTOFF).copied().unwrap_or(1000).clamp(20, 20_000) as f64;
    let q = (v.get(Q).copied().unwrap_or(707).max(1) as f64 / 1000.0).clamp(0.1, 18.0);
    let gain = v.get(GAIN).copied().unwrap_or(0) as f64 / 10.0;
    let levels = if kind <= 3 { v.get(SLOPE).copied().unwrap_or(0).clamp(0, 3) + 1 } else { 1 };
    biquad_db(kind, f0, q, gain, f) * levels as f64
}

/// 井里的 dB 上下限：曲线超出就贴着边画（截图里 48 dB 的低通也是这样平平地压在底线上）。
const PLOT_DB: f32 = 18.0;

/// 把 dB 换成井里的纵坐标（0 dB 在中间）。
fn db_y(well: Rect, db: f32) -> f32 {
    let inner = (well.h - 12.0) / 2.0;
    well.cy() - db.clamp(-PLOT_DB, PLOT_DB) / PLOT_DB * inner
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

/// 画一条带微弱外发光（截图里曲线有一圈柔光）的折线。
fn glow_curve(c: &mut Canvas, pts: &[(f32, f32)]) {
    c.polyline(pts, 4.0, CURVE.with_alpha(45));
    c.polyline(pts, 1.6, CURVE);
}

/// `Spec::paint`：标题、示波井（网格 + 频响曲线 + cutoff 竖线）、两个分段按钮的小标。
fn paint(c: &mut Canvas, _area: Rect, v: &[i32], _levels: Levels) {
    // 标题带：插件名在左上，副标题跟在下面一行。
    c.text(TITLE, 14.0, 3.0, ACCENT, "SIEVE");
    c.text(SUBTITLE, 14.0, 22.0, FAINT, "MULTI-MODE FILTER · 12-48 dB/OCT");

    // 井与网格。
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

    // Cutoff 竖线：淡 lime，方便对上曲线拐点。
    let f0 = v.get(CUTOFF).copied().unwrap_or(1000).clamp(20, 20_000) as f32;
    let cx = freq_x(WELL, f0).round();
    c.fill_rect(Rect::new(cx, WELL.y + 6.0, 1.0, WELL.h - 12.0), ACCENT.with_alpha(70));

    // dB 刻度（+12 / 0 / -12），画在井的左边；频率刻度留给网格线（截图里的井也不写数字）。
    for (db, s) in [(12.0f32, "+12"), (0.0, "0"), (-12.0, "-12")] {
        c.text(SMALL, WELL.x + 6.0, db_y(WELL, db) - 11.0, FAINT.with_alpha(180), s);
    }

    // 两排分段按钮左边的小标。
    c.text(SMALL, 14.0, 207.0, DIM, "TYPE");
    c.text(SMALL, 14.0, 229.0, DIM, "SLOPE");

    // 右上角的模式读数（井里曲线在讲同一件事，这里给人一个明确的字）。
    let mode = text(TYPE, v.get(TYPE).copied().unwrap_or(0));
    let w = c.text_width(SMALL, &mode);
    c.text(SMALL, 408.0 - w, 10.0, INK, &mode);
}

struct SieveSound {
    dsp: dsp::Sieve,
    v: [i32; 5],
}

impl SieveSound {
    /// 把存着的参数推给 DSP：C++ 也是每块读一次参数、重算一次系数。
    fn push(&mut self) {
        let v = self.v;
        self.dsp.set(v[TYPE], v[CUTOFF] as f64, v[Q] as f64 / 1000.0, v[GAIN] as f64 / 10.0, v[SLOPE]);
    }
}

impl Sound for SieveSound {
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
    let mut s = SieveSound { dsp: dsp::Sieve::new(rate as f64), v: [0; 5] };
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

pub struct DsMiniSieveKind;

impl Kind for DsMiniSieveKind {
    const SPEC: &'static Spec = SPEC;
    const CLAP_ID: &'static str = "org.openstudio.ds-minisieve";
    const CLAP_DESCRIPTION: &'static str = "DS Studio's multi-mode filter";
    const CLAP_FEATURES: &'static [ClapFeature] =
        &[ClapFeature::AudioEffect, ClapFeature::Filter, ClapFeature::Equalizer];
    const VST3_CLASS_ID: [u8; 16] = *b"DSMiniSieve00000";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] =
        &[Vst3SubCategory::Fx, Vst3SubCategory::Filter];
}

pub type DsMiniSieve = SmallFx<DsMiniSieveKind>;

#[cfg(not(feature = "linked"))]
nih_export_clap!(DsMiniSieve);
#[cfg(not(feature = "linked"))]
nih_export_vst3!(DsMiniSieve);
os_plugkit::linked_clap_entry!(DsMiniSieve);

#[cfg(test)]
mod tests {
    use super::*;

    /// 五个参数、五个控件，全都在 420×256 面板的可画区（8..412 × 28..244）里，每个参数正好一个控件。
    #[test]
    fn one_control_per_setting_and_every_control_is_inside_the_panel() {
        assert_eq!(SPEC.size, (420, 256));
        assert_eq!(SPEC.settings.len(), 5);
        assert_eq!(SPEC.controls.len(), SPEC.settings.len(), "控件数必须等于参数数");
        assert!(SPEC.cards.is_empty(), "面板整块自绘，不再套卡片");

        for control in SPEC.controls {
            match control {
                Control::Knob { id, cx, cy, r, .. } => {
                    // 旋钮的命中区是 cx ± (r + 3)、cy ± (r + 3)。
                    let (left, right) = (*cx - *r - 3.0, *cx + *r + 3.0);
                    let (top, bottom) = (*cy - *r - 3.0, *cy + *r + 3.0);
                    assert!(left >= 8.0 && right <= 412.0, "{id} 的左右出了面板：{left}..{right}");
                    assert!(top >= 28.0 && bottom <= 244.0, "{id} 的上下出了面板：{top}..{bottom}");
                    assert!(SPEC.settings.iter().any(|s| s.id == *id), "{id} 没有对应的参数");
                }
                Control::Segments { id, x0, x1, y, names } => {
                    let setting = SPEC
                        .settings
                        .iter()
                        .position(|s| s.id == *id)
                        .unwrap_or_else(|| panic!("{id} 没有对应的参数"));
                    // 一档一格：档数必须和参数范围一样多。
                    let (lo, hi) = SPEC.settings[setting].range;
                    assert_eq!(names.len() as i32, hi - lo + 1, "{id} 的档数与参数的 {lo}..{hi} 对不上");
                    assert!(*x0 >= 8.0 && *x1 <= 412.0, "{id} 的按钮条左右出了面板");
                    assert!(*y >= 31.0 && *y + 18.0 <= 244.0, "{id} 的按钮条上下出了面板");
                }
                _ => panic!("Sieve 只应有旋钮和两排分段按钮"),
            }
        }

        // 反过来：每个参数也都能找到一个控件。
        for setting in SPEC.settings.iter() {
            assert!(SPEC.controls.iter().any(|c| c.id() == setting.id), "{} 没有对应控件", setting.id);
        }
    }

    /// 参数范围、默认值与 C++ `mini_info.cpp` 的 `sieve` 条目逐项一致。
    #[test]
    fn parameter_ranges_and_defaults_copy_the_original() {
        assert_eq!(SETTINGS.len(), 5);

        // Type = ch("Type", kSieveTypes, 0)
        assert_eq!(SETTINGS[TYPE].range, (0, 6));
        assert_eq!(SETTINGS[TYPE].start, 0);
        assert_eq!(TYPE_NAMES.len(), 7);
        assert_eq!(TYPE_NAMES[0], "Low pass");
        assert_eq!(TYPE_NAMES[6], "High shelf");

        // Cutoff = lg("Cutoff", "Hz", 20, 20000, 1000)
        assert_eq!(SETTINGS[CUTOFF].range, (20, 20_000));
        assert_eq!(SETTINGS[CUTOFF].start, 1000);

        // Q = lg("Q", "", 0.1, 18, 0.707)，按千分之一存。
        assert_eq!(SETTINGS[Q].range, (100, 18_000));
        assert_eq!(SETTINGS[Q].start, 707);

        // Gain = lin("Gain", "dB", -24, 24, 0)，按 0.1 dB 存。
        assert_eq!(SETTINGS[GAIN].range, (-240, 240));
        assert_eq!(SETTINGS[GAIN].start, 0);

        // Slope = ch("Slope", kSieveSlopes, 0)
        assert_eq!(SETTINGS[SLOPE].range, (0, 3));
        assert_eq!(SETTINGS[SLOPE].start, 0);
        assert_eq!(SLOPE_NAMES, ["12 dB", "24 dB", "36 dB", "48 dB"]);

        // 两个分段按钮正好对上 C++ 的 kSieveTypes / kSieveSlopes。
        let mut lists = Vec::new();
        for control in SPEC.controls {
            if let Control::Segments { id, names, .. } = control {
                lists.push((*id, *names));
            }
        }
        assert_eq!(lists.len(), 2, "Sieve 只有 Type 和 Slope 两个按钮条");
        assert_eq!(lists[0], ("type", &TYPE_NAMES[..]));
        assert_eq!(lists[1], ("slope", &SLOPE_NAMES[..]));
    }

    /// 每个参数的每个值，显示成文字后都能原样解析回来。
    #[test]
    fn every_value_survives_text_and_parse() {
        for setting in 0..SETTINGS.len() {
            let (lo, hi) = SETTINGS[setting].range;
            for v in lo..=hi {
                let shown = text(setting, v);
                let back = parse(setting, &shown).unwrap_or_else(|| panic!("参数 {setting} 的 {v} 显示为 {shown} 解不回来"));
                assert_eq!(back, v, "参数 {setting} 的值 {v} 显示为 {shown} 后解析成了 {back}");
                assert_eq!(text(setting, back), shown, "参数 {setting} 的值 {v} 来回一趟文字变了");
            }
        }

        // 几种手输的写法。
        assert_eq!(parse(TYPE, "high shelf"), Some(6));
        assert_eq!(parse(TYPE, "2"), Some(2));
        assert_eq!(parse(CUTOFF, "1kHz"), Some(1000));
        assert_eq!(parse(CUTOFF, "1.5 kHz"), Some(1500));
        assert_eq!(parse(CUTOFF, "12"), Some(20), "低于下限要夹回去");
        assert_eq!(parse(Q, "0.707Q"), Some(707));
        assert_eq!(parse(GAIN, "-12.5"), Some(-125));
        assert_eq!(parse(SLOPE, "48 dB"), Some(3));
        assert_eq!(parse(SLOPE, "99"), Some(3), "越界要夹回去");
    }

    /// 曲线用的二阶幅度与手算的已知点一致：低通在 cutoff 处约 -3 dB，高通在 cutoff 处约 -3 dB，
    /// 峰值滤波器在中心是 +gain dB。
    #[test]
    fn the_plotted_response_matches_the_filter() {
        // 默认：低通 1 kHz、Q 0.707。
        let lp = response_db(&[0, 1000, 707, 0, 0], 1000.0);
        assert!((lp + 3.0).abs() < 0.3, "1 kHz 低通在 1 kHz 应约 -3 dB，算到 {lp:+.2}");
        // 陡 12 dB/oct 的低通在 10 kHz 要明显低于在 1 kHz。
        assert!(response_db(&[0, 1000, 707, 0, 0], 10_000.0) < -30.0);
        // 级联：四级低通的 dB 是单级的四倍（12 / 24 / 36 / 48 dB/oct）。
        let one = response_db(&[0, 1000, 707, 0, 0], 4000.0);
        let four = response_db(&[0, 1000, 707, 0, 3], 4000.0);
        assert!((four / one - 4.0).abs() < 1e-6, "四级应是单级 ×4：{one} vs {four}");
        // Peak：中心 +12 dB。
        let peak = response_db(&[4, 1000, 707, 120, 0], 1000.0);
        assert!((peak - 12.0).abs() < 0.2, "峰值中心应约 +12 dB，算到 {peak:+.2}");
        // 画图时夹在 ±18 dB 里。
        assert_eq!(response_db(&[0, 20, 707, 0, 3], 20_000.0).clamp(-18.0, 18.0), -18.0);
    }

    /// 默认参数造出来的声音就是 Low pass / 1000 Hz / Q 0.707 / 0 dB / 12 dB：1 kHz 处正好 -3 dB。
    #[test]
    fn the_default_sound_is_a_thousand_hertz_low_pass() {
        fn rms(x: &[f32]) -> f64 {
            (x.iter().map(|v| (*v as f64) * (*v as f64)).sum::<f64>() / x.len() as f64).sqrt()
        }
        fn db(x: f64) -> f64 {
            20.0 * x.max(1e-30).log10()
        }

        let mut s = sound(48_000, &[]);
        let frames = 24_000;
        let input: Vec<f32> =
            (0..frames).map(|i| (std::f64::consts::TAU * 1000.0 * i as f64 / 48_000.0).sin() as f32).collect();
        let mut left = input.clone();
        let mut right = input.clone();
        s.process(&mut left, &mut right);
        assert!(left.iter().all(|v| v.is_finite()), "默认参数的输出不该有 NaN");

        // 0.2 s 之后取 125 个整周期。
        let level = db(rms(&left[9_600..21_600])) - db(rms(&input[9_600..21_600]));
        assert!((level + 3.0).abs() < 0.3, "默认的 1 kHz 低通在 1 kHz 处应该约 -3 dB，量到 {level:+.2} dB");
        assert_eq!(left, right, "同一个滤波器、同一串样本，左右声道应该一致");
    }
}
