//! DS Bass Boost：DS Studio Mobile 的低频增强器——低搁架提升 + 低频谐波激励。
//!
//! 外壳照 `ds-kit` 的 [`Spec`] / [`SmallFx`]（和 ds-gate / ds-biquad 一样）：DSP 在 [`dsp`]，
//! 参数、保存状态、编辑器都交给框架。四个参数顺序固定，保存状态也按这个顺序读：
//! Freq（提升中心 Hz）、Boost（搁架提升 0..100 %，即 0..+15 dB）、Harmonics（低频谐波激励量 %）、
//! Mix（干湿比 %）。
//!
//! 界面是暖近黑面板（`#241E1A`→`#151110`）+ 橙色强调色（`#E08A3C`）：顶上一条 34 px 标题带、下缘
//! 一条橙色分隔线、标题前一道橙色竖条；标题带下面一张空标题的窄卡片放预设按钮；中间一块近黑的
//! 频响井——井里画低搁架的频响曲线（128 点，纵轴 ±18 dB）、0 dB 中线、低频谐波的一排柱状示意，
//! 和 Freq 那道竖线（旁边标 `80 Hz`）；底下一行四个旋钮，名字在旋钮上方、实时数值由框架用强调色
//! 画在旋钮下面。

mod dsp;

use ds_kit::{Card, Control, Kind, Levels, Mark, Setting, SmallFx, Sound, Spec};
use nih_plug::prelude::*;
use os_ui::{Canvas, Color, Font, Rect};

/// 参数下标：顺序固定（保存状态按顺序读）。
const FREQ: usize = 0;
const BOOST: usize = 1;
const HARMONICS: usize = 2;
const MIX: usize = 3;

/// 四个设置：提升中心（Hz）、搁架提升（%）、谐波激励量（%）、干湿比（%）。
const SETTINGS: [Setting; 4] = [
    Setting { id: "freq", name: "Freq", range: (30, 300), start: 80, magnet: None },
    Setting { id: "boost", name: "Boost", range: (0, 100), start: 45, magnet: None },
    Setting { id: "harmonics", name: "Harmonics", range: (0, 100), start: 30, magnet: None },
    Setting { id: "mix", name: "Mix", range: (0, 100), start: 100, magnet: Some(100) },
];

/// 面板 420×256：标题带 0..34、预设条 34..62、井 72..164、旋钮名字 172、旋钮 187..221。
const SIZE: (u32, u32) = (420, 256);

/// 标题带的高度。
const HEAD_H: f32 = 34.0;

/// 预设条：和 ds-gate / ds-hit-repeater 一样，一张空标题的窄卡片放着顶部预设按钮。
const CARDS: [Card; 1] = [Card { x0: 8.0, x1: 412.0, y0: 34.0, y1: 62.0, heading: "" }];

/// 中间的频响井：宽 392、高 92。
const WELL: Rect = Rect::new(14.0, 72.0, 392.0, 92.0);

/// 一行四个旋钮：cy = 204、r = 17，x = 70/170/270/370。
const KNOB_Y: f32 = 204.0;
const KNOB_R: f32 = 17.0;
const KNOB_X: [f32; 4] = [70.0, 170.0, 270.0, 370.0];

/// 四个旋钮，id 顺序同 [`SETTINGS`]。
const CONTROLS: [Control; 4] = [
    Control::Knob { id: "freq", cx: KNOB_X[0], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "boost", cx: KNOB_X[1], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "harmonics", cx: KNOB_X[2], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "mix", cx: KNOB_X[3], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: false },
];

