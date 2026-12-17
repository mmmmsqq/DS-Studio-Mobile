//! DS Morph EQ：DS Studio Mobile 的可变形三段 EQ。
//!
//! 低搁架 120 Hz + 峰值 1 kHz（Q 0.9）+ 高搁架 6 kHz 三段串联，三段各 ±18 dB；Morph（0..100）把它们的中
//! 心频率整体推动：0 = 0.5×、50 = 原位置、100 = 2×。参数顺序固定：Low、Mid、High、Morph、Mix，增益按
//! 0.1 dB 存成整数（±180 = ±18.0 dB）。DSP 在本 crate 的 [`dsp`] 里，不碰 `crates/ds-dsp`。
//!
//! 外观沿用 DS Biquad 那一套深蓝灰面板（`#1B2430`→`#111822`）+ 顶上 34 px 标题带 + 预设条，中间一块近黑的
//! 频响井：井里画 20 Hz..20 kHz 的对数频率轴、±18 dB 的网格与 0 dB 中线，再叠两条曲线——「原始位置」
//! （Morph = 50，淡青虚线）与「当前位置」（青色实线），两条之间填一层半透明青色，填出的宽度就是移动量。
//! 最底下一排五个旋钮：Low / Mid / High / Morph / Mix。
//!
//! 面板整块自绘，所以没有 `display`；预设按钮画在第一张卡片（预设条）上，保存 / 载入与宿主预设照常。

mod dsp;

use ds_kit::{Card, Control, Kind, Levels, Mark, Setting, SmallFx, Sound, Spec};
use nih_plug::prelude::*;
use os_ui::{Canvas, Color, Font, Rect};

/// 参数下标：顺序固定（保存状态按顺序读）。
const LOW: usize = 0;
const MID: usize = 1;
const HIGH: usize = 2;
const MORPH: usize = 3;
const MIX: usize = 4;

/// 五个设置：三段增益（0.1 dB 一格）、Morph（%）、Mix（%）。
const SETTINGS: [Setting; 5] = [
    Setting { id: "low", name: "Low", range: (-180, 180), start: 0, magnet: Some(0) },
    Setting { id: "mid", name: "Mid", range: (-180, 180), start: 0, magnet: Some(0) },
    Setting { id: "high", name: "High", range: (-180, 180), start: 0, magnet: Some(0) },
    Setting { id: "morph", name: "Morph", range: (0, 100), start: 50, magnet: Some(50) },
    Setting { id: "mix", name: "Mix", range: (0, 100), start: 100, magnet: Some(100) },
];

/// 面板 420×256：标题带 0..34、预设条 34..62、频响井 72..162、旋钮名字 176、五个旋钮 cy = 206。
const SIZE: (u32, u32) = (420, 256);

/// 标题带的高度（预设条正好接在它下面）。
const HEAD_H: f32 = 34.0;

/// 一张卡：顶部预设条（预设按钮画在它顶部）。
const CARDS: [Card; 1] = [Card { x0: 8.0, x1: 412.0, y0: 34.0, y1: 62.0, heading: "" }];

/// 频响井：整块面板宽、上下各留 14 / 10，高 90。
const WELL: Rect = Rect::new(14.0, 72.0, 392.0, 90.0);

/// 旋钮半径、圆心 y 与五个圆心的横坐标（Low / Mid / High / Morph / Mix）。
const KNOB_R: f32 = 15.0;
const KNOB_Y: f32 = 206.0;
const KNOB_X: [f32; 5] = [50.0, 135.0, 220.0, 305.0, 380.0];

/// 控件数与参数数相同，一个参数一个旋钮（三段是双极的，Morph / Mix 不是）。
const CONTROLS: [Control; 5] = [
    Control::Knob { id: "low", cx: KNOB_X[0], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: true },
    Control::Knob { id: "mid", cx: KNOB_X[1], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: true },
    Control::Knob { id: "high", cx: KNOB_X[2], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: true },
    Control::Knob { id: "morph", cx: KNOB_X[3], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "mix", cx: KNOB_X[4], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: false },
];

