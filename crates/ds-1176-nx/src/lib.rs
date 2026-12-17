//! DS 1176：用 `ds-kit` 重写的 Universal Audio 1176 风格 FET 压缩器，面板照 EPSM *Choongtai 1176* 的截图重做。
//!
//! 版式照着截图从上往下排：
//!
//! * 顶上一条金属灰标题带：红色电源灯 + 大号「DS 1176」+ 中间一块凹进去的 LCD 提示井 + 右边的「DS STUDIO」；
//! * 标题带下面是一整块深灰拉丝铝面板（第一张卡片），顶上先是一排工厂预设按钮（截图里那排 Default / Vocal
//!   Level / … 的位置，ds-kit 会按卡片宽度自动换行）；
//! * 面板中间是「FET COMPRESSOR」小节（第二张卡片，卡片自己的 heading 就是截图里那行居中的小节标题），小节里从
//!   左到右四只大旋钮 INPUT / ATTACK / RELEASE / OUTPUT：金属圆盘 + 琥珀色弧线，旋钮名下是数值（截图里的
//!   `+0.0 dB` / `50 µs` / `148 ms` 那种写法）；
//! * 旋钮下面左边写 RATIO，右边一排五格分段按钮 4 / 8 / 12 / 20 / ALL（选中的那格用琥珀色填底）；
//! * 小节右边是竖着的 VU 表：深井里从上往下长 GR 条（表头切到 OUT 时改成从下往上长的输出电平条），
//!   表底下是读数，再往下是 GR / OUT 表头切换；
//! * 面板底下一排：BYPASS 与 SIDE CHAIN 两个开关。
//!
//! 参数从 5 个加到 8 个：原来的 input / attack / release / output / ratio 之后追加 meter（表头 GR / OUT）、
//! sidechain（检测器低切）、bypass（整体旁通）。参数 id 与顺序固定（保存状态按顺序读，旧的五个位置不动），
//! 后面三个只影响声音的部分都落在 [`dsp::CompParams`] 里；`meter` 只管画表，不进 DSP。
//!
//! 面板 420×256；尺寸紧的时候先保四只大旋钮和右边的 VU 表。全程中文注释，绘制里没有 `unwrap` / `panic`。
//!
//! spec: 参考图 `Screenshot_2026-12-12-12-17-25-041_com.choongtai.EPM.jpg`（EPSM Choongtai 1176 页面）。

mod dsp;

use std::sync::Arc;

use ds_kit::{Card, Control, Kind, Levels, Mark, Meters, Setting, SmallFx, Sound, Spec, SILENT};
use nih_plug::prelude::*;
use os_ui::kit::lemon::plug;
use os_ui::{Canvas, Color, Font, Rect};

/// 参数下标：顺序固定（保存状态按顺序读），前五个沿用旧的 DS 1176 NX。
const INPUT: usize = 0;
const ATTACK: usize = 1;
const RELEASE: usize = 2;
const OUTPUT: usize = 3;
const RATIO: usize = 4;
const METER: usize = 5;
const SIDECHAIN: usize = 6;
const BYPASS: usize = 7;

/// Ratio 的五档档名，顺序与 `dsp::RATIOS` 一致；最后一档是 1176 的「四个按钮全按下」。
///
/// 按钮上只写数字（截图里就是 `4` `8` `12` `20` `ALL`），提示行里也用它，避免面板上挤成 `4:1`。
const RATIO_NAMES: [&str; 5] = ["4", "8", "12", "20", "ALL"];

/// 表头两档：GR（增益衰减，从上往下长）与 OUT（输出电平，从下往上长）。
const METER_NAMES: [&str; 2] = ["GR", "OUT"];

/// 侧链两档：OFF = 全频检测（原版 1176），HPF = 检测器加 120 Hz 低切。
const SC_NAMES: [&str; 2] = ["OFF", "HPF"];

/// 旁通两档：OFF = 正常处理，ON = 直通。
const BYPASS_NAMES: [&str; 2] = ["OFF", "ON"];