/// 旋钮名字（caption 留空，好让框架把实时数值画在旋钮下面）。
const LABELS: [(f32, f32, &'static str); 4] = [
    (KNOB_X[0], 172.0, "FREQ"),
    (KNOB_X[1], 172.0, "BOOST"),
    (KNOB_X[2], 172.0, "HARMONICS"),
    (KNOB_X[3], 172.0, "MIX"),
];

/// Freq 的范围（Hz），和 [`SETTINGS`] 里的一致。
const FREQ_MIN: i32 = 30;
const FREQ_MAX: i32 = 300;

/// Boost 满 100 % 时低搁架在天底（DC）的提升量（dB）。
const MAX_BOOST_DB: f32 = 15.0;

// ---------------------------------------------------------------------------------------------------------------
// 配色（暖近黑面板 + 橙色强调）

/// 面板底色：暖近黑的竖向渐变。
const PANEL_TOP: Color = Color::rgb(0x241E1A);
const PANEL_BOTTOM: Color = Color::rgb(0x151110);
/// 标题带：比面板亮一档，下缘一条橙色分隔线。
const HEAD: Color = Color::rgb(0x2C2520);
/// 频响井的底、边框与网格。
const WELL_BG: Color = Color::rgb(0x120E0C);
const WELL_LINE: Color = Color::rgb(0x33291F);
const GRID: Color = Color::rgb(0x33291F);
/// 0 dB 中线：比别的网格线亮一档。
const GRID_MID: Color = Color::rgb(0x4B3B2C);
/// 强调色：橙（标题、竖条、旋钮弧线、频响曲线、Freq 竖线）。
const ACCENT: Color = Color::rgb(0xE08A3C);
/// 面板上的亮字 / 淡字。
const INK: Color = Color::rgb(0xE6DCD2);
const DIM: Color = Color::rgb(0x8F8175);

const TITLE: Font = Font::condensed(18, 0).bold();
const SUB: Font = Font::new(8).bold();
const SMALL: Font = Font::new(9).bold();
const TINY: Font = Font::new(7);

/// 四个工厂预设：名字 + 四个整数，顺序同 [`SETTINGS`]（freq, boost, harmonics, mix）。
const PRESETS: &[(&str, &[i32])] = &[
    ("Subtle", &[80, 25, 10, 100]),
    ("808", &[60, 60, 70, 100]),
    ("Club", &[90, 45, 35, 100]),
    ("Sub", &[45, 80, 20, 100]),
];

pub const SPEC: &Spec = &Spec {
    name: "DS Bass Boost",
    word: "BASS BOOST",
    about: "DS Studio's bass enhancer",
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

/// 存进去的整数和给人看的文字的换算：Freq 是 Hz，其余三个是 %。
fn text(setting: usize, v: i32) -> String {
    match setting {
        FREQ => format!("{v}Hz"),
        BOOST | HARMONICS | MIX => format!("{v}%"),
        _ => format!("{v}"),
    }
}

/// `text` 的逆：把尾巴上的单位字母和百分号一起去掉，剩下的当数字，最后夹回范围。
fn parse(setting: usize, s: &str) -> Option<i32> {
    let t = s.trim();
    let t = t.trim_end_matches(|c: char| c.is_ascii_alphabetic() || c == '%').trim();
    let f: f64 = t.parse().ok()?;
    if !f.is_finite() {
        return None;
    }
    let (lo, hi) = SETTINGS.get(setting)?.range;
    Some((f.round() as i32).clamp(lo, hi))
}

struct BassBoostSound {
    dsp: dsp::BassBoost,
    v: [i32; 4],
}

impl Sound for BassBoostSound {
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
            v[FREQ] as f64,
            v[BOOST] as f64,
            v[HARMONICS] as f64,
            v[MIX] as f64,
        );
    }
}

fn sound(rate: u32, v: &[i32]) -> Box<dyn Sound> {
    let mut s = BassBoostSound { dsp: dsp::BassBoost::new(rate as f64), v: [0; 4] };
    s.set_sample_rate(rate);
    s.v = std::array::from_fn(|i| SETTINGS[i].start);
    s.set(v);
    Box::new(s)
}

/// `Spec::backdrop`：暖近黑竖向渐变 + 34 px 标题带 + 下缘一条橙色分隔线 + 标题前一道橙色竖条。
fn backdrop(c: &mut Canvas, panel: Rect) {
    c.fill_rect_gradient(panel, PANEL_TOP, PANEL_BOTTOM, 0.0);
    // 标题带：亮一档的横条，下缘一条橙色细线收边。
    c.fill_rect(Rect::new(0.0, 0.0, panel.w, HEAD_H), HEAD);
    c.fill_rect(Rect::new(0.0, HEAD_H - 1.0, panel.w, 1.0), ACCENT.with_alpha(90));
    // 插件名前面一道橙色竖条。
    c.fill_rrect(Rect::new(10.0, 7.0, 3.0, 20.0), 1.5, ACCENT);
}

// ---------------------------------------------------------------------------------------------------------------
// 频响：和 DSP 用同一份 RBJ 系数算幅度

/// 画图用的采样率（编辑器里的曲线只是示意，与宿主实际采样率无关；48 kHz 和井里的网格最接近）。
const PLOT_RATE: f64 = 48_000.0;

