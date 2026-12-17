//! DS Pultec：DS Studio 的 Pultec 风格程序 EQ（EQP-1A 式的低频 / 高频搁架）。
//!
//! 十二个参数分四处，和面板上的位置一致：LOW FREQUENCY（Low Boost / Low Atten 两只大旋钮 + 四档频点
//! 20/30/60/100 Hz）、HIGH FREQUENCY（High Boost / High Atten 两只大旋钮 + 中间小一号的 Bandwidth（Q）+ 提升七档
//! 3k..16k 与衰减三档 5k/10k/20k）、底部（Input / Output / Mix 三只旋钮 + 一排预设按钮 + Bypass 开关）。
//! 预设不是 DSP 参数，而是 `Spec::presets` 里的一组完整参数值：一个 `preset` 整数没法在宿主自动化里一次
//! 改十二个参数，所以这里用 ds-kit 的预设按钮——点一下就把整组值写进十二个参数（宿主和声音同时收到）。
//! `input` 是进入 EQ 前的增益，`bypass` 是真正的旁通参数，见 [`dsp`]。
//!
//! DSP 在 [`dsp`] 里：低频是 Q 0.7 的 low shelf 提升串一个 Q 0.7 的峰值衰减，两者同频，做 Pultec 那种“同频
//! boost + atten 的低频鼓包”；高频是 Q 由 Bandwidth 决定的高搁架提升，串一个在 High Atten Freq 上截止的一阶
//! 低通式衰减。
//!
//! 外观照 Pultec EQP-1A 的米色面板：米色渐变（`#E4D6B4`→`#CDBB94`）、60 px 深棕标题带、旧金强调色
//! （`#C9A227`）、三个浅米色分区框（LOW / HIGH / 底部控制条），框里一排深色的档位按钮条（选中的一档填旧金）。
//! 框架把旋钮数值画在强调色里，旧金写在米色底上太淡，所以旋钮的 caption 留一个空格把它让开，名字和数值都由
//! [`paint`] 用深棕自己画；档位条也在 [`paint`] 里重画成 26 px 的字。
//!
//! 面板 840×520（420×256 的两倍重排，高度多 8 px 留给预设条）。所有笔按 2 倍图给尺寸：线宽 1 → 2（面板边和
//! 分区边 3），字号 12–16 → 24–32、标题 48——这块画布在卡片里只按约 0.47 倍显示，1 px 的线和 12 px 的字落
//! 下去是半像素 / 6 px，全是锯齿。外观上不套卡片。唯一一张卡片在预设条底下，只用来给 ds-kit 的预设按钮算
//! 命中区；[`paint`] 会把那张深色卡片整个盖回米色，再画自己的深色按钮。

mod dsp;

use std::sync::Arc;

use ds_kit::{Card, Control, Kind, Levels, Mark, Meters, Setting, SmallFx, Sound, Spec, SILENT};
use nih_plug::prelude::*;
use os_ui::kit::lemon;
use os_ui::{Canvas, Color, Font, Rect};

/// 参数下标，顺序与 [`SETTINGS`] / [`dsp::Settings`] 一致。
const LOW_BOOST: usize = 0;
const LOW_ATTEN: usize = 1;
const LOW_FREQ: usize = 2;
const HIGH_BOOST: usize = 3;
const HIGH_ATTEN: usize = 4;
const HIGH_FREQ: usize = 5;
const HIGH_ATTEN_FREQ: usize = 6;
const BANDWIDTH: usize = 7;
const OUTPUT: usize = 8;
const MIX: usize = 9;
const INPUT: usize = 10;
const BYPASS: usize = 11;

/// 十二个设置：五个 0..100 的百分比、三个频点档位（存下标）、一个 Q、一个 0.1 dB 的输出、一个 Mix、
/// 一个输入增益、一个旁通。
const SETTINGS: [Setting; 12] = [
    Setting { id: "low_boost", name: "Low Boost", range: (0, 100), start: 0, magnet: Some(0) },
    Setting { id: "low_atten", name: "Low Atten", range: (0, 100), start: 0, magnet: Some(0) },
    Setting { id: "low_freq", name: "Low Freq", range: (0, 3), start: 2, magnet: None },
    Setting { id: "high_boost", name: "High Boost", range: (0, 100), start: 0, magnet: Some(0) },
    Setting { id: "high_atten", name: "High Atten", range: (0, 100), start: 0, magnet: Some(0) },
    Setting { id: "high_freq", name: "High Freq", range: (0, 6), start: 4, magnet: None },
    Setting { id: "high_atten_freq", name: "High Atten Freq", range: (0, 2), start: 1, magnet: None },
    Setting { id: "bandwidth", name: "Bandwidth", range: (0, 100), start: 15, magnet: None },
    Setting { id: "output", name: "Output", range: (-120, 120), start: 0, magnet: Some(0) },
    Setting { id: "mix", name: "Mix", range: (0, 100), start: 100, magnet: Some(100) },
    Setting { id: "input", name: "Input", range: (-120, 120), start: 0, magnet: Some(0) },
    Setting { id: "bypass", name: "Bypass", range: (0, 1), start: 0, magnet: Some(0) },
];

/// 面板 840×520：420×256 的两倍重排，高度多 8 px 给底部预设条。
const SIZE: (u32, u32) = (840, 520);

/// 标题带的高度：深棕，底下一条旧金细线。
const HEAD_H: f32 = 60.0;

/// 左分区框（LOW FREQUENCY）：16..410 × 72..338。
const LOW_BOX: Rect = Rect::new(16.0, 72.0, 394.0, 266.0);

/// 右分区框（HIGH FREQUENCY）：426..824 × 72..338。
const HIGH_BOX: Rect = Rect::new(426.0, 72.0, 398.0, 266.0);