/// 八个参数，顺序同 `Spec::settings`。
///
/// 比例尺：input / output 存 0.1 dB（±240 = ±24.0 dB），attack / release 是 0..100%，
/// ratio 是 0..4 的档位；meter / sidechain / bypass 是 0 / 1 的开关。
///
/// 默认值照截图：4:1、Attack 50 µs、Release 148 ms、输入输出 0 dB（换算成百分比正好是 0 / 25 / 35）。
const SETTINGS: [Setting; 8] = [
    Setting { id: "input", name: "Input", range: (-240, 240), start: 0, magnet: Some(0) },
    Setting { id: "attack", name: "Attack", range: (0, 100), start: 25, magnet: None },
    Setting { id: "release", name: "Release", range: (0, 100), start: 35, magnet: None },
    Setting { id: "output", name: "Output", range: (-240, 240), start: 0, magnet: Some(0) },
    Setting { id: "ratio", name: "Ratio", range: (0, 4), start: 0, magnet: None },
    Setting { id: "meter", name: "Meter", range: (0, 1), start: 0, magnet: None },
    Setting { id: "sidechain", name: "Side Chain", range: (0, 1), start: 0, magnet: None },
    Setting { id: "bypass", name: "Bypass", range: (0, 1), start: 0, magnet: None },
];

/// 面板尺寸：420×256（截图那块窗口比例略宽，这里按任务给的尺寸，纵向多出来的空间给了预设行）。
const SIZE: (u32, u32) = (420, 256);

/// 第一张卡片：整块铝面板，留出顶部 26 px 的标题带和四周 6 px 的机箱边。
const PLATE: Card = Card { x0: 6.0, x1: 414.0, y0: 26.0, y1: 250.0, heading: "" };

/// 第二张卡片：截图里那个「FET COMPRESSOR」小节，heading 就是小节标题（ds-kit 会画成居中的大字距小标题，
/// 两边各带一条细线）。
const SECTION: Card = Card { x0: 14.0, x1: 406.0, y0: 92.0, y1: 214.0, heading: "FET COMPRESSOR" };

const CARDS: [Card; 2] = [PLATE, SECTION];

/// 四只大旋钮 + 五格比率 + 表头切换 + 两个开关，一个参数一个控件。
///
/// 旋钮半径 26（直径 52，是面板上最大的东西，和截图里「先保大旋钮」的要求一致）；横坐标 54 / 140 / 226 / 312，
/// 右边 342..406 那一条留给 VU 表。
const CONTROLS: [Control; 8] = [
    Control::Knob { id: "input", cx: 54.0, cy: 124.0, r: 26.0, caption: "INPUT", bipolar: true },
    Control::Knob { id: "attack", cx: 140.0, cy: 124.0, r: 26.0, caption: "ATTACK", bipolar: false },
    Control::Knob { id: "release", cx: 226.0, cy: 124.0, r: 26.0, caption: "RELEASE", bipolar: false },
    Control::Knob { id: "output", cx: 312.0, cy: 124.0, r: 26.0, caption: "OUTPUT", bipolar: true },
    Control::Segments { id: "ratio", x0: 66.0, x1: 330.0, y: 182.0, names: &RATIO_NAMES },
    Control::Segments { id: "meter", x0: 346.0, x1: 392.0, y: 182.0, names: &METER_NAMES },
    Control::Segments { id: "sidechain", x0: 222.0, x1: 290.0, y: 222.0, names: &SC_NAMES },
    Control::Segments { id: "bypass", x0: 60.0, x1: 124.0, y: 222.0, names: &BYPASS_NAMES },
];

