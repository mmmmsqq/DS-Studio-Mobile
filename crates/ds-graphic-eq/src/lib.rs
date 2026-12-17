//! DS Graphic EQ：DS Studio Mobile 的十段图示均衡。
//!
//! 十个频段（31 / 62 / 125 / 250 / 500 / 1k / 2k / 4k / 8k / 16k Hz）各一只 peaking biquad（Q = 1.4），
//! 串起来再乘一个输出增益；DSP 就在本 crate 的 [`dsp`] 里，不碰 `ds-dsp`。十个频段全是 0 dB 时整条
//! 滤波器链跳过，直通是逐位相同的。
//!
//! 参数按 0.1 dB 存：十个频段都是 -180..180（±18.0 dB），`output` 是 -120..120（±12.0 dB），默认全 0。
//! 界面上十个推子（`b31`..`b16k`）都是双极的，0 dB 在行程正中，`marks` 上画一条中点刻度。
//!
//! 外观是一块 420×256 的深蓝灰面板：顶上标题带（`DS GRAPHIC EQ` / `TEN BAND`，右端一个输出增益读数），
//! 下面一条预设卡片（Flat / Smiley / Vocal / Lo-Fi，按钮由框架画在卡片顶部），再下面是一块近黑的频响井
//! ——十根冰蓝柱子从井里的 0 dB 线上下长，井底标着每段的频率；最下面一排十个竖直推子（x 从 30 到 372，
//! 38 px 一格），右端一颗 Output 小旋钮（402, 190）。

mod dsp;

use ds_kit::{Card, Control, Kind, Levels, Mark, Setting, SmallFx, Sound, Spec};
use nih_plug::prelude::*;
use os_ui::{Canvas, Color, Font, Rect};

/// 输出增益在 [`SETTINGS`] 里的下标：十个频段占 0..9，输出排在最后。
const OUTPUT: usize = 10;

/// 十一个参数：十个频段的增益（0.1 dB 一格，±18.0 dB）+ 输出增益（0.1 dB 一格，±12.0 dB）。
///
/// 频段的顺序就是 `b31` / `b62` / `b125` / `b250` / `b500` / `b1k` / `b2k` / `b4k` / `b8k` / `b16k`，
/// 与 [`dsp::CENTERS`] 一一对应；`magnet` 都落在 0，拖回零点不费劲。
const SETTINGS: [Setting; 11] = [
    Setting { id: "b31", name: "31 Hz", range: (-180, 180), start: 0, magnet: Some(0) },
    Setting { id: "b62", name: "62 Hz", range: (-180, 180), start: 0, magnet: Some(0) },
    Setting { id: "b125", name: "125 Hz", range: (-180, 180), start: 0, magnet: Some(0) },
    Setting { id: "b250", name: "250 Hz", range: (-180, 180), start: 0, magnet: Some(0) },
    Setting { id: "b500", name: "500 Hz", range: (-180, 180), start: 0, magnet: Some(0) },
    Setting { id: "b1k", name: "1 kHz", range: (-180, 180), start: 0, magnet: Some(0) },
    Setting { id: "b2k", name: "2 kHz", range: (-180, 180), start: 0, magnet: Some(0) },
    Setting { id: "b4k", name: "4 kHz", range: (-180, 180), start: 0, magnet: Some(0) },
    Setting { id: "b8k", name: "8 kHz", range: (-180, 180), start: 0, magnet: Some(0) },
    Setting { id: "b16k", name: "16 kHz", range: (-180, 180), start: 0, magnet: Some(0) },
    Setting { id: "output", name: "Output", range: (-120, 120), start: 0, magnet: Some(0) },
];

/// 面板 420×256：标题带 0..30、预设卡片 34..62、频响井 66..142、推子 150..226、Output 旋钮 190。
const SIZE: (u32, u32) = (420, 256);