/// 底部控制条：16..824 × 346..506。
const BOTTOM_BOX: Rect = Rect::new(16.0, 346.0, 808.0, 160.0);

/// 预设条的视觉 / 命中区：16..824 × 474..504（卡片也放在这里，见 [`CARDS`]）。
const PRESET_BOX: Rect = Rect::new(16.0, 474.0, 808.0, 30.0);

/// 十二只控件：八只旋钮 + 三条频点档位 + 一排旁通，一个参数一个。
///
/// 旋钮的 caption 写的是一个空格：框架见 caption 非空就不画数值，于是数值（旧金）让开，
/// 名字与数值由 [`paint`] 用深棕画（米色底上旧金太淡）。空格本身画出来看不见，也不影响命中区。
///
/// 档位条按框架的 18 px 命中区放，实际画出来是 36 px 高的深色按钮（[`paint`] 盖在框架的细条上），
/// 在手机上更好按，字也放大到 26 px（旁通那两格放不下 "BYPASS"，所以写成 "BYP"）。
const CONTROLS: [Control; 12] = [
    Control::Knob { id: "low_boost", cx: 112.0, cy: 176.0, r: 40.0, caption: " ", bipolar: false },
    Control::Knob { id: "low_atten", cx: 314.0, cy: 176.0, r: 40.0, caption: " ", bipolar: false },
    Control::Knob { id: "high_boost", cx: 500.0, cy: 170.0, r: 36.0, caption: " ", bipolar: false },
    Control::Knob { id: "bandwidth", cx: 626.0, cy: 178.0, r: 28.0, caption: " ", bipolar: false },
    Control::Knob { id: "high_atten", cx: 752.0, cy: 170.0, r: 36.0, caption: " ", bipolar: false },
    Control::Knob { id: "input", cx: 104.0, cy: 406.0, r: 30.0, caption: " ", bipolar: true },
    Control::Knob { id: "output", cx: 256.0, cy: 406.0, r: 30.0, caption: " ", bipolar: true },
    Control::Knob { id: "mix", cx: 408.0, cy: 406.0, r: 30.0, caption: " ", bipolar: false },
    Control::Segments { id: "low_freq", x0: 32.0, x1: 394.0, y: 272.0, names: &["20 Hz", "30 Hz", "60 Hz", "100 Hz"] },
    Control::Segments { id: "high_freq", x0: 442.0, x1: 808.0, y: 250.0, names: &["3k", "4k", "5k", "8k", "10k", "12k", "16k"] },
    Control::Segments { id: "high_atten_freq", x0: 560.0, x1: 740.0, y: 302.0, names: &["5k", "10k", "20k"] },
    Control::Segments { id: "bypass", x0: 680.0, x1: 812.0, y: 386.0, names: &["ON", "BYP"] },
];

/// 每只旋钮：参数下标、中心 x、名字、名字的上边缘、数值的上边缘。
///
/// 2 倍字只放得下四五个字，带宽那只写成 `BAND`（"HIGH BOOST" 和 "HIGH ATTEN" 之间只剩 120 px）；
/// 高频那两只要比低频那两只再高 2 px（它们的旋钮在 170，比低频的 176 高）；底部三只的名字上移到 348、
/// 数值上移到 438，正好卡在分区框和旋钮边缘之间。
const KNOBS: [(usize, f32, &str, f32, f32); 8] = [
    (LOW_BOOST, 112.0, "LOW BOOST", 108.0, 222.0),
    (LOW_ATTEN, 314.0, "LOW ATTEN", 108.0, 222.0),
    (HIGH_BOOST, 500.0, "HIGH BOOST", 106.0, 210.0),
    (BANDWIDTH, 626.0, "BAND", 118.0, 210.0),
    (HIGH_ATTEN, 752.0, "HIGH ATTEN", 106.0, 210.0),
    (INPUT, 104.0, "INPUT", 348.0, 438.0),
    (OUTPUT, 256.0, "OUTPUT", 348.0, 438.0),
    (MIX, 408.0, "MIX", 348.0, 438.0),
];

/// 默认的十组预设：名字 + 十二个整数，顺序同 [`SETTINGS`]（结尾是 Output / Mix / Input / Bypass）。
const PRESETS: &[(&str, &[i32])] = &[
    ("Default", &[0, 0, 2, 0, 0, 4, 1, 15, 0, 100, 0, 0]),
    ("Vocal", &[30, 12, 3, 25, 8, 5, 1, 22, 0, 100, 1, 0]),
    ("Bass Punch", &[62, 28, 2, 0, 0, 4, 1, 15, 0, 100, 0, 0]),
    ("Bass Tight", &[38, 54, 2, 12, 0, 3, 1, 18, 0, 100, 0, 0]),
    ("Kick", &[70, 36, 1, 18, 0, 2, 1, 15, 0, 100, 2, 0]),
    ("Guitar", &[12, 8, 3, 36, 6, 5, 2, 28, 0, 100, -1, 0]),
    ("Bus Warm", &[22, 6, 3, 16, 4, 4, 1, 30, 0, 100, 0, 0]),
    ("Air Top", &[0, 0, 3, 55, 0, 6, 2, 15, 0, 100, 0, 0]),
    ("Sheen", &[10, 0, 3, 30, 10, 5, 2, 40, 0, 100, 0, 0]),
    ("Low Cut", &[0, 38, 3, 8, 0, 4, 2, 20, 0, 100, 0, 0]),
];

/// 预设条上的名字；预设按钮的外观由 [`paint`] 画成米色底上的深色按钮。
const PRESET_NAMES: [&str; 10] = [
    "Default",
    "Vocal Warm",
    "Bass Punch",
    "Bass Tight",
    "Kick Drum",
    "Acoustic",
    "Mix Bus Warm",
    "Airy Top",
    "Master Sheen",
    "Low Cut",
];