/// 不属于任何控件的说明文字（居中，ds-kit 的 caption 字距）：比率行左边的 RATIO、底排两个开关的名字、
/// 标题带右边与面板右下角的字标。
const LABELS: [(f32, f32, &'static str); 5] = [
    (40.0, 187.0, "RATIO"),
    (34.0, 227.0, "BYPASS"),
    (186.0, 227.0, "SIDE CHAIN"),
    (352.0, 227.0, "SERIES 1176"),
    (370.0, 9.0, "DS STUDIO"),
];

/// 提示井：标题带中间那块凹进去的小屏（旋钮 / 按钮的 hover 提示写在这里）。
const HINT: Rect = Rect::span(98.0, 300.0, 7.0, 23.0);

/// VU 表的井：面板右侧竖着的一条，GR 从上往下长、OUT 从下往上长。
const BAR: Rect = Rect::new(352.0, 98.0, 32.0, 70.0);

/// GR 表的满刻度（dB）：衰减到 30 dB 就画满。
const GR_FULL: f32 = 30.0;

/// OUT 表的底（dBFS）：-60 以下算没信号。
const OUT_FLOOR: f32 = SILENT + 30.0;

/// 输入超过这个电平（dBFS）就把 GR 条画成警示色：已经在顶了，再压也压不出更多。
const HOT_DB: f32 = -6.0;

/// 旋钮数值那一行的顶端（在 ds-kit 画的旋钮名下面）。
const VALUES_Y: f32 = 168.0;

/// 表读数那一行的顶端。
const READING_Y: f32 = 169.0;

/// 数值文字：比旋钮名（8 px）大一号，截图里数值和名字差不多高。
const VALUE: Font = Font::new(9).bold();

/// 大标题的字号：condensed，和截图里那种瘦高的机型名接近。
const TITLE: Font = Font::condensed(16, 0).bold();

/// 面板配色：近黑的机箱 + 略亮的拉丝铝面板 + 琥珀强调色（截图里的金色弧线与选中格）。
const PANEL_TOP: Color = Color::rgb(0x2A2D31);
const PANEL_BOTTOM: Color = Color::rgb(0x111315);
const HEADER_TOP: Color = Color::rgb(0x35393E);
const HEADER_BOTTOM: Color = Color::rgb(0x23262A);
const EDGE_LIGHT: Color = Color::rgb(0x4C535A);
const EDGE_DARK: Color = Color::rgb(0x0A0B0C);
/// 标题带上的拉丝：一道比底亮一点点的白，叠在渐变上就是金属纹。
const BRUSH: Color = Color::rgb(0xffffff).with_alpha(7);
const ACCENT: Color = Color::rgb(0xD8BC5A);
const INK: Color = Color::rgb(0xD6DADE);
const DIM: Color = Color::rgb(0x8B9197);
const WELL_BG: Color = Color::rgb(0x171A1D);
const WELL_LINE: Color = Color::rgb(0x373C42);
/// 表条的钢色：上亮下暗，像一块拉丝铝。
const STEEL_TOP: Color = Color::rgb(0xDADEE2);
const STEEL_BOTTOM: Color = Color::rgb(0x7F868D);
/// 表条快到顶时的警告色（琥珀）与危险色（橙红）。
const WARN_TOP: Color = Color::rgb(0xE7B44C);
const WARN_BOTTOM: Color = Color::rgb(0xB2791F);
const HOT: Color = Color::rgb(0xD2552F);
/// 标题带上的电源灯。
const LED: Color = Color::rgb(0xC33A2E);

/// 七个工厂预设：名字 + 八个整数，顺序同 `SETTINGS`。
///
/// 数值都是手感调出来的粗调：input 推得越多压得越狠，attack 小 = 咬得紧，release 小 = 抽得快，
/// output 补回被压掉的电平，ratio 越大越贴限制。后三个（meter / sidechain / bypass）在预设里一律归位：
/// 表头回 GR、侧链关、旁通关，免得切个预设把表头也切走。
const PRESETS: &[(&str, &[i32])] = &[
    ("Vocal Level", &[60, 40, 45, -40, 1, 0, 0, 0]),
    ("Vocal Punch", &[90, 15, 60, -60, 1, 0, 0, 0]),
    ("Drum Smash", &[140, 0, 25, -80, 3, 0, 0, 0]),
    ("Bass Grip", &[80, 55, 40, -50, 2, 0, 0, 0]),
    ("Guitar Glue", &[45, 70, 65, -30, 0, 0, 0, 0]),
    ("Mix Bus Gentle", &[30, 80, 75, -20, 0, 0, 0, 0]),
    ("All-Buttons Smash", &[150, 0, 10, -100, 4, 0, 0, 0]),
];

pub const SPEC: &Spec = &Spec {
    name: "DS 1176",
    word: "1176 NX",
    about: "DS Studio's FET compressor, rebuilt on ds-kit",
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
    hint: Some(HINT),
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

/// 存进去的整数和给人看的文字的换算。
fn text(setting: usize, v: i32) -> String {
    match setting {
        INPUT | OUTPUT => {
            let db = v as f32 / 10.0;
            // 截图里就是 `+0.0 dB`（带正号和空格），零位也写 +。
            format!("{db:+.1} dB")
        }
        ATTACK => format!("{:.0} µs", dsp::attack_us(v as f64)),
        RELEASE => {
            let ms = dsp::release_ms(v as f64);
            if ms >= 1000.0 { format!("{:.2} s", ms / 1000.0) } else { format!("{:.0} ms", ms) }
        }
        RATIO => RATIO_NAMES.get(v.clamp(0, 4) as usize).copied().unwrap_or("4").to_string(),
        METER => METER_NAMES.get(v.clamp(0, 1) as usize).copied().unwrap_or("GR").to_string(),
        SIDECHAIN => SC_NAMES.get(v.clamp(0, 1) as usize).copied().unwrap_or("OFF").to_string(),
        BYPASS => BYPASS_NAMES.get(v.clamp(0, 1) as usize).copied().unwrap_or("OFF").to_string(),
        _ => format!("{v}"),
    }
}

/// 把「数字 + 单位」拆开；没有单位时单位算空字符串。
fn split_unit(s: &str) -> Option<(f32, &str)> {
    // 先试长单位，再试 "s"，否则 "800us" 会被当成 800 秒。
    for unit in ["dB", "ms", "µs", "us", "%", "s"] {
        if let Some(head) = s.strip_suffix(unit) {
            let v: f32 = head.trim().parse().ok()?;
            return Some((v, unit));
        }
    }
    let v: f32 = s.parse().ok()?;
    Some((v, ""))
}

/// 对数刻度的反函数：把物理值换回 0..100 的百分比。
fn from_log(value: f64, min: f64, max: f64) -> i32 {
    let value = value.clamp(min, max);
    let pct = 100.0 * (value / min).ln() / (max / min).ln();
    (pct.round() as i32).clamp(0, 100)
}

/// 开关档名的逆运算：`names` 里第几个就是几；对不上返回 `None`。
fn switch_value(names: &[&str], t: &str) -> Option<i32> {
    names.iter().position(|n| n.eq_ignore_ascii_case(t)).map(|i| i as i32)
}

/// `text` 的逆：认档名和 dB / ms / µs / s / % 后缀，也认不带单位的纯数字
/// （Attack / Release 的纯数字按百分比算），最后夹回范围。
fn parse(setting: usize, s: &str) -> Option<i32> {
    let t = s.trim();
    match setting {
        RATIO => {
            if let Some(i) = switch_value(&RATIO_NAMES, t) {
                return Some(i);
            }
            // 也认 `4:1` / `12:1` 这种写法（提示行、手打值）：去掉 `:1` 之后还是一档的名字。
            let num = t.strip_suffix(":1").unwrap_or(t).trim();
            if let Some(i) = switch_value(&RATIO_NAMES, num) {
                return Some(i);
            }
            // 最后按档位序号认（0..4），夹回范围。
            let f: f32 = num.parse().ok()?;
            Some((f.round() as i32).clamp(0, 4))
        }
        METER => switch_value(&METER_NAMES, t),
        SIDECHAIN => switch_value(&SC_NAMES, t),
        BYPASS => switch_value(&BYPASS_NAMES, t),
        INPUT | OUTPUT => {
            let (value, unit) = split_unit(t)?;
            if !matches!(unit, "" | "dB") {
                return None;
            }
            Some((value * 10.0).round().clamp(-240.0, 240.0) as i32)
        }
        ATTACK => {
            let (value, unit) = split_unit(t)?;
            if unit.is_empty() || unit == "%" {
                return Some((value.round() as i32).clamp(0, 100));
            }
            let us = match unit {
                "us" | "µs" => value,
                "ms" => value * 1000.0,
                _ => return None,
            };
            Some(from_log(us as f64, dsp::attack_us(0.0), dsp::attack_us(100.0)))
        }
        RELEASE => {
            let (value, unit) = split_unit(t)?;
            if unit.is_empty() || unit == "%" {
                return Some((value.round() as i32).clamp(0, 100));
            }
            let ms = match unit {
                "ms" => value,
                "s" => value * 1000.0,
                _ => return None,
            };
            Some(from_log(ms as f64, dsp::release_ms(0.0), dsp::release_ms(100.0)))
        }
        _ => None,
    }
}

/// 左右声道的峰值，换成 dBFS（静音用 [`SILENT`] 兜底）。
fn peak_db(left: &[f32], right: &[f32]) -> f32 {
    let peak = left.iter().chain(right.iter()).fold(0.0f32, |m, &s| m.max(s.abs()));
    if peak > 0.0 { (20.0 * peak.log10()).max(SILENT) } else { SILENT }
}

struct Comp1176Sound {
    dsp: dsp::Compressor1176,
    v: [i32; 8],
    /// 音频线程写电平的通道（`SmallFx::initialize` 交进来）。
    meters: Option<Arc<Meters>>,
}

impl Sound for Comp1176Sound {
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
        let v = self.v;
        let input_peak = peak_db(left, right);
        // 参数在栈上组装：`process` 里不分配内存。
        let p = dsp::CompParams {
            input_db: v[INPUT] as f64 / 10.0, // 存 0.1 dB，换成 dB
            output_db: v[OUTPUT] as f64 / 10.0,
            ratio: v[RATIO],     // 0..4，DSP 里查五档
            attack_pct: v[ATTACK] as f64,   // 0..100 %
            release_pct: v[RELEASE] as f64, // 0..100 %
            sidechain: v[SIDECHAIN] != 0,
            bypass: v[BYPASS] != 0,
        };
        self.dsp.process(left, right, &p);
        if let Some(meters) = &self.meters {
            meters.set(self.dsp.last_gain_reduction_db() as f32, input_peak, peak_db(left, right));
        }
    }
}

fn sound(rate: u32, v: &[i32]) -> Box<dyn Sound> {
    let mut s = Comp1176Sound { dsp: dsp::Compressor1176::default(), v: [0; 8], meters: None };
    s.set_sample_rate(rate);
    s.v = std::array::from_fn(|i| SETTINGS[i].start);
    s.set(v);
    Box::new(s)
}

/// `Spec::backdrop`：整个面板的底——机箱的深灰竖向渐变 + 顶部一条拉丝铝标题带 + 电源灯。
///
/// 卡片（铝面板、FET COMPRESSOR 小节）压在它上面，所以这里只管面板外面那圈和标题带。
fn backdrop(c: &mut Canvas, panel: Rect) {
    c.fill_rect_gradient(panel, PANEL_TOP, PANEL_BOTTOM, 0.0);

    // 机箱的倒角：上面一道亮边，下面一道暗边。
    c.fill_rect(Rect::new(0.0, 0.0, panel.w, 1.0), EDGE_LIGHT);
    c.fill_rect(Rect::new(0.0, panel.h - 1.0, panel.w, 1.0), EDGE_DARK);

    // 标题带：比面板亮一点的金属灰，每 3 px 一道极淡的横扫线当拉丝，底下一条暗缝。
    c.fill_rect_gradient(Rect::new(0.0, 1.0, panel.w, 24.0), HEADER_TOP, HEADER_BOTTOM, 0.0);
    let mut y = 3.0;
    while y < 24.0 {
        c.fill_rect(Rect::new(0.0, y, panel.w, 1.0), BRUSH);
        y += 3.0;
    }
    c.fill_rect(Rect::new(0.0, 25.0, panel.w, 1.0), EDGE_DARK);
    c.fill_rect(Rect::new(0.0, 26.0, panel.w, 1.0), EDGE_LIGHT.with_alpha(70));

    // 左边一道琥珀竖条 + 红色电源灯（截图里标题带左边那颗红点）。
    c.fill_rect(Rect::new(0.0, 1.0, 2.0, 24.0), ACCENT.with_alpha(190));
    c.fill_circle(16.0, 13.0, 6.0, LED.with_alpha(38));
    c.fill_circle(16.0, 13.0, 3.0, LED);
    c.fill_circle(15.0, 12.0, 1.0, Color::rgb(0xE8735F));
}

/// `Spec::paint`：标题、四只旋钮的数值、右边的 VU 表。
///
/// `_area` 是 ds-kit 给的绘制区域（没有 `display` 时就是整个面板），这里位置全按面板坐标写死，
/// 所以用不上它。`levels` 是 `Shared::meters` 里的实时电平快照（ds-kit 的 [`Levels`]）；这个单段压缩器
/// 用 `gr` / `input` / `output` 三个。
///
/// 注意画序：`paint` 在卡片、控件之后，所以这里画的东西都会压在旋钮上面——只画在控件让开的位置上
/// （数值在旋钮名下面，表在右边那一列，标题在标题带里）。
fn paint(c: &mut Canvas, _area: Rect, v: &[i32], levels: Levels) {
    // 标题：大号「DS 1176」。
    c.text(TITLE, 28.0, 3.0, INK, "DS 1176");

    // 旋钮数值：四栏各 68 px，居中对齐在旋钮名下；右边让开 VU 表。
    let lh = c.line_height(VALUE);
    for (cx, k) in [(54.0f32, INPUT), (140.0, ATTACK), (226.0, RELEASE), (312.0, OUTPUT)] {
        let s = text(k, v.get(k).copied().unwrap_or(SETTINGS[k].start));
        c.text_center(VALUE, Rect::new(cx - 34.0, VALUES_Y, 68.0, lh), DIM, &s);
    }

    // 表头：0 = GR，1 = OUT。
    let mode = v.get(METER).copied().unwrap_or(0);
    vu(c, levels, mode);
}

/// 右边那条竖表：深井 + 刻度 + 会长的条 + 读数。
///
/// * `mode == 0`（GR）：条从井顶往下长，满刻度 [`GR_FULL`] dB；输入已经太热就换成琥珀色；
/// * `mode == 1`（OUT）：条从井底往上长，满刻度 0 dBFS，-6 dBFS 以上转琥珀、-1 dBFS 以上转橙红。
fn vu(c: &mut Canvas, levels: Levels, mode: i32) {
    let m = BAR;

    // 井：深色内嵌 + 一像素亮边（截图里 GR 表就是一个空着的深色圆角框）。
    c.fill_rrect(m, 3.0, WELL_BG);
    c.stroke_rrect(m.inset(0.5), 3.0, 1.0, WELL_LINE);

    // 刻度：井左边露三像素的小横线，六等分（GR 每 5 dB 一根）。
    for i in 0..=6 {
        let y = (m.y + m.h * i as f32 / 6.0).round();
        c.fill_rect(Rect::new(m.x - 4.0, y, 3.0, 1.0), plug::TICK.with_alpha(110));
    }

    let gr = if levels.gr.is_finite() { levels.gr.clamp(0.0, GR_FULL) } else { 0.0 };
    let out = if levels.output.is_finite() { levels.output.clamp(SILENT, 0.0) } else { SILENT };
    let hot = levels.input.is_finite() && levels.input > HOT_DB;

    // 条的长度与配色。
    let (frac, top, bottom) = if mode == 0 {
        let f = (gr / GR_FULL).clamp(0.0, 1.0);
        if hot { (f, WARN_TOP, WARN_BOTTOM) } else { (f, STEEL_TOP, STEEL_BOTTOM) }
    } else {
        let f = ((out - OUT_FLOOR) / -OUT_FLOOR).clamp(0.0, 1.0);
        let (t, b) = if out > -1.0 {
            (HOT, HOT)
        } else if out > HOT_DB {
            (WARN_TOP, WARN_BOTTOM)
        } else {
            (STEEL_TOP, STEEL_BOTTOM)
        };
        (f, t, b)
    };
    if frac > 0.0 {
        // 留 2 px 的边，条不会盖住井的亮边。
        let h = (m.h * frac).max(2.0).min(m.h - 4.0);
        let r = if mode == 0 {
            Rect::new(m.x + 2.0, m.y + 2.0, m.w - 4.0, h)
        } else {
            Rect::new(m.x + 2.0, m.bottom() - 2.0 - h, m.w - 4.0, h)
        };
        c.fill_rect_gradient(r, top, bottom, 2.0);
    }

    // 读数：GR 写成负的衰减量，静音时写 -90.0 dB。
    let lh = c.line_height(VALUE);
    let s = if mode == 0 {
        if gr >= 0.05 { format!("-{gr:.1} dB") } else { "0.0 dB".to_string() }
    } else if out > SILENT + 0.5 {
        format!("{out:.1} dB")
    } else {
        format!("{:.1} dB", SILENT)
    };
    c.text_center(VALUE, Rect::new(336.0, READING_Y, 64.0, lh), INK, &s);
}

pub struct Ds1176NxKind;

impl Kind for Ds1176NxKind {
    const SPEC: &'static Spec = SPEC;
    const CLAP_ID: &'static str = "org.openstudio.ds-1176-nx";
    const CLAP_DESCRIPTION: &'static str = "DS Studio's FET compressor, rebuilt on ds-kit";
    const CLAP_FEATURES: &'static [ClapFeature] = &[ClapFeature::AudioEffect, ClapFeature::Compressor];
    const VST3_CLASS_ID: [u8; 16] = *b"DSStudio1176NX00";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] = &[Vst3SubCategory::Fx, Vst3SubCategory::Dynamics];
}