/// 旋钮名字（旋钮的 caption 留空，好让框架把实时数值画在旋钮下面）。
const LABELS: [(f32, f32, &'static str); 5] = [
    (KNOB_X[0], 176.0, "LOW"),
    (KNOB_X[1], 176.0, "MID"),
    (KNOB_X[2], 176.0, "HIGH"),
    (KNOB_X[3], 176.0, "MORPH"),
    (KNOB_X[4], 176.0, "MIX"),
];

// ---------------------------------------------------------------------------------------------------------------
// 配色（深蓝灰面板 + 青绿强调，井里另有一档淡青给「原始位置」）

/// 面板底色：深蓝灰的竖向渐变。
const PANEL_TOP: Color = Color::rgb(0x1B2430);
const PANEL_BOTTOM: Color = Color::rgb(0x111822);
/// 标题带：比面板亮一档。
const HEAD: Color = Color::rgb(0x222E3A);
/// 频响井的底、边框与网格。
const WELL_BG: Color = Color::rgb(0x0C1218);
const WELL_LINE: Color = Color::rgb(0x2A3846);
const GRID: Color = Color::rgb(0x26333F);
/// 强调色：青绿（标题前的竖条、曲线、旋钮弧线、数值）。
const ACCENT: Color = Color::rgb(0x5FD0B0);
/// 淡青：井里「原始位置」那条虚线（比强调色淡，不抢当前位置的戏）。
const GHOST: Color = Color::rgb(0x7FA8A2);
/// 面板上的亮字与淡字。
const INK: Color = Color::rgb(0xD8E4EC);
const FAINT: Color = Color::rgb(0x7E8F9C);

const TITLE: Font = Font::condensed(18, 0).bold();
const SUB: Font = Font::new(8).bold();
const TINY: Font = Font::new(7);

/// 四个工厂预设：名字 + 五个整数，顺序同 [`SETTINGS`]（low, mid, high, morph, mix）。
const PRESETS: &[(&str, &[i32])] = &[
    ("Neutral", &[0, 0, 0, 50, 100]),
    ("Dark", &[40, 0, -30, 25, 100]),
    ("Bright", &[-20, 0, 40, 75, 100]),
    ("Scoop", &[30, -30, 20, 50, 100]),
];

pub const SPEC: &Spec = &Spec {
    name: "DS Morph EQ",
    word: "MORPH EQ",
    about: "DS Studio's morphing EQ",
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

/// 存进去的整数和给人看的文字：三段是 `+3.0dB` / `-3.0dB`，Morph / Mix 是百分数。
fn text(setting: usize, v: i32) -> String {
    match setting {
        LOW | MID | HIGH => format!("{:+.1}dB", v as f32 / 10.0),
        _ => format!("{v}%"),
    }
}

/// 只留数字、小数点和正负号，其余（`dB` / `%` / 空格）都丢掉。
fn number(s: &str) -> Option<f32> {
    let t: String = s.chars().filter(|c| c.is_ascii_digit() || *c == '.' || *c == '-' || *c == '+').collect();
    let v: f32 = t.parse().ok()?;
    if v.is_finite() { Some(v) } else { None }
}

/// `text` 的逆：认 `dB` / `%` 后缀，也认不带后缀的纯数字，最后夹回该参数的范围。
fn parse(setting: usize, s: &str) -> Option<i32> {
    let f = number(s)?;
    let (lo, hi) = SETTINGS.get(setting)?.range;
    // 三段按 0.1 dB 存，Morph / Mix 按百分之一存。
    let scaled = match setting {
        LOW | MID | HIGH => f * 10.0,
        _ => f,
    };
    Some((scaled.round() as i32).clamp(lo, hi))
}

/// 参数里的增益（0.1 dB 整数）→ dB。
fn gain(v: &[i32], setting: usize) -> f64 {
    f64::from(v.get(setting).copied().unwrap_or(0)) / 10.0
}

/// 把存着的参数推给 DSP（每块一次，跟这一族插件的做法一致）。
fn push(engine: &mut dsp::MorphEq, v: &[i32], left: &mut [f32], right: &mut [f32]) {
    engine.process(
        left,
        right,
        gain(v, LOW),
        gain(v, MID),
        gain(v, HIGH),
        f64::from(v.get(MORPH).copied().unwrap_or(50).clamp(0, 100)),
        f64::from(v.get(MIX).copied().unwrap_or(100).clamp(0, 100)) / 100.0,
    );
}

struct MorphEqSound {
    dsp: dsp::MorphEq,
    v: [i32; 5],
}

impl Sound for MorphEqSound {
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
        push(&mut self.dsp, &v, left, right);
    }
}

fn sound(rate: u32, v: &[i32]) -> Box<dyn Sound> {
    let mut s = MorphEqSound { dsp: dsp::MorphEq::new(f64::from(rate)), v: [0; 5] };
    s.set_sample_rate(rate);
    s.v = std::array::from_fn(|i| SETTINGS[i].start);
    s.set(v);
    Box::new(s)
}

/// `Spec::backdrop`：深蓝灰渐变 + 34 px 标题带 + 下缘一像素暗线 + 名字前面一道青绿竖条（与 DS Biquad 同底）。
fn backdrop(c: &mut Canvas, panel: Rect) {
    c.fill_rect_gradient(panel, PANEL_TOP, PANEL_BOTTOM, 0.0);
    c.fill_rect(Rect::new(0.0, 0.0, panel.w, HEAD_H), HEAD);
    c.fill_rect(Rect::new(0.0, HEAD_H - 1.0, panel.w, 1.0), ACCENT.with_alpha(80));
    c.fill_rrect(Rect::new(10.0, 7.0, 3.0, 20.0), 1.5, ACCENT);
}

// ---------------------------------------------------------------------------------------------------------------
// 频响井：对数频率轴 + ±18 dB 网格 +「原始位置 / 当前位置」两条曲线

/// 图上频率的下限 / 上限（Hz）。
const PLOT_MIN_HZ: f32 = 20.0;
const PLOT_MAX_HZ: f32 = 20_000.0;

/// 曲线的点数（两端都算）。
const PLOT_POINTS: usize = 160;

/// 井里的增益量程（dB）：上下各 18，0 dB 在井的中间。
const PLOT_DB: f32 = 18.0;

/// 画图用的采样率（编辑器里的曲线只是示意，与宿主实际采样率无关；48 kHz 和井里的网格最接近）。
const PLOT_RATE: f64 = 48_000.0;

/// 网格竖线所在的频率（对数轴上每个十倍频程约十条）。
const GRID_HZ: [f32; 13] = [
    20.0, 30.0, 50.0, 100.0, 200.0, 300.0, 500.0, 1_000.0, 2_000.0, 3_000.0, 5_000.0, 10_000.0, 20_000.0,
];

/// 井底写数字的几个频率（只是刻度，网格线本身更密）。
const AXIS_HZ: [f32; 3] = [100.0, 1_000.0, 10_000.0];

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

/// 井底刻度上的频率文字：`100` / `1k` / `10k`。
fn axis_text(hz: f32) -> String {
    if hz < 1_000.0 { format!("{hz:.0}") } else { format!("{}k", hz / 1_000.0) }
}

/// 井里的网格：对数频率竖线 + 每 6 dB 一条横线，0 dB 那条用淡青绿（±18 dB 的上下沿也画出来）。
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

/// 当前参数下的合成频响：对数频率上取 [`PLOT_POINTS`] 个点，夹到 ±18 dB。
fn curve(gains: [f64; 3], morph: f64) -> Vec<(f32, f32)> {
    let mut pts = Vec::with_capacity(PLOT_POINTS);
    for i in 0..PLOT_POINTS {
        let t = i as f32 / (PLOT_POINTS - 1) as f32;
        let hz = PLOT_MIN_HZ * (PLOT_MAX_HZ / PLOT_MIN_HZ).powf(t);
        let db = dsp::response_db(gains[0], gains[1], gains[2], morph, f64::from(hz), PLOT_RATE) as f32;
        pts.push((freq_x(hz), db_y(db)));
    }
    pts
}

/// 两条曲线之间填一层半透明青绿：填出来的宽度就是 Morph 把三段推走的距离（Morph = 50 时是一条线，填不出东西）。
fn fill_between(c: &mut Canvas, now: &[(f32, f32)], orig: &[(f32, f32)]) {
    if now.len() < 2 || orig.len() < 2 {
        return;
    }
    let mut poly = Vec::with_capacity(now.len() + orig.len());
    poly.extend_from_slice(now);
    poly.extend(orig.iter().rev().copied());
    c.fill_polygon(&poly, ACCENT.with_alpha(34));
}

/// 虚线：沿着折线按 4 px 实线 + 3 px 空白画过去（「原始位置」那条用）。
fn dashed(c: &mut Canvas, pts: &[(f32, f32)], width: f32, col: Color) {
    /// 一段实线与一段空白各多长（像素）。
    const DASH: f32 = 4.0;
    const GAP: f32 = 3.0;
    let cycle = DASH + GAP;
    let mut phase = 0.0f32;
    for pair in pts.windows(2) {
        let (x0, y0) = pair[0];
        let (x1, y1) = pair[1];
        let (dx, dy) = (x1 - x0, y1 - y0);
        let len = (dx * dx + dy * dy).sqrt();
        if !len.is_finite() || len <= 1e-4 {
            continue;
        }
        let (ux, uy) = (dx / len, dy / len);
        let mut s = 0.0f32;
        // 每条线段接着上一条的相位画；`room` 至少 0.001，步长不会是 0，循环一定结束。
        while s < len {
            let on = phase < DASH;
            let room = if on { DASH - phase } else { cycle - phase }.max(1e-3);
            let step = room.min(len - s);
            if on {
                c.line(x0 + ux * s, y0 + uy * s, x0 + ux * (s + step), y0 + uy * (s + step), width, col);
            }
            s += step;
            phase = if phase + step >= cycle { 0.0 } else { phase + step };
        }
    }
}

/// 井顶的图例：一小段虚线 + `ORIGINAL`，一小段实线 + `CURRENT`。
fn legend(c: &mut Canvas) {
    let y = WELL.y + 8.5;
    let dash_pts = [(WELL.x + 9.0, y), (WELL.x + 25.0, y)];
    dashed(c, &dash_pts, 1.2, GHOST);
    c.text(TINY, WELL.x + 29.0, WELL.y + 5.0, GHOST, "ORIGINAL");
    let solid = [(WELL.x + 76.0, y), (WELL.x + 92.0, y)];
    c.polyline(&solid, 1.6, ACCENT);
    c.text(TINY, WELL.x + 96.0, WELL.y + 5.0, ACCENT, "CURRENT");
}

/// `Spec::paint`：标题 / 副标题，井（网格、0 dB 中线、两条曲线与它们之间的填充、图例、频率刻度）。
fn paint(c: &mut Canvas, _area: Rect, v: &[i32], _levels: Levels) {
    // 标题带上的两行字（标题带本身的底在 [`backdrop`] 里画）。
    c.text(TITLE, 20.0, 5.0, INK, "DS MORPH EQ");
    c.text(SUB, 20.0, 24.0, FAINT, "SHIFTING CURVE");

    let gains = [gain(v, LOW), gain(v, MID), gain(v, HIGH)];
    let morph = v.get(MORPH).copied().unwrap_or(50).clamp(0, 100);
    let morph_f = f64::from(morph);

    // 井：圆角深色底 + 一像素边框 + 网格。
    c.fill_rrect(WELL, 6.0, WELL_BG);
    c.stroke_rrect(WELL.inset(0.5), 6.0, 1.0, WELL_LINE);
    grid(c);

    // 两条曲线：先填两者之间的移动量，再画虚线（原位置）与实线（当前位置）。
    let now = curve(gains, morph_f);
    let orig = curve(gains, dsp::MORPH_MID);
    fill_between(c, &now, &orig);
    dashed(c, &orig, 1.2, GHOST);
    // 实线带一层微弱外发光（和这一族其它插件同一个画法）。
    c.polyline(&now, 4.0, ACCENT.with_alpha(40));
    c.polyline(&now, 1.6, ACCENT);

    legend(c);

    // 井右上角的 Morph 读数：百分数 + 三段的频率倍数；下面一行写明井的量程。
    let scale = dsp::morph_scale(morph_f);
    let read = format!("MORPH {morph}% · ×{scale:.2}");
    c.text_right(TINY, WELL.right() - 8.0, WELL.y + 5.0, FAINT, &read);
    c.text_right(TINY, WELL.right() - 8.0, WELL.y + 15.0, FAINT.with_alpha(150), "±18 dB");

    // 左边的 dB 刻度（+12 / 0 / -12；上下沿的 ±18 dB 由网格与右上角的量程交代）。
    for (db, s) in [(12.0f32, "+12"), (0.0, "0"), (-12.0, "-12")] {
        c.text(TINY, WELL.x + 6.0, db_y(db) - 9.0, FAINT.with_alpha(180), s);
    }

    // 井底的频率刻度（100 / 1k / 10k）。
    for hz in AXIS_HZ {
        let x = freq_x(hz).round();
        let s = axis_text(hz);
        let w = c.text_width(TINY, &s);
        c.text(TINY, (x - w / 2.0).round(), WELL.bottom() - 13.0, FAINT.with_alpha(170), &s);
    }
}

pub struct DsMorphEqKind;

impl Kind for DsMorphEqKind {
    const SPEC: &'static Spec = SPEC;
    const CLAP_ID: &'static str = "org.openstudio.ds-morph-eq";
    const CLAP_DESCRIPTION: &'static str = "DS Studio's morphing EQ";
    const CLAP_FEATURES: &'static [ClapFeature] = &[ClapFeature::AudioEffect, ClapFeature::Equalizer];
    const VST3_CLASS_ID: [u8; 16] = *b"DSStudioMorphEq0";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] = &[Vst3SubCategory::Fx, Vst3SubCategory::Eq];
}