/// 预设条底下垫一张卡片：ds-kit 的预设按钮只在第一张卡片的顶部排；[`paint`] 会把这张卡整个盖成米色。
const CARDS: [Card; 1] = [Card { x0: PRESET_BOX.x, x1: PRESET_BOX.x + PRESET_BOX.w, y0: PRESET_BOX.y, y1: PRESET_BOX.y + PRESET_BOX.h, heading: "" }];

// ---------------------------------------------------------------------------------------------------------------
// 配色（Pultec 的米色面板 + 旧金丝印）

/// 面板：暖米色的竖向渐变。
const PANEL_TOP: Color = Color::rgb(0xE4D6B4);
const PANEL_BOTTOM: Color = Color::rgb(0xCDBB94);
/// 面板四周与分区框的细边。
const PANEL_EDGE: Color = Color::rgb(0x8C7350);
/// 标题带：深棕。
const HEAD_TOP: Color = Color::rgb(0x4C3B22);
const HEAD_BOTTOM: Color = Color::rgb(0x342817);
/// 分区框：比面板亮一档的米色。
const SECTION_BG: Color = Color::rgb(0xEDE1C2);
const SECTION_LINE: Color = Color::rgb(0xA98F63);
/// 强调色：旧金（旋钮弧线、档位选中；框架的 accent 也是它）。
const GOLD: Color = Color::rgb(0xC9A227);
/// 标题带里的暗金（型号牌、IN / OUT）。
const GOLD_DIM: Color = Color::rgb(0xC0A45E);
/// 米白（标题带上的 PULTEC）。
const CREAM: Color = Color::rgb(0xF3E8CC);
/// 深棕的字：标题、旋钮数值。
const INK: Color = Color::rgb(0x3A2C18);
/// 旋钮名字与丝印小标题。
const SUB_INK: Color = Color::rgb(0x6E5738);
/// 面板上最淡的说明字。
const FAINT: Color = Color::rgb(0x7C6545);
/// 档位条 / 预设按钮的深棕底与边。
const BUTTON_BG: Color = Color::rgb(0x332816);
const BUTTON_EDGE: Color = Color::rgb(0x6B5433);
/// 未选中的档位字（深底上的米色）。
const BUTTON_INK: Color = Color::rgb(0xE9DBB8);

/// 2 倍图的字号：这块画布在卡片里按约 0.47 倍显示，字不翻倍就只剩 6 px，锯齿糊成一片。
const TITLE: Font = Font::condensed(48, 0).bold();
const BADGE: Font = Font::condensed(32, 0).bold();
const SUB: Font = Font::new(26);
const HEAD: Font = Font::condensed(32, 0).bold();
const NAME: Font = Font::new(26).bold();
const VALUE: Font = Font::new(30).bold();
const CELL: Font = Font::new(26).bold();
const NOTE: Font = Font::new(24);
/// 预设按钮的宽度沿用框架的 10 px 字体（只用来对齐命中区：ds-kit 用同一个 10 px 字体排那一排按钮，
/// 字号一变按钮就换行、命中区就和画出来的对不上）。画出来的字是 20 px。
const PRESET_LABEL: Font = Font::new(10).bold();
const PRESET_TEXT: Font = Font::new(20).bold();

pub const SPEC: &Spec = &Spec {
    name: "DS Pultec",
    word: "PULTEC",
    about: "DS Studio's Pultec-style EQ",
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
    mark: Mark { x: 824.0, y: 506.0, anchor: 1.0, stacked: false },
    hint: None,
    labels: &[],
    text,
    parse,
    sound,
    paint: Some(paint),
    backdrop: Some(backdrop),
    accent: Some(GOLD),
    brand: false,
    presets: PRESETS,
    rings: false,
};

/// 面板上第 `k` 个参数的值（`v` 一般够长，缺的当 0）。
fn val(v: &[i32], k: usize) -> i32 {
    match v.get(k) {
        Some(x) => *x,
        None => 0,
    }
}

/// Hz 换成人看的文字：`60Hz`、`10.0kHz`。
fn format_hz(hz: f64) -> String {
    if hz >= 1_000.0 { format!("{:.1}kHz", hz / 1_000.0) } else { format!("{hz:.0}Hz") }
}

/// 存进去的整数和给人看的文字的换算。
fn text(setting: usize, v: i32) -> String {
    match setting {
        LOW_FREQ => format_hz(dsp::low_freq_hz(v)),
        HIGH_FREQ => format_hz(dsp::high_freq_hz(v)),
        HIGH_ATTEN_FREQ => format_hz(dsp::high_atten_freq_hz(v)),
        BANDWIDTH => format!("{:.2}", dsp::bandwidth_q(v)),
        OUTPUT | INPUT => format!("{:.1}dB", v as f32 / 10.0),
        BYPASS => if v == 0 { "ON".into() } else { "BYPASS".into() },
        _ => format!("{v}%"),
    }
}

/// 从字符串里抠出数字和“是不是 kHz”。
fn number(s: &str) -> Option<(f64, bool)> {
    let lower = s.trim().to_ascii_lowercase();
    let mut digits = String::new();
    for ch in lower.chars() {
        if ch.is_ascii_digit() || ch == '.' || ch == '-' || ch == '+' {
            digits.push(ch);
        }
    }
    if digits.is_empty() {
        return None;
    }
    let v: f64 = digits.parse().ok()?;
    if !v.is_finite() {
        return None;
    }
    Some((v, lower.contains('k')))
}

/// 最近的档位下标（频点只认表里的几档）。
fn nearest(hz: f64, freqs: &[f64]) -> i32 {
    let mut best = 0usize;
    let mut best_d = f64::INFINITY;
    for (i, &f) in freqs.iter().enumerate() {
        let d = (f - hz).abs();
        if d < best_d {
            best = i;
            best_d = d;
        }
    }
    best as i32
}