/// 图上频率的下限 / 上限（Hz）：低频增强器只看 20 Hz..1 kHz。
const PLOT_MIN_HZ: f32 = 20.0;
const PLOT_MAX_HZ: f32 = 1_000.0;

/// 曲线取多少个点。
const PLOT_POINTS: usize = 320;

/// 井里的 dB 上下限（±18 dB）：曲线超出就贴着边画。
const PLOT_DB: f32 = 18.0;

/// 网格竖线所在的频率（对数轴上每十倍频程十条）。
const GRID_HZ: [f32; 14] = [
    20.0, 30.0, 40.0, 50.0, 60.0, 80.0, 100.0, 200.0, 300.0, 400.0, 500.0, 600.0, 800.0, 1000.0,
];

/// 井底写数字的几个频率（只是刻度，网格线本身更密）。
const AXIS_HZ: [f32; 3] = [20.0, 100.0, 1000.0];

/// 井里画曲线的那块：左右各留 10，上面留 16（读数行），下面留 14（刻度行）。
fn plot(w: Rect) -> Rect {
    Rect::new(w.x + 10.0, w.y + 16.0, w.w - 20.0, w.h - 30.0)
}

/// 频率 → 井里的横坐标（对数刻度）。
fn freq_x(p: Rect, hz: f32) -> f32 {
    let t = (hz.max(PLOT_MIN_HZ) / PLOT_MIN_HZ).log10() / (PLOT_MAX_HZ / PLOT_MIN_HZ).log10();
    p.x + t.clamp(0.0, 1.0) * p.w
}

/// dB → 井里的纵坐标（0 dB 在正中）。
fn db_y(p: Rect, db: f32) -> f32 {
    p.cy() - db.clamp(-PLOT_DB, PLOT_DB) / PLOT_DB * (p.h / 2.0)
}

/// 井：圆角深色底 + 1 px 边。
fn well_frame(c: &mut Canvas, r: Rect) {
    c.fill_rrect(r, 6.0, WELL_BG);
    c.stroke_rrect(r.inset(0.5), 6.0, 1.0, WELL_LINE);
}

/// 井里的网格：对数频率竖线 + ±18 / ±12 / ±6 / 0 dB 横线（0 dB 那条亮一档）。
fn grid(c: &mut Canvas, p: Rect) {
    for hz in GRID_HZ {
        let x = freq_x(p, hz).round();
        c.fill_rect(Rect::new(x, p.y, 1.0, p.h), GRID);
    }
    for db in [-18.0f32, -12.0, -6.0, 0.0, 6.0, 12.0, 18.0] {
        let y = db_y(p, db).round();
        let col = if db == 0.0 { GRID_MID } else { GRID };
        c.fill_rect(Rect::new(p.x, y, p.w, 1.0), col);
    }
}

/// 低频谐波的柱状示意：Freq 的整数倍上各一根（1 倍是低频本体，2..4 倍是 tanh 生出来的谐波），
/// 越高的谐波越矮，柱高随 Harmonics 量；Harmonics 为 0 时一根都不画。
fn bars(c: &mut Canvas, p: Rect, freq: i32, harmonics: i32) {
    let amount = harmonics.clamp(0, 100) as f32 / 100.0;
    if amount <= 0.0 {
        return;
    }
    let base = db_y(p, 0.0);
    for k in 1..=4 {
        let hz = freq as f32 * k as f32;
        if hz > PLOT_MAX_HZ {
            break;
        }
        // 1 倍频 11 dB、2 倍 5.5 dB……再乘激励量，柱顶永远在井的范围内。
        let top = db_y(p, 11.0 / k as f32 * amount);
        if base - top < 2.0 {
            continue;
        }
        let x = freq_x(p, hz).round();
        let bw = 7.0;
        // 越高的谐波越淡，柱子看起来像一排往下走的分量。
        let alpha = 170u8.saturating_sub(22 * (k as u8 - 1));
        c.fill_rrect(Rect::new(x - bw / 2.0, top, bw, base - top), 2.0, ACCENT.with_alpha(alpha));
    }
}