pub type Ds1176Nx = SmallFx<Ds1176NxKind>;

#[cfg(not(feature = "linked"))]
nih_export_clap!(Ds1176Nx);
#[cfg(not(feature = "linked"))]
nih_export_vst3!(Ds1176Nx);
// 编进宿主里时用它（`linked`），和别的 ds 插件一样。
os_plugkit::linked_clap_entry!(Ds1176Nx);

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "editor")]
    fn logic() -> ds_kit::editor::Logic {
        use ds_kit::params::FxParams;
        use ds_kit::Shared;
        let mut l = ds_kit::editor::Logic::new(SPEC, Arc::new(FxParams::new(SPEC)), Arc::new(Shared::default()), None);
        paint_editor(&mut l);
        l
    }

    #[cfg(feature = "editor")]
    fn paint_editor(l: &mut ds_kit::editor::Logic) {
        let mut c = Canvas::new(SPEC.size.0, SPEC.size.1, 1.0).unwrap();
        l.paint(&mut c, &os_plugkit::palette());
    }

    /// 面板 420×256；八个参数、八个控件、每个参数都有控件；开关的档名个数和范围对得上。
    #[test]
    fn every_setting_has_one_control_on_a_420_by_256_panel() {
        assert_eq!(SPEC.size, (420, 256));
        assert_eq!(SPEC.settings.len(), 8);
        assert_eq!(SPEC.controls.len(), SPEC.settings.len(), "控件数必须等于参数数");

        for (k, setting) in SETTINGS.iter().enumerate() {
            let (lo, hi) = setting.range;
            assert!(lo <= setting.start && setting.start <= hi, "{} 的默认值出了范围", setting.id);
            assert_eq!(SPEC.index(setting.id), Some(k), "{} 的顺序不对", setting.id);
            assert_eq!(SPEC.controls.iter().filter(|c| c.id() == setting.id).count(), 1, "{} 没有唯一的控件", setting.id);
        }

        // 五个旋钮 / 分段控件的档名个数要正好盖住范围。
        for control in SPEC.controls {
            if let Control::Segments { id, x0, x1, y, names } = control {
                let k = SPEC.index(id).expect("分段控件必须有参数");
                let (lo, hi) = SETTINGS[k].range;
                assert_eq!(names.len() as i32, hi - lo + 1, "{id} 的档名个数和范围对不上");
                assert!(*x0 >= PLATE.x0 + 4.0 && *x1 <= PLATE.x1 - 4.0, "{id} 横向出了铝面板");
                assert!(*y >= PLATE.y0 && *y + 18.0 <= PLATE.y1, "{id} 纵向出了铝面板");
            }
        }
    }

    /// 四只大旋钮都在「FET COMPRESSOR」小节里，半径一样大（面板上最大的东西）。
    #[test]
    fn the_four_big_knobs_sit_inside_the_compressor_section() {
        let mut count = 0;
        for control in SPEC.controls {
            if let Control::Knob { id, cx, cy, r, .. } = control {
                count += 1;
                assert_eq!(*r, 26.0, "{id} 的半径和别的大旋钮不一样");
                assert!(*cx - *r >= SECTION.x0 && *cx + *r <= SECTION.x1, "{id} 横向出了小节");
                assert!(*cy - *r >= SECTION.y0 && *cy + *r <= SECTION.y1, "{id} 纵向出了小节");
            }
        }
        assert_eq!(count, 4, "截图里正好四只大旋钮");
        assert_eq!(RATIO_NAMES, ["4", "8", "12", "20", "ALL"]);
    }

    /// 预设：七个、每个八值、全在范围内，名字不重复。
    #[test]
    fn the_presets_are_complete_and_in_range() {
        assert_eq!(SPEC.presets.len(), 7);
        let names: Vec<&str> = SPEC.presets.iter().map(|(n, _)| *n).collect();
        assert_eq!(
            names,
            ["Vocal Level", "Vocal Punch", "Drum Smash", "Bass Grip", "Guitar Glue", "Mix Bus Gentle", "All-Buttons Smash"]
        );
        for (name, values) in SPEC.presets {
            assert_eq!(values.len(), SPEC.settings.len(), "{name} 的值个数不对");
            for (k, &v) in values.iter().enumerate() {
                let (lo, hi) = SPEC.settings[k].range;
                assert!((lo..=hi).contains(&v), "{name}: {} = {v}", SPEC.settings[k].id);
            }
        }
    }

    /// 点预设按钮：八个设置都变成预设里的值，提示行说清点的是哪个。
    #[cfg(feature = "editor")]
    #[test]
    fn preset_buttons_apply_their_values() {
        use ds_kit::editor::{Act, Btn, Mods};
        use ds_kit::view::Target;
        let mut l = logic();
        let h = l.hits.iter().find(|h| h.t == Target::Preset(2)).expect("Drum Smash 的按钮").r;
        let acts = l.down(h.cx(), h.cy(), Btn::Left, Mods::default(), false);
        assert!(acts.contains(&Act::Repaint));
        for (k, &want) in PRESETS[2].1.iter().enumerate() {
            assert_eq!(l.params.v(k), want, "{}", SETTINGS[k].id);
        }
        assert_eq!(l.hint, "Preset: Drum Smash");
    }

    /// 所有命中区都在面板里、彼此不重叠，也不压到 VU 表（表只画不点）。
    #[cfg(feature = "editor")]
    #[test]
    fn the_hit_regions_do_not_overlap() {
        let l = logic();
        let (w, h) = (SPEC.size.0 as f32, SPEC.size.1 as f32);
        for (i, a) in l.hits.iter().enumerate() {
            assert!(a.r.x >= 0.0 && a.r.y >= 0.0 && a.r.right() <= w && a.r.bottom() <= h, "{:?} 出了面板", a.t);
            for b in &l.hits[i + 1..] {
                let apart = a.r.right() <= b.r.x || b.r.right() <= a.r.x || a.r.bottom() <= b.r.y || b.r.bottom() <= a.r.y;
                assert!(apart, "{:?} 和 {:?} 重叠", a.t, b.t);
            }
            if a.t != ds_kit::view::Target::Logo {
                let clear = a.r.right() <= BAR.x || a.r.x >= BAR.right() || a.r.bottom() <= BAR.y || a.r.y >= BAR.bottom();
                assert!(clear, "{:?} 压到 VU 表", a.t);
            }
        }
    }

    /// 每个参数的上下限和默认值，显示成文字后都能解析回原值。
    #[test]
    fn values_round_trip_through_text() {
        for setting in 0..SETTINGS.len() {
            let (lo, hi) = SETTINGS[setting].range;
            for v in [lo, SETTINGS[setting].start, hi] {
                let shown = text(setting, v);
                let back = parse(setting, &shown);
                assert_eq!(back, Some(v), "参数 {setting} 的值 {v} 显示为 {shown} 后解析不回来");
            }
        }
        // 档名与文字一一对应；`4:1` 这种写法也认。
        for (i, name) in RATIO_NAMES.iter().enumerate() {
            assert_eq!(text(RATIO, i as i32), *name);
            assert_eq!(parse(RATIO, name), Some(i as i32));
            if *name != "ALL" {
                assert_eq!(parse(RATIO, &format!("{name}:1")), Some(i as i32));
            }
        }
        assert_eq!(parse(METER, "out"), Some(1));
        assert_eq!(parse(SIDECHAIN, "HPF"), Some(1));
        assert_eq!(parse(BYPASS, "on"), Some(1));
    }

    /// 画一帧，返回 `(测试读某一个像素的闭包, 尺寸)` 用的像素表。
    fn frame(v: &[i32], levels: Levels) -> Vec<u32> {
        let mut c = Canvas::new(SPEC.size.0, SPEC.size.1, 1.0).unwrap();
        c.begin_frame(None);
        c.clear(plug::BG);
        paint(&mut c, Rect::new(0.0, 0.0, SIZE.0 as f32, SIZE.1 as f32), v, levels);
        let mut px = vec![0u32; (SIZE.0 * SIZE.1) as usize];
        c.copy_to_xrgb(&mut px);
        px
    }

    /// 取像素的 RGB。
    fn at(px: &[u32], x: f32, y: f32) -> u32 {
        px[y as usize * SIZE.0 as usize + x as usize] & 0xff_ffff
    }

    /// 把配色换成像素表里的写法。
    fn rgb(c: Color) -> u32 {
        (c.r as u32) << 16 | (c.g as u32) << 8 | c.b as u32
    }

    /// GR 表：条从井顶往下长，15 dB 正好到一半；下半截仍是井的颜色；没压时整条都是井。
    #[test]
    fn the_gr_bar_grows_down_from_the_top() {
        let v: Vec<i32> = SPEC.start();
        let mid = BAR.cx();
        let px = frame(&v, Levels { gr: 15.0, input: -12.0, output: -12.0, ..Levels::default() });
        assert_ne!(at(&px, mid, BAR.y + 10.0), rgb(WELL_BG), "上半截应该是亮的");
        assert_eq!(at(&px, mid, BAR.bottom() - 10.0), rgb(WELL_BG), "下半截应该还是井");

        let px = frame(&v, Levels::silent());
        assert_eq!(at(&px, mid, BAR.y + 10.0), rgb(WELL_BG), "没压的时候不该有条");
    }

    /// OUT 表：条从井底往上长，-12 dBFS 是满刻度的 80%；静音时还是井。
    #[test]
    fn the_out_meter_grows_up_from_the_bottom() {
        let mut v: Vec<i32> = SPEC.start();
        v[METER] = 1;
        let mid = BAR.cx();
        let px = frame(&v, Levels { gr: 0.0, input: -12.0, output: -12.0, ..Levels::default() });
        assert_ne!(at(&px, mid, BAR.bottom() - 10.0), rgb(WELL_BG), "下半截应该是亮的");
        assert_eq!(at(&px, mid, BAR.y + 10.0), rgb(WELL_BG), "顶上 20% 应该还是井");

        let px = frame(&v, Levels::silent());
        assert_eq!(at(&px, mid, BAR.bottom() - 10.0), rgb(WELL_BG), "静音时不该有条");
    }

    /// 输入 / 输出的峰值换成 dBFS：静音是底，满幅是 0 dB。
    #[test]
    fn peaks_are_reported_in_dbfs() {
        let silent = [0.0f32; 4];
        assert_eq!(peak_db(&silent, &silent), SILENT);
        let full = [1.0f32, -1.0, 0.5, -0.25];
        assert_eq!(peak_db(&full, &silent), 0.0);
        let half = [0.5f32; 4];
        assert!((peak_db(&half, &silent) + 6.0206).abs() < 0.01);
    }
}