/// `text` 的逆：认 `%`、`Hz`、`kHz`、`dB` 后缀，也认不带单位的纯数字；旁通认 ON / BYPASS。
fn parse(setting: usize, s: &str) -> Option<i32> {
    if setting == BYPASS {
        let lower = s.trim().to_ascii_lowercase();
        return match lower.as_str() {
            "on" | "in" | "yes" | "true" => Some(0),
            "bypass" | "byp" | "off" | "no" | "false" => Some(1),
            _ => number(s).map(|(v, _)| if v != 0.0 { 1 } else { 0 }),
        };
    }
    let (v, kilo) = number(s)?;
    let hz = if kilo { v * 1_000.0 } else { v };
    match setting {
        LOW_FREQ => Some(nearest(hz, &dsp::LOW_HZ)),
        HIGH_FREQ => Some(nearest(hz, &dsp::HIGH_HZ)),
        HIGH_ATTEN_FREQ => Some(nearest(hz, &dsp::HIGH_ATTEN_HZ)),
        BANDWIDTH => {
            // 存的是 0..100 的档，显示的是 Q：先夹进 Q 的范围再折回档。
            let q = v.clamp(dsp::Q_MIN, dsp::Q_MAX);
            let slot = (q - dsp::Q_MIN) / (dsp::Q_MAX - dsp::Q_MIN) * 100.0;
            Some(slot.round().clamp(0.0, 100.0) as i32)
        }
        OUTPUT | INPUT => Some((v * 10.0).round().clamp(-120.0, 120.0) as i32),
        _ => {
            let (lo, hi) = SETTINGS.get(setting)?.range;
            Some((v.round() as i32).clamp(lo, hi))
        }
    }
}

/// 面板底色：米色渐变 + 深棕标题带 + 旧金细线 + 三个分区框 + 底部一条分隔线（线宽都按 2 倍图）。
fn backdrop(c: &mut Canvas, panel: Rect) {
    c.fill_rect_gradient(panel, PANEL_TOP, PANEL_BOTTOM, 0.0);
    // 标题带与它下缘的旧金细线。
    c.fill_rect_gradient(Rect::new(0.0, 0.0, panel.w, HEAD_H), HEAD_TOP, HEAD_BOTTOM, 0.0);
    c.fill_rect(Rect::new(0.0, HEAD_H - 2.0, panel.w, 2.0), GOLD);
    // 面板四周一圈深棕边。
    c.fill_rect(Rect::new(0.0, 0.0, panel.w, 3.0), PANEL_EDGE);
    c.fill_rect(Rect::new(0.0, panel.h - 3.0, panel.w, 3.0), PANEL_EDGE);
    c.fill_rect(Rect::new(0.0, 0.0, 3.0, panel.h), PANEL_EDGE);
    c.fill_rect(Rect::new(panel.w - 3.0, 0.0, 3.0, panel.h), PANEL_EDGE);
    // 三个分区框：低频、高频、底部。
    for b in [LOW_BOX, HIGH_BOX, BOTTOM_BOX] {
        c.fill_rrect(b, 6.0, SECTION_BG);
        c.stroke_rrect(b.inset(1.5), 6.0, 3.0, SECTION_LINE);
    }
}

/// 小号的丝印字（字距稍拉开），左边缘在 `x`、上边缘在 `y`。
fn silk(c: &mut Canvas, x: f32, y: f32, s: &str) {
    lemon::spaced(c, CELL, x, y, SUB_INK, s, 1.2);
}

/// 面板上的说明小字：放不下时先把字压窄，最宽 `max_w`。
fn note(c: &mut Canvas, x: f32, y: f32, max_w: f32, s: &str) {
    let f = c.fit_font(NOTE, s, max_w);
    c.text(f, x, y, FAINT, s);
}

/// 一排深色档位按钮：`x0..x1` 均分，`y` 是框架的命中带，画出来的条上沿高 6 px、下沿低 12 px（36 px 高）。
///
/// 选中格填旧金、写深棕字；其余是深棕底、米色字。框架自己那条 18 px 的细条会被这层盖住。
fn buttons(c: &mut Canvas, x0: f32, x1: f32, y: f32, names: &[&str], chosen: i32) {
    let r = Rect::new(x0, y - 6.0, x1 - x0, 36.0);
    c.fill_rrect(r, 6.0, BUTTON_BG);
    c.stroke_rrect(r.inset(1.0), 6.0, 2.0, BUTTON_EDGE);
    if names.is_empty() {
        return;
    }
    let w = r.w / names.len() as f32;
    for (i, &name) in names.iter().enumerate() {
        let cell = Rect::new(r.x + i as f32 * w, r.y, w, r.h).inset(3.0);
        let on = chosen == i as i32;
        if on {
            c.fill_rrect(cell, 4.0, GOLD);
        }
        let f = c.fit_font(CELL, name, cell.w - 4.0);
        let tw = c.text_width(f, name);
        let lh = c.line_height(f);
        let ink = if on { INK } else { BUTTON_INK };
        c.text(f, (cell.cx() - tw / 2.0).round(), (cell.cy() - lh / 2.0).round(), ink, name);
    }
}