pub type DsMorphEq = SmallFx<DsMorphEqKind>;

#[cfg(not(feature = "linked"))]
nih_export_clap!(DsMorphEq);
#[cfg(not(feature = "linked"))]
nih_export_vst3!(DsMorphEq);
os_plugkit::linked_clap_entry!(DsMorphEq);

#[cfg(test)]
mod tests {
    use super::*;

    /// 五个参数、五个旋钮：每个参数都有控件，每个控件都对得上参数。
    #[test]
    fn one_control_per_setting() {
        assert_eq!(SPEC.size, (420, 256));
        assert_eq!(SETTINGS.len(), 5);
        assert_eq!(SPEC.controls.len(), SPEC.settings.len(), "控件数必须等于参数数");
        assert_eq!(SPEC.labels.len(), 5, "五个旋钮各一个名字");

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

        // 顺序固定：low / mid / high / morph / mix，Morph 与 Mix 的默认值分别是 50 与 100。
        let ids: Vec<&str> = SPEC.settings.iter().map(|s| s.id).collect();
        assert_eq!(ids, ["low", "mid", "high", "morph", "mix"]);
        assert_eq!(SPEC.start(), [0, 0, 0, 50, 100]);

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

    /// 每个旋钮（含 3 px 命中区）都在 420×256 面板里，而且都在频响井下面；旋钮名字在井与旋钮之间。
    #[test]
    fn every_control_is_inside_the_panel() {
        for control in SPEC.controls {
            let Control::Knob { id, cx, cy, r, .. } = control else {
                panic!("Morph EQ 的每个参数都该是旋钮");
            };
            // 旋钮的命中区是 cx ± (r + 3)、cy ± (r + 3)。
            let (left, right) = (cx - r - 3.0, cx + r + 3.0);
            let (top, bottom) = (cy - r - 3.0, cy + r + 3.0);
            assert!(left >= 8.0 && right <= 412.0, "{id} 的左右出了面板：{left}..{right}");
            assert!(top >= 0.0 && bottom <= 256.0, "{id} 的上下出了面板：{top}..{bottom}");
            assert!(top >= WELL.bottom(), "{id} 压到井上了（井到 {} 为止）", WELL.bottom());
        }
        // 旋钮名字也在面板里、在井下面、在旋钮上面。
        for &(cx, top, name) in SPEC.labels {
            assert!(cx >= 8.0 && cx <= 412.0, "{name} 的名字出了面板");
            assert!(top >= WELL.bottom() && top + 12.0 <= KNOB_Y - KNOB_R - 3.0, "{name} 的名字挡住了旋钮");
        }
    }

    /// 界面文字和输入的互相换算（含 text → parse 的往返）。
    #[test]
    fn text_and_parse_round_trip() {
        // 三段增益：0.1 dB 一格，正数带 +。
        assert_eq!(text(LOW, 0), "+0.0dB");
        assert_eq!(text(LOW, 40), "+4.0dB");
        assert_eq!(text(MID, -30), "-3.0dB");
        assert_eq!(text(HIGH, -180), "-18.0dB");
        assert_eq!(text(HIGH, 180), "+18.0dB");
        // Morph / Mix：百分数。
        assert_eq!(text(MORPH, 50), "50%");
        assert_eq!(text(MORPH, 0), "0%");
        assert_eq!(text(MIX, 100), "100%");

        assert_eq!(parse(LOW, "+4.0dB"), Some(40));
        assert_eq!(parse(MID, "-3.0 dB"), Some(-30));
        assert_eq!(parse(HIGH, "-18"), Some(-180));
        assert_eq!(parse(MORPH, "25%"), Some(25));
        assert_eq!(parse(MIX, "100"), Some(100));
        assert_eq!(parse(LOW, "999"), Some(180), "越界要夹回范围");
        assert_eq!(parse(MORPH, "-40"), Some(0), "越界要夹回范围");
        assert_eq!(parse(MID, "abc"), None);

        // 整个范围跑一遍：text → parse → text 不变。
        for (k, setting) in SETTINGS.iter().enumerate() {
            for v in setting.range.0..=setting.range.1 {
                let t = text(k, v);
                let back = parse(k, &t).unwrap_or_else(|| panic!("{} {v}: {t}", setting.id));
                assert_eq!(text(k, back), t, "{} {v}", setting.id);
            }
        }
    }
}