/// 低搁架的频响曲线：对数频率上取 [`PLOT_POINTS`] 个点，夹到 ±18 dB。
fn curve(c: &mut Canvas, p: Rect, freq: i32, boost: i32) {
    let mut pts = [(0.0f32, 0.0f32); PLOT_POINTS];
    for (i, pt) in pts.iter_mut().enumerate() {
        let t = i as f32 / (PLOT_POINTS - 1) as f32;
        let hz = PLOT_MIN_HZ * (PLOT_MAX_HZ / PLOT_MIN_HZ).powf(t);
        let db = dsp::shelf_db(hz as f64, freq as f64, boost as f64, PLOT_RATE)
            .clamp(-PLOT_DB as f64, PLOT_DB as f64) as f32;
        *pt = (freq_x(p, hz), db_y(p, db));
    }
    // 一条带微弱外发光的曲线（和这一族其它插件同一个画法）。
    c.polyline(&pts, 4.0, ACCENT.with_alpha(45));
    c.polyline(&pts, 1.6, ACCENT);
}

/// Freq 那道竖线与旁边的标注（默认 `80 Hz`）；靠右时把标注往左让，免得写出井外。
fn marker(c: &mut Canvas, p: Rect, freq: i32) {
    let x = freq_x(p, freq as f32).round();
    c.fill_rect(Rect::new(x, p.y, 1.0, p.h), ACCENT.with_alpha(110));
    let label = format!("{freq} Hz");
    let tw = c.text_width(SMALL, &label);
    let lx = if x + 4.0 + tw <= p.right() - 2.0 {
        x + 4.0
    } else {
        (x - 4.0 - tw).max(p.x + 2.0)
    };
    c.text(SMALL, lx, p.bottom() - 10.0, ACCENT, &label);
}

/// `Spec::paint`：标题 / 副标题、井（网格 + 谐波柱 + 搁架曲线 + Freq 竖线 + 刻度 + 提升量读数）。
///
/// 旋钮的名字由 [`LABELS`] 画在旋钮上方，数值由框架用强调色画在旋钮下面。
fn paint(c: &mut Canvas, _area: Rect, v: &[i32], _levels: Levels) {
    // 标题带上的两行字（标题带本身的底在 backdrop 里画）。
    c.text(TITLE, 20.0, 5.0, ACCENT, "DS BASS BOOST");
    c.text(SUB, 20.0, 24.0, DIM, "LOW SHELF · HARMONICS");

    let freq = v.get(FREQ).copied().unwrap_or(80).clamp(FREQ_MIN, FREQ_MAX);
    let boost = v.get(BOOST).copied().unwrap_or(45).clamp(0, 100);
    let harmonics = v.get(HARMONICS).copied().unwrap_or(30).clamp(0, 100);

    well_frame(c, WELL);
    let p = plot(WELL);
    grid(c, p);
    bars(c, p, freq, harmonics);
    curve(c, p, freq, boost);
    marker(c, p, freq);

    // 井右上角：低频段（DC 附近）的提升量。
    let lifted = boost as f32 / 100.0 * MAX_BOOST_DB;
    c.text_right(SMALL, WELL.right() - 9.0, WELL.y + 4.0, INK, &format!("{lifted:+.1} dB"));

    // 井底的频率刻度（20 / 100 / 1k）。
    for hz in AXIS_HZ {
        let s = if hz < 1000.0 { format!("{hz:.0}") } else { format!("{}k", hz / 1000.0) };
        let w = c.text_width(TINY, &s);
        let x = (freq_x(p, hz) - w / 2.0).round().clamp(WELL.x + 6.0, WELL.right() - 6.0 - w);
        c.text(TINY, x, WELL.bottom() - 12.0, DIM, &s);
    }
}

pub struct DsBassBoostKind;

impl Kind for DsBassBoostKind {
    const SPEC: &'static Spec = SPEC;
    const CLAP_ID: &'static str = "org.openstudio.ds-bass-boost";
    const CLAP_DESCRIPTION: &'static str = "DS Studio's bass enhancer";
    const CLAP_FEATURES: &'static [ClapFeature] = &[ClapFeature::AudioEffect, ClapFeature::Equalizer];
    const VST3_CLASS_ID: [u8; 16] = *b"DSStudioBassBst0";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] = &[Vst3SubCategory::Fx, Vst3SubCategory::Eq];
}

pub type DsBassBoost = SmallFx<DsBassBoostKind>;

#[cfg(not(feature = "linked"))]
nih_export_clap!(DsBassBoost);
#[cfg(not(feature = "linked"))]
nih_export_vst3!(DsBassBoost);
// 编进宿主里时用它（`linked`），和别的 ds 插件一样。
os_plugkit::linked_clap_entry!(DsBassBoost);

#[cfg(test)]
mod tests {
    use super::*;