/// 预设条：把 ds-kit 那张深色卡片和它上面的 10 px 按钮整个盖回米色，再按同一组宽度画深色按钮。
///
/// 命中区还是框架在卡片顶部排的那一排（每个按钮的 x / 宽度由同一个 10 px 字体算出来），所以点下去仍然走
/// ds-kit 的预设逻辑，会把整组参数写进去；这里只是把外观换成米色底 + 20 px 深色按钮。
fn presets(c: &mut Canvas, v: &[i32]) {
    let b = PRESET_BOX;
    // 先铺一块方底的米色：卡片是圆角的，只盖圆角条会在四角漏出深色。
    c.fill_rect(Rect::new(b.x - 2.0, b.y - 2.0, b.w + 4.0, b.h + 4.0), SECTION_BG);
    c.fill_rrect(Rect::new(b.x - 1.0, b.y - 1.0, b.w + 2.0, b.h + 2.0), 6.0, SECTION_BG);
    c.stroke_rrect(b.inset(1.5), 6.0, 3.0, SECTION_LINE);
    let left = b.x + 8.0;
    let limit = b.right() - 8.0;
    // 一排按钮底下的深色槽：按钮按框架的宽度排，右边剩下的一点也是深色，不会露出半截米色。
    c.fill_rrect(Rect::new(left, b.y + 6.0, limit - left, b.h - 12.0), 5.0, BUTTON_BG);
    c.stroke_rrect(Rect::new(left, b.y + 6.0, limit - left, b.h - 12.0).inset(1.0), 5.0, 2.0, BUTTON_EDGE);
    let mut x = left;
    let active = active_preset(v);
    for (i, &name) in PRESET_NAMES.iter().enumerate() {
        let w = (c.text_width(PRESET_LABEL, name) + 12.0).round().min(limit - left);
        let r = Rect::new(x, b.y + 2.0, w, b.h - 4.0);
        let on = active == Some(i);
        c.fill_rrect(r, 5.0, if on { GOLD } else { BUTTON_BG });
        c.stroke_rrect(r.inset(1.0), 5.0, 2.0, if on { GOLD } else { BUTTON_EDGE });
        let f = c.fit_font(PRESET_TEXT, name, r.w - 6.0);
        let tw = c.text_width(f, name);
        let lh = c.line_height(f);
        let ink = if on { INK } else { BUTTON_INK };
        c.text(f, (r.cx() - tw / 2.0).round(), (r.cy() - lh / 2.0).round(), ink, name);
        x += w + 4.0;
        if x >= limit {
            break;
        }
    }
}

/// 当前参数和哪一组预设完全一样（同 ds-kit 的点亮规则）。
fn active_preset(v: &[i32]) -> Option<usize> {
    PRESETS.iter().position(|(_, values)| {
        values.len() == SETTINGS.len() && values.iter().enumerate().all(|(k, &x)| val(v, k) == x)
    })
}

/// `Spec::paint`：标题带（字标、IN / OUT 电平）、分区标题、旋钮的名字与数值、档位条与说明字。
fn paint(c: &mut Canvas, _area: Rect, v: &[i32], levels: Levels) {
    // 标题带：DS（旧金）+ PULTEC（米白），中间一块小号型号牌。
    let w = c.text(TITLE, 24.0, 4.0, GOLD, "DS");
    c.text(TITLE, 24.0 + w, 4.0, CREAM, " PULTEC");
    // 型号牌：字距拉开，居中在标题带。
    let badge = lemon::spaced_width(c, BADGE, "EQP-1A", 2.4);
    lemon::spaced(c, BADGE, (420.0 - badge / 2.0).round(), 14.0, GOLD_DIM, "EQP-1A", 2.4);

    // 右上角的 IN / OUT（同参考图的两行小字；静音按 -90 dB）。两行 26 px 的字刚好塞满 60 px 的标题带。
    let input = if levels.input.is_finite() { levels.input.max(SILENT) } else { SILENT };
    let output = if levels.output.is_finite() { levels.output.max(SILENT) } else { SILENT };
    c.text_right(SUB, 816.0, 2.0, GOLD_DIM, &format!("IN  {input:6.1} dB"));
    c.text_right(SUB, 816.0, 31.0, GOLD_DIM, &format!("OUT {output:6.1} dB"));

    // 两个分区的丝印标题，字距拉开、居中。
    for (b, name) in [(LOW_BOX, "LOW FREQUENCY"), (HIGH_BOX, "HIGH FREQUENCY")] {
        let tw = lemon::spaced_width(c, HEAD, name, 1.8);
        lemon::spaced(c, HEAD, (b.cx() - tw / 2.0).round(), 78.0, INK, name, 1.8);
    }

    // 每只旋钮：名字在上、数值在下（都是深棕，见 CONTROLS 里 caption 的说明）。
    for &(k, cx, name, ny, vy) in &KNOBS {
        let nw = c.text_width(NAME, name);
        c.text(NAME, (cx - nw / 2.0).round(), ny, SUB_INK, name);
        let s = text(k, val(v, k));
        let vw = c.text_width(VALUE, &s);
        c.text(VALUE, (cx - vw / 2.0).round(), vy, INK, &s);
    }

    // 档位条：四档低频、七档提升、三档衰减、旁通。2 倍字放不下档位条上的小标题，
    // 所以衰减那排的说明挪到条子左边、旁通那排留在上面，低频 / 提升两排靠分区标题和旋钮名字说话。
    buttons(c, 32.0, 394.0, 272.0, &["20 Hz", "30 Hz", "60 Hz", "100 Hz"], val(v, LOW_FREQ));
    buttons(c, 442.0, 808.0, 250.0, &["3k", "4k", "5k", "8k", "10k", "12k", "16k"], val(v, HIGH_FREQ));
    silk(c, 478.0, 296.0, "ATTEN");
    buttons(c, 560.0, 740.0, 302.0, &["5k", "10k", "20k"], val(v, HIGH_ATTEN_FREQ));

    // 旁通开关：小标题在左上，按钮条在下面。
    silk(c, 680.0, 352.0, "BYPASS");
    buttons(c, 680.0, 812.0, 386.0, &["ON", "BYP"], val(v, BYPASS));

    // 底部预设条：先放一行小标题，再把卡片和框架的按钮整个盖成米色。
    silk(c, 650.0, 440.0, "PRESETS");
    presets(c, v);

    // 左分区底下的一行小注（同参考图的说明字；2 倍字只放得下一行）。
    note(c, 32.0, 306.0, 360.0, "Boost + Atten: dip below, bump at f.");
}