/// 一张预设卡片：框架把预设按钮画在它顶部（8..412 × 34..62，与 66 起的井不打架）。
const CARDS: [Card; 1] = [Card { x0: 8.0, x1: 412.0, y0: 34.0, y1: 62.0, heading: "" }];

/// 十个推子的横坐标：38 px 一格，从 30 到 372。
const BAND_X: [f32; dsp::BANDS] = [30.0, 68.0, 106.0, 144.0, 182.0, 220.0, 258.0, 296.0, 334.0, 372.0];

/// 十个频段的参数 id，顺序同 [`SETTINGS`]。
const BAND_IDS: [&str; dsp::BANDS] =
    ["b31", "b62", "b125", "b250", "b500", "b1k", "b2k", "b4k", "b8k", "b16k"];

/// 频率文字（推子上方由框架画，井底由 [`paint`] 画）。
const BAND_TEXT: [&str; dsp::BANDS] = ["31", "62", "125", "250", "500", "1k", "2k", "4k", "8k", "16k"];

/// 0 dB 在双极推子行程的正中：`marks` 上一条刻度，中点一眼可见。
const MID_MARK: &[f32] = &[0.5];

/// 一个频段的推子：双极、冰蓝、0 dB 在中点。
const fn band(i: usize) -> Control {
    Control::Fader {
        id: BAND_IDS[i],
        x: BAND_X[i],
        top: 164.0,
        bot: 226.0,
        label: BAND_TEXT[i],
        col: ACCENT,
        bipolar: true,
        marks: MID_MARK,
    }
}

/// 十个推子 + 右端一颗 Output 旋钮（半径 12，命中区在 420×256 里）。
const CONTROLS: [Control; 11] = [
    band(0),
    band(1),
    band(2),
    band(3),
    band(4),
    band(5),
    band(6),
    band(7),
    band(8),
    band(9),
    Control::Knob { id: "output", cx: 402.0, cy: 190.0, r: 12.0, caption: "", bipolar: true },
];