    /// 四个参数各一个旋钮，顺序对得上；预设都写全了四个值、都在范围里。
    #[test]
    fn one_control_per_setting() {
        assert_eq!(SPEC.size, (420, 256));
        assert_eq!(SPEC.settings.len(), 4);
        assert_eq!(SPEC.controls.len(), SPEC.settings.len(), "控件数必须等于参数数");
        assert_eq!(SPEC.labels.len(), SPEC.controls.len(), "四个旋钮各一个名字");

        for (k, setting) in SETTINGS.iter().enumerate() {
            assert_eq!(SPEC.index(setting.id), Some(k), "{} 的顺序不对", setting.id);
            assert_eq!(
                SPEC.controls.iter().filter(|c| c.id() == setting.id).count(),
                1,
                "{} 没有对应控件",
                setting.id
            );
        }
        for control in SPEC.controls {
            assert!(
                SPEC.settings.iter().any(|s| s.id == control.id()),
                "{} 没有对应的参数",
                control.id()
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

    /// 每个控件（含命中区）都在 420×256 面板里；旋钮在井下面，名字夹在井和旋钮之间。
    #[test]
    fn every_control_is_inside_the_panel() {
        // 题面给的几何：井、旋钮中心 / 半径 / x 位置。
        assert_eq!((WELL.x, WELL.y, WELL.w, WELL.h), (14.0, 72.0, 392.0, 92.0));
        assert_eq!((KNOB_Y, KNOB_R), (204.0, 17.0));
        assert_eq!(KNOB_X, [70.0, 170.0, 270.0, 370.0]);

        for control in SPEC.controls {
            match control {
                Control::Knob { id, cx, cy, r, .. } => {
                    // 旋钮的命中区是 cx ± (r + 3)、cy ± (r + 3)。
                    let (left, right) = (cx - r - 3.0, cx + r + 3.0);
                    let (top, bottom) = (cy - r - 3.0, cy + r + 3.0);
                    assert!(left >= 8.0 && right <= 412.0, "{id} 的左右出了面板：{left}..{right}");
                    assert!(top >= WELL.bottom(), "{id} 压到井上了（井到 {} 为止）", WELL.bottom());
                    assert!(bottom + 12.0 <= 256.0, "{id} 的数值会掉出面板：{bottom}");
                }
                _ => panic!("DS Bass Boost 的控件只该有旋钮"),
            }
        }
        // 旋钮名字也在面板里，而且在井和旋钮的命中区之间。
        for &(cx, top, name) in SPEC.labels {
            assert!(cx >= 8.0 && cx <= 412.0, "{name} 的名字出了面板");
            assert!(top >= WELL.bottom(), "{name} 压到井了");
            assert!(top + 10.0 <= KNOB_Y - KNOB_R - 3.0, "{name} 压到旋钮的命中区");
        }
    }

    /// 界面文字和输入的互相换算（含 text → parse 的往返）。
    #[test]
    fn text_and_parse_round_trip() {
        // 每个值写成文字再读回来还是同一个值。
        for (k, setting) in SETTINGS.iter().enumerate() {
            for v in setting.range.0..=setting.range.1 {
                let t = text(k, v);
                assert_eq!(parse(k, &t), Some(v), "{} 的 {v}：{t}", setting.id);
            }
        }

        // Freq 是 Hz，其余三个是 %。
        assert_eq!(text(FREQ, 80), "80Hz");
        assert_eq!(text(FREQ, 30), "30Hz");
        assert_eq!(text(FREQ, 300), "300Hz");
        assert_eq!(text(BOOST, 45), "45%");
        assert_eq!(text(HARMONICS, 30), "30%");
        assert_eq!(text(MIX, 100), "100%");

        // 不带单位、大写、前后空格都认，越界夹回范围。
        assert_eq!(parse(FREQ, " 80HZ "), Some(80));
        assert_eq!(parse(FREQ, "5"), Some(30), "越界要夹回下限");
        assert_eq!(parse(FREQ, "999"), Some(300), "越界要夹回上限");
        assert_eq!(parse(BOOST, "150%"), Some(100));
        assert_eq!(parse(HARMONICS, "30"), Some(30));
        assert_eq!(parse(MIX, "45%"), Some(45));

        // 认不出的输入不猜。
        assert_eq!(parse(MIX, ""), None);
        assert_eq!(parse(MIX, "abc"), None);
        assert_eq!(parse(FREQ, "Hz"), None);
    }
}