/// 左右声道的峰值，换成 dBFS（静音用 [`SILENT`] 兜底）。
fn peak_db(left: &[f32], right: &[f32]) -> f32 {
    let peak = left.iter().chain(right.iter()).fold(0.0f32, |m, &s| m.max(s.abs()));
    if peak > 0.0 { (20.0 * peak.log10()).max(SILENT) } else { SILENT }
}

struct PultecSound {
    dsp: dsp::Pultec,
    v: [i32; dsp::Settings::N],
    /// 音频线程写电平的通道（`SmallFx::initialize` 交进来）。
    meters: Option<Arc<Meters>>,
}

impl Sound for PultecSound {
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

    fn set_meters(&mut self, meters: Arc<Meters>) {
        self.meters = Some(meters);
    }

    fn process(&mut self, left: &mut [f32], right: &mut [f32]) {
        // 处理前的峰值做输入表、处理后的做输出表（都不分配，只是折一遍）。
        let input_peak = peak_db(left, right);
        self.dsp.process(left, right, dsp::Settings::from_slots(&self.v));
        if let Some(meters) = &self.meters {
            meters.set(0.0, input_peak, peak_db(left, right));
        }
    }
}

fn sound(rate: u32, v: &[i32]) -> Box<dyn Sound> {
    let mut s = PultecSound { dsp: dsp::Pultec::new(rate as f64), v: [0; dsp::Settings::N], meters: None };
    s.set_sample_rate(rate);
    s.v = std::array::from_fn(|i| SETTINGS[i].start);
    s.set(v);
    Box::new(s)
}

pub struct DsPultecKind;

impl Kind for DsPultecKind {
    const SPEC: &'static Spec = SPEC;
    const CLAP_ID: &'static str = "org.openstudio.ds-pultec";
    const CLAP_DESCRIPTION: &'static str = "DS Studio's Pultec-style EQ";
    const CLAP_FEATURES: &'static [ClapFeature] = &[ClapFeature::AudioEffect, ClapFeature::Equalizer];
    const VST3_CLASS_ID: [u8; 16] = *b"DSStudioPultec00";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] = &[Vst3SubCategory::Fx, Vst3SubCategory::Eq];
}

pub type DsPultec = SmallFx<DsPultecKind>;