/// 旋钮名字（Output 的 caption 留空，好让框架把实时数值画在旋钮下面）。
const LABELS: [(f32, f32, &'static str); 1] = [(402.0, 166.0, "OUTPUT")];

// ---------------------------------------------------------------------------------------------------------------
// 配色：深蓝灰面板 + 冰蓝强调

/// 面板底色：深蓝灰的竖向渐变。
const PANEL_TOP: Color = Color::rgb(0x1B2430);
const PANEL_BOTTOM: Color = Color::rgb(0x111822);
/// 标题带：比面板亮一档。
const HEAD: Color = Color::rgb(0x222E3A);
/// 频响井的底、边与格线。
const WELL_BG: Color = Color::rgb(0x0C1218);
const GRID: Color = Color::rgb(0x26333F);
/// 强调色：冰蓝（柱子、推子、0 dB 线、标题）。
const ACCENT: Color = Color::rgb(0x7FC8E8);
/// 面板上的亮字 / 淡字。
const INK: Color = Color::rgb(0xD8E4EC);
const DIM: Color = Color::rgb(0x7E8F9C);

/// 标题带的高度（预设卡片的顶从 34 开始）。
const HEAD_H: f32 = 30.0;

/// 频响井：标题带与预设卡片下面那一条。
const WELL: Rect = Rect::new(14.0, 66.0, 392.0, 76.0);

/// 井里柱子的满刻度（dB）：与参数的 ±180（0.1 dB 一格）一致。
const DB_FULL: f32 = 18.0;

/// 柱宽（px）。
const BAR_W: f32 = 12.0;

/// 井底留给频率文字的一行：柱子最长只画到离井底这么多。
const FOOT: f32 = 14.0;

const TITLE: Font = Font::condensed(15, 0).bold();
const SUB: Font = Font::new(7).bold();
const TINY: Font = Font::new(7);
const FREQ: Font = Font::new(6);

/// 四个工厂预设：名字 + 十一个整数，顺序同 [`SETTINGS`]。
const PRESETS: &[(&str, &[i32])] = &[
    ("Flat", &[0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]),
    ("Smiley", &[60, 40, 0, -30, -40, -30, 0, 20, 30, 20, 0]),
    ("Vocal", &[-40, -20, 0, 20, 30, 20, 10, 0, 0, 0, 0]),
    ("Lo-Fi", &[40, 30, 20, 10, 0, -20, -40, -60, -70, -80, -30]),
];

pub const SPEC: &Spec = &Spec {
    name: "DS Graphic EQ",
    word: "GRAPHIC EQ",
    about: "DS Studio's ten-band graphic EQ",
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

/// 存进去的整数（0.1 dB）换成给人看的文字：`+0.0dB`、`-12.0dB`（十个频段与输出同一个单位）。
fn text(_setting: usize, v: i32) -> String {
    format!("{:+.1}dB", v as f32 / 10.0)
}

/// `text` 的逆：认 `dB` 后缀（大小写都认），也认不带后缀的纯数字，按 0.1 dB 存，最后夹回范围。
fn parse(setting: usize, s: &str) -> Option<i32> {
    let t = s.trim();
    let t = t.strip_suffix("dB").or_else(|| t.strip_suffix("DB")).or_else(|| t.strip_suffix("db")).unwrap_or(t).trim();
    let f: f64 = t.parse().ok()?;
    let (lo, hi) = SETTINGS.get(setting)?.range;
    // 非有限值（inf / NaN）经 `as` 转换各自饱和 / 归零，再夹一次就都在范围里了。
    Some((f * 10.0).round().clamp(lo as f64, hi as f64) as i32)
}

/// `Spec::backdrop`：整块面板的深蓝灰渐变 + 顶上一条标题带 + 频响井的底、边与横向格线。
fn backdrop(c: &mut Canvas, r: Rect) {
    c.fill_rect_gradient(r, PANEL_TOP, PANEL_BOTTOM, 0.0);
    // 标题带：亮一档的横条，下缘一条冰蓝细线收边。
    c.fill_rect(Rect::new(0.0, 0.0, r.w, HEAD_H), HEAD);
    c.fill_rect(Rect::new(0.0, HEAD_H - 1.0, r.w, 1.0), ACCENT.with_alpha(50));
    // 频响井。
    well(c, WELL);
}

/// 一块近黑的井：圆角底、一像素边、±6 / ±12 / ±18 dB 的横向格线（0 dB 线由 [`paint`] 用强调色画）。
fn well(c: &mut Canvas, r: Rect) {
    c.fill_rrect(r, 6.0, WELL_BG);
    c.stroke_rrect(r.inset(0.5), 6.0, 1.0, GRID);
    let (zero, half) = (r.cy(), r.h / 2.0 - FOOT);
    for db in [-18.0f32, -12.0, -6.0, 6.0, 12.0, 18.0] {
        let y = (zero - db / DB_FULL * half).round();
        c.fill_rect(Rect::new(r.x + 8.0, y, r.w - 16.0, 1.0), GRID);
    }
}

/// `Spec::paint`：标题带（名字、副标题、右端的输出读数）与井里的十段柱状频响。
///
/// 每根柱子从井里的 0 dB 线长起（正增益向上、负向下），柱长按 ±18 dB 折算到半井高；井底一行
/// 频率文字。十个推子的名字与数值由框架自己画。
fn paint(c: &mut Canvas, _area: Rect, v: &[i32], _levels: Levels) {
    // 标题带：名字前面一道冰蓝竖条，名字本身也用冰蓝。
    c.fill_rrect(Rect::new(12.0, 7.0, 3.0, 12.0), 1.5, ACCENT);
    c.text(TITLE, 20.0, 3.0, ACCENT, "DS GRAPHIC EQ");
    c.text(SUB, 21.0, 20.0, DIM, "TEN BAND");
    // 标题带右端：输出增益读数（右端那颗旋钮的值，扫一眼就见）。
    let out = format!("OUT {:+.1} dB", v.get(OUTPUT).copied().unwrap_or(0) as f32 / 10.0);
    c.text_right(TINY, 406.0, 12.0, DIM, &out);

    // 井：0 dB 线 + 十根柱子 + 井底的频率。
    let zero = WELL.cy().round();
    c.fill_rect(Rect::new(WELL.x + 8.0, zero, WELL.w - 16.0, 1.0), ACCENT.with_alpha(80));
    // 柱子最长只画到离井底 FOOT 的地方，好给频率文字让出一行。
    let half = WELL.h / 2.0 - FOOT;
    for (i, x) in BAND_X.iter().enumerate() {
        let db = (v.get(i).copied().unwrap_or(0) as f32 / 10.0).clamp(-DB_FULL, DB_FULL);
        let h = (db.abs() / DB_FULL * half).round();
        if h >= 1.0 {
            // 正增益从 0 dB 线往上，负增益往下。
            let top = if db > 0.0 { zero - h } else { zero };
            let bar = Rect::new(x - BAR_W / 2.0, top, BAR_W, h);
            let col = if db > 0.0 { ACCENT.with_alpha(210) } else { ACCENT.with_alpha(140) };
            c.fill_rrect(bar, 2.0, col);
            // 柱端一道亮线：柱长读得准。
            let cap = if db > 0.0 {
                Rect::new(bar.x, bar.y, bar.w, 1.0)
            } else {
                Rect::new(bar.x, bar.bottom() - 1.0, bar.w, 1.0)
            };
            c.fill_rect(cap, INK.with_alpha(170));
        } else {
            // 0 dB：中点一个小点，看得见这一段没动。
            c.fill_rect(Rect::new(x - 1.0, zero - 1.0, 2.0, 2.0), ACCENT.with_alpha(110));
        }
        c.text_center(FREQ, Rect::new(x - 14.0, WELL.bottom() - 11.0, 28.0, 9.0), DIM, BAND_TEXT[i]);
    }
}

struct GraphicEqSound {
    dsp: dsp::GraphicEq,
    /// 十一个参数：十个频段增益 + 输出，都是 0.1 dB 整数。
    v: [i32; 11],
}

impl Sound for GraphicEqSound {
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
        // 十一个整数拷成一个固定长度数组：不分配。
        let gains: [i32; dsp::BANDS] = std::array::from_fn(|i| self.v[i]);
        self.dsp.process(left, right, &gains, self.v[OUTPUT]);
    }
}

fn sound(rate: u32, v: &[i32]) -> Box<dyn Sound> {
    let mut s = GraphicEqSound { dsp: dsp::GraphicEq::new(rate as f64), v: [0; 11] };
    s.v = std::array::from_fn(|i| SETTINGS[i].start);
    s.set_sample_rate(rate);
    s.set(v);
    Box::new(s)
}

pub struct DsGraphicEqKind;

impl Kind for DsGraphicEqKind {
    const SPEC: &'static Spec = SPEC;
    const CLAP_ID: &'static str = "org.openstudio.ds-graphic-eq";
    const CLAP_DESCRIPTION: &'static str = "DS Studio's ten-band graphic EQ";
    const CLAP_FEATURES: &'static [ClapFeature] =
        &[ClapFeature::AudioEffect, ClapFeature::Equalizer];
    const VST3_CLASS_ID: [u8; 16] = *b"DSStudioGraphic0";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] =
        &[Vst3SubCategory::Fx, Vst3SubCategory::Eq];
}

pub type DsGraphicEq = SmallFx<DsGraphicEqKind>;

#[cfg(not(feature = "linked"))]
nih_export_clap!(DsGraphicEq);
#[cfg(not(feature = "linked"))]
nih_export_vst3!(DsGraphicEq);
os_plugkit::linked_clap_entry!(DsGraphicEq);

#[cfg(test)]
mod tests {
    use super::*;

    /// 十一个参数、十一个控件（十个推子 + 一个 Output 旋钮），一个参数对上一个控件，反过来也一样；
    /// 预设的条数必须和参数数一样，否则按钮永远点不亮。
    #[test]
    fn one_control_per_setting() {
        assert_eq!(SPEC.size, (420, 256));
        assert_eq!(SPEC.settings.len(), 11);
        assert_eq!(SPEC.controls.len(), SPEC.settings.len(), "控件数必须等于参数数");
        for c in SPEC.controls {
            assert!(SPEC.settings.iter().any(|s| s.id == c.id()), "{} 没有对应的参数", c.id());
        }
        for s in SPEC.settings {
            assert_eq!(SPEC.controls.iter().filter(|c| c.id() == s.id).count(), 1, "{} 的控件不止一个", s.id);
            assert!((s.range.0..=s.range.1).contains(&s.start), "{} 的默认值出了范围", s.id);
        }
        for (name, values) in SPEC.presets {
            assert_eq!(values.len(), SPEC.settings.len(), "{name} 的预设少写了参数");
        }
    }

    /// 控件（含命中区）都在 420×256 面板里；预设卡片也在面板里，而且不压到井（井从 66 起）。
    #[test]
    fn every_control_is_inside_the_panel() {
        let (w, h) = (SPEC.size.0 as f32, SPEC.size.1 as f32);
        for c in SPEC.controls {
            // 命中区：推子是 x ± 11、top - 8 .. bot + 8；旋钮是半径再放 3 px。
            let r = match c {
                Control::Fader { x, top, bot, .. } => {
                    Rect::new(*x - 11.0, *top - 8.0, 22.0, *bot - *top + 16.0)
                }
                Control::Knob { cx, cy, r, .. } => {
                    Rect::new(*cx - *r - 3.0, *cy - *r - 3.0, 2.0 * (*r + 3.0), 2.0 * (*r + 3.0))
                }
                _ => panic!("Graphic EQ 只有推子和旋钮"),
            };
            assert!(
                r.x >= 0.0 && r.y >= 0.0 && r.right() <= w && r.bottom() <= h,
                "{} 出了面板：{:?}",
                c.id(),
                r
            );
            assert!(r.y >= WELL.bottom(), "{} 压到了井（井底 {}）：{:?}", c.id(), WELL.bottom(), r);
        }
        for card in SPEC.cards {
            assert!(card.x0 >= 0.0 && card.y0 >= 0.0, "卡片出了面板左边 / 上边");
            assert!(card.x1 <= w && card.y1 <= h, "卡片出了面板右边 / 下边");
            assert!(card.y1 < WELL.y, "预设卡片压到了井：{} < {}", card.y1, WELL.y);
        }
    }

    /// 界面文字和输入的互相换算：每个参数的每个取值都往返一致，越界的输入夹回范围。
    #[test]
    fn text_and_parse_round_trip() {
        assert_eq!(text(0, 0), "+0.0dB", "b31 的 0");
        assert_eq!(text(5, 60), "+6.0dB", "b1k 的 +6 dB");
        assert_eq!(text(OUTPUT, -120), "-12.0dB");
        assert_eq!(parse(5, "+6.0dB"), Some(60));
        assert_eq!(parse(OUTPUT, "-12.0"), Some(-120));
        assert_eq!(parse(0, "500"), Some(180), "超出范围的输入夹到 +18 dB");
        assert_eq!(parse(0, "-500"), Some(-180));
        assert_eq!(parse(5, "inf"), Some(180), "非有限值也夹回范围，不 panic");

        for (k, s) in SPEC.settings.iter().enumerate() {
            for v in s.range.0..=s.range.1 {
                let t = text(k, v);
                let back = parse(k, &t).unwrap_or_else(|| panic!("{} {v}: {t} 读不回来", s.id));
                assert_eq!(back, v, "{} {v}: {t}", s.id);
                assert_eq!(text(k, back), t, "{} {v}", s.id);
            }
        }
    }
}