#[cfg(not(feature = "linked"))]
nih_export_clap!(DsPultec);
#[cfg(not(feature = "linked"))]
nih_export_vst3!(DsPultec);
os_plugkit::linked_clap_entry!(DsPultec);

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f64 = 48_000.0;
    /// 0.5 s；前 0.25 s 是滤波器过渡，量后面 0.25 s。
    const FRAMES: usize = 24_000;
    const SKIP: usize = 12_000;

    fn sine(hz: f64, n: usize) -> Vec<f32> {
        (0..n).map(|i| (std::f64::consts::TAU * hz * i as f64 / RATE).sin() as f32).collect()
    }

    fn rms(x: &[f32]) -> f64 {
        if x.is_empty() {
            return 0.0;
        }
        (x.iter().map(|v| (*v as f64) * (*v as f64)).sum::<f64>() / x.len() as f64).sqrt()
    }

    fn db(x: f64) -> f64 {
        20.0 * x.max(1e-12).log10()
    }

    /// 某个频点上跑一段正弦，返回输出相对输入的 dB。
    fn gain_at(hz: f64, s: dsp::Settings) -> f64 {
        let input = sine(hz, FRAMES);
        let mut left = input.clone();
        let mut right = input.clone();
        let mut eq = dsp::Pultec::new(RATE);
        eq.process(&mut left, &mut right, s);
        db(rms(&left[SKIP..])) - db(rms(&input[SKIP..]))
    }

    /// 60 Hz 正弦跑一遍低频段（默认低频频点 60 Hz），返回输出相对输入的 dB。
    fn low_gain(boost: i32, atten: i32) -> f64 {
        gain_at(60.0, dsp::Settings { low_boost: boost, low_atten: atten, ..dsp::Settings::neutral() })
    }

    /// 所有增益都是 0 时逐样点直通（Mix 100 %、Output 0 dB、Bypass 关）。
    #[test]
    fn all_zero_settings_pass_through() {
        let mut left = sine(1_000.0, 4_800);
        let mut right = left.clone();
        let dry = left.clone();
        let mut eq = dsp::Pultec::new(RATE);
        eq.process(&mut left, &mut right, dsp::Settings::neutral());
        assert_eq!(left, dry);
        assert_eq!(right, dry);
    }

    /// 旁通打开时原样直通，哪怕 EQ 增益拉满。
    #[test]
    fn bypass_passes_the_dry_signal_through() {
        let mut left = sine(60.0, 4_800);
        let mut right = left.clone();
        let dry = left.clone();
        let mut eq = dsp::Pultec::new(RATE);
        let s = dsp::Settings { low_boost: 100, high_boost: 100, bypass: 1, ..dsp::Settings::neutral() };
        eq.process(&mut left, &mut right, s);
        assert_eq!(left, dry);
        assert_eq!(right, dry);
    }

    /// Low Boost 拉满时 60 Hz 处确实有提升（shelf 在转折点约为一半，即 +6 dB）。
    #[test]
    fn low_boost_lifts_sixty_hertz() {
        let gain = low_gain(100, 0);
        assert!(gain > 2.0, "60 Hz 处只提升时量到 {gain:+.2} dB");
        assert!(gain < 10.0, "60 Hz 处的提升不该超过 shelf 的 12 dB：{gain:+.2} dB");
    }

    /// 同频的 Low Atten 和 Low Boost 一起开时，60 Hz 处的提升量小于只开 Low Boost。
    #[test]
    fn boosting_and_cutting_together_lifts_less_than_boosting_alone() {
        let only = low_gain(100, 0);
        let both = low_gain(100, 100);
        assert!(both < only - 3.0, "只提升 {only:+.2} dB，同时衰减 {both:+.2} dB");
    }

    /// Bandwidth 拧窄（Q 变大）后，10 kHz 以下的提升变少、转折点上面反而更翘：带宽确实在动。
    #[test]
    fn bandwidth_narrows_the_high_bump() {
        let wide = dsp::Settings { high_boost: 100, ..dsp::Settings::neutral() };
        let narrow = dsp::Settings { bandwidth: 100, ..wide };
        let (at_wide, at_narrow) = (gain_at(6_000.0, wide), gain_at(6_000.0, narrow));
        assert!(at_narrow < at_wide - 3.0, "6 kHz 处宽 {at_wide:+.2} dB、窄 {at_narrow:+.2} dB");
        // 转折点（10 kHz）本身两边都是增益的一半，不受 Q 影响。
        assert!((gain_at(10_000.0, wide) - gain_at(10_000.0, narrow)).abs() < 0.2);
    }

    /// High Atten 有自己的频点：衰减档压得越低，高频被压得越多。
    #[test]
    fn high_atten_frequency_moves_the_cut() {
        let base = dsp::Settings { high_atten: 100, ..dsp::Settings::neutral() };
        let at_5k = gain_at(12_000.0, dsp::Settings { high_atten_freq: 0, ..base });
        let at_20k = gain_at(12_000.0, dsp::Settings { high_atten_freq: 2, ..base });
        assert!(at_5k < at_20k - 2.0, "12 kHz 处 5k 档 {at_5k:+.2} dB、20k 档 {at_20k:+.2} dB");
    }

    /// Output 在干湿混合之后整体加减：-120（-12 dB）就是 -12 dB。
    #[test]
    fn output_trims_the_whole_output() {
        let gain = gain_at(1_000.0, dsp::Settings { output: -120, ..dsp::Settings::neutral() });
        assert!((gain + 12.0).abs() < 0.2, "输出 -12 dB 时量到 {gain:+.2} dB");
    }

    /// Input 在进入滤波器之前加减：+60（+6 dB）就是 +6 dB。
    #[test]
    fn input_trims_before_the_filters() {
        let gain = gain_at(1_000.0, dsp::Settings { input: 60, ..dsp::Settings::neutral() });
        assert!((gain - 6.0).abs() < 0.2, "输入 +6 dB 时量到 {gain:+.2} dB");
    }

    /// 十二个参数、十二个控件，每个参数一个控件，反过来也成立。
    #[test]
    fn one_control_per_setting() {
        assert_eq!(SPEC.size, (840, 520), "面板要按 2 倍重排成 840×520");
        assert_eq!(DsPultecKind::CLAP_ID, "org.openstudio.ds-pultec", "CLAP id 不能改");
        assert_eq!(SPEC.settings.len(), 12);
        assert!(SPEC.settings.len() <= 20, "参数总数不能超过 20");
        assert_eq!(SPEC.controls.len(), SPEC.settings.len(), "控件数必须等于参数数");
        assert!(SPEC.labels.is_empty(), "旋钮名字由 paint 画");
        for c in SPEC.controls {
            assert!(SPEC.settings.iter().any(|s| s.id == c.id()), "{} 没有对应的参数", c.id());
        }
        for s in SPEC.settings {
            assert!(SPEC.controls.iter().any(|c| c.id() == s.id), "{} 没有对应控件", s.id);
        }
    }

    /// 每个控件（含 3 px 命中区、档位条多画的 6 / 12 px）都落在 840×520 面板里，档位条的每一格也放得下名字。
    #[test]
    fn controls_stay_inside_the_panel() {
        let (pw, ph) = (SPEC.size.0 as f32, SPEC.size.1 as f32);
        for c in SPEC.controls {
            match c {
                Control::Knob { id, cx, cy, r, .. } => {
                    let (left, right) = (*cx - *r - 3.0, *cx + *r + 3.0);
                    let (top, bottom) = (*cy - *r - 3.0, *cy + *r + 3.0);
                    assert!(left >= 4.0 && right <= pw - 4.0, "{id} 的左右出了面板：{left}..{right}");
                    assert!(top >= HEAD_H && bottom <= ph, "{id} 的上下出了面板：{top}..{bottom}");
                }
                Control::Segments { id, x0, x1, y, names } => {
                    assert!(!names.is_empty(), "{id} 一档都没有");
                    assert!(*x0 >= 8.0 && *x1 <= pw - 8.0, "{id} 的左右出了面板");
                    // 命中带 18 px，画出来是 y-6..y+30。
                    assert!(*y >= HEAD_H && *y + 30.0 <= ph - 8.0, "{id} 的上下出了面板");
                    // 每格至少放得下一个名字（26 px 粗体，按每字 12 px 估）。
                    let cell = (x1 - x0) / names.len() as f32;
                    let widest = names.iter().map(|n| n.chars().count()).max().unwrap_or(0) as f32 * 12.0;
                    assert!(cell >= widest, "{id} 的格子放不下名字：{cell} < {widest}");
                }
                _ => panic!("DS Pultec 只该有旋钮和档位两种控件"),
            }
        }
    }

    /// 面板分区与控件尺寸对上参考图：低频两只 r≈40 大旋钮，高频两只大旋钮 + 一只小一号的带宽，
    /// 四 / 七 / 三档频点，底部三只旋钮与旁通，预设条排在底部卡上。
    #[test]
    fn layout_matches_the_reference() {
        let mut knobs: Vec<(&str, f32, f32, f32)> = Vec::new();
        let mut segments: Vec<(&str, usize, f32)> = Vec::new();
        for c in SPEC.controls {
            match c {
                Control::Knob { id, cx, cy, r, .. } => knobs.push((*id, *cx, *cy, *r)),
                Control::Segments { id, names, y, .. } => segments.push((*id, names.len(), *y)),
                _ => {}
            }
        }
        assert_eq!(knobs.len(), 8);
        assert_eq!(segments.len(), 4);
        // 八只旋钮都在 26..40 之间。
        for &(id, _, _, r) in &knobs {
            assert!((26.0..=40.0).contains(&r), "{id} 的半径 {r} 不在 26..40");
        }
        // 上半面板五只 EQ 旋钮：低频 2 只 + 高频 3 只，其中四只是 r>=36 的大旋钮。
        let low: Vec<_> = knobs.iter().filter(|k| k.2 < 250.0).collect();
        assert_eq!(low.len(), 5, "低频 2 只 + 高频 3 只");
        assert_eq!(low.iter().filter(|k| k.3 >= 36.0).count(), 4, "两只低频 + 两只高频大旋钮");
        for &(id, cx, cy, _) in &knobs {
            if cy >= 250.0 {
                continue;
            }
            if id.starts_with("low_") {
                assert!(cx < 410.0, "{id} 不在低频区");
            } else {
                assert!(cx > 426.0, "{id} 不在高频区");
            }
        }
        // 四档低频、七档提升、三档衰减、两档旁通。
        assert!(segments.iter().any(|&(id, n, _)| id == "low_freq" && n == 4));
        assert!(segments.iter().any(|&(id, n, _)| id == "high_freq" && n == 7));
        assert!(segments.iter().any(|&(id, n, _)| id == "high_atten_freq" && n == 3));
        assert!(segments.iter().any(|&(id, n, _)| id == "bypass" && n == 2));
        // 底部三只旋钮与旁通都在下半面板。
        for &(id, _, cy, _) in &knobs {
            if matches!(id, "input" | "output" | "mix") {
                assert!(cy > 350.0, "{id} 不在底部");
            }
        }
        assert!(segments.iter().any(|&(id, _, y)| id == "bypass" && y > 350.0));
        // 预设条在第一张卡上，卡里放得下一行按钮。
        let card = &SPEC.cards[0];
        assert_eq!(card.x0, PRESET_BOX.x);
        assert!(card.y1 - (card.y0 + 8.0) >= 17.0, "预设卡放不下一行按钮");
        assert!(card.y0 >= BOTTOM_BOX.y, "预设卡应在底部框里");
    }

    /// 预设条上的 10 个名字都在范围里，每组预设写全十二个值。
    #[test]
    fn presets_cover_every_setting() {
        assert_eq!(PRESETS.len(), PRESET_NAMES.len());
        assert_eq!(SPEC.presets.len(), 10);
        for (i, (name, values)) in PRESETS.iter().enumerate() {
            assert!(!name.is_empty() && !PRESET_NAMES[i].is_empty(), "预设 {i} 缺名字");
            assert_eq!(values.len(), SETTINGS.len(), "{name} 的值的个数不对");
            for (k, &x) in values.iter().enumerate() {
                let (lo, hi) = SETTINGS[k].range;
                assert!((lo..=hi).contains(&x), "{name} 的 {} 越界：{x}", SETTINGS[k].id);
            }
        }
    }

    /// 新实例的参数正好是 Default 预设，预设条会点亮第一格；随便改一个参数就不再点亮。
    #[test]
    fn the_defaults_light_the_first_preset() {
        let start: Vec<i32> = SETTINGS.iter().map(|s| s.start).collect();
        assert_eq!(active_preset(&start), Some(0));
        let mut changed = start.clone();
        changed[LOW_BOOST] = 1;
        assert_eq!(active_preset(&changed), None);
    }

    /// 界面文字和输入的互相换算：百分比 `40%`、频点 `60Hz` / `10.0kHz`、带宽 `0.71`、输出 `-1.2dB`、
    /// 输入 `0.1dB`、旁通 `ON` / `BYPASS`。
    #[test]
    fn text_and_parse_round_trip() {
        assert_eq!(text(LOW_BOOST, 40), "40%");
        assert_eq!(parse(LOW_BOOST, "40%"), Some(40));
        assert_eq!(text(LOW_FREQ, 2), "60Hz");
        assert_eq!(parse(LOW_FREQ, "60Hz"), Some(2));
        assert_eq!(text(HIGH_FREQ, 4), "10.0kHz");
        assert_eq!(parse(HIGH_FREQ, "10.0kHz"), Some(4));
        assert_eq!(text(HIGH_ATTEN_FREQ, 0), "5.0kHz");
        assert_eq!(parse(HIGH_ATTEN_FREQ, "20k"), Some(2));
        assert_eq!(text(BANDWIDTH, 15), "0.71");
        assert_eq!(parse(BANDWIDTH, "0.71"), Some(15));
        assert_eq!(text(OUTPUT, -12), "-1.2dB");
        assert_eq!(parse(OUTPUT, "-1.2 dB"), Some(-12));
        assert_eq!(text(INPUT, 1), "0.1dB");
        assert_eq!(parse(INPUT, "6.0 dB"), Some(60));
        assert_eq!(parse(MIX, "120%"), Some(100));
        assert_eq!(text(BYPASS, 0), "ON");
        assert_eq!(text(BYPASS, 1), "BYPASS");
        assert_eq!(parse(BYPASS, "bypass"), Some(1));
        assert_eq!(parse(BYPASS, "ON"), Some(0));

        for (k, setting) in SPEC.settings.iter().enumerate() {
            for v in setting.range.0..=setting.range.1 {
                let t = text(k, v);
                let back = parse(k, &t).unwrap_or_else(|| panic!("解析不了 {t}"));
                assert_eq!(text(k, back), t, "{} = {v} 的文字 {t} 往返失败", setting.id);
            }
        }
    }
}
