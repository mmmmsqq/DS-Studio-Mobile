//! DS Convolver：DS Studio Mobile 的卷积混响。DSP 内联在本 crate 的 [`dsp`]，不碰 `crates/ds-dsp`。
//!
//! **IR 是程序生成的，不是采样文件。** ROOM / HALL / PLATE / SPRING 四条脉冲响应都在 `set_sample_rate`
//! 里用确定性 LCG 现算：噪声、指数衰减、低通 / 差分整形，再按面板上的手感参数（Start / Length / Stretch /
//! Fade In / Fade Out / Tighten / Reverse）整形、归一化；没有 .wav、不读磁盘，工程换台机器打开还是同一个
//! 房间。左右两条的抽头值做了 ±7% 的微调（同形状、不同细节），所以是立体声。
//!
//! CPU 的取舍写在 [`dsp`] 顶上：直接时域卷积，每条 IR 最长 1024 抽头，1024 × 2 × 48 kHz ≈ 98M 次乘加，
//! 单核跑得动，比 FFT 分块卷积笨但短、零延迟、还能按 Length 把有效抽头截短。
//!
//! **外观照参考截图里的原版 Convolver 页面（Gridline port，Choongtai 版）复刻**：石板灰蓝面板 + 黄绿强调色
//! （`#A6D05C`），从上到下是——
//! 1. 标题带（0..26）：左边红色指示灯 + 三推子图标 + 插件名，右边预设名 + 全屏括号 + 汉堡菜单；
//! 2. 信息带（26..50）：绿字 `Convolver` 与 `SYNTHETIC IR · GPL-3.0`、IR 四档分段按钮、`FWD / REV` 两档、
//!    常亮的 `NORMALIZE` 指示、IN / OUT 电平表；
//! 3. 视角页签（50..62）：`IMPULSE`（点亮）/ `EQUALIZER`，右对齐；
//! 4. 主井（63..127）：井头写 `REVERB – CONCERT SPACE` 与标称长度 / 抽头数，井里上半是镜像的 IR 波形
//!    （衰减包络 + 确定性噪声，Length 之后压暗、Start 处画一道竖线），下半是低切 / 高切叠出来的频率曲线；
//! 5. 脉冲面板（131..187）：START / LENGTH / STRETCH / FADE IN / FADE OUT / TIGHTEN 六个小旋钮；
//! 6. 第二排（189..249）：左边小面板 LOW CUT / HI CUT，右边大面板 PRE-DELAY / IN WIDTH / WIDTH / DRY / WET
//!    （图中最大的那排旋钮，半径也最大）；
//! 7. 页脚（249..256）：`15 PARAMETERS · 4 SYNTHETIC IRS · NO FILES`。
//!
//! 旋钮名字用框架的 caption 画在旋钮上方，数值由框架用强调色画在旋钮下方（和 ds-echo / ds-drive 一样）。
//!
//! 参数 id / 顺序：IR、Reverse、Start、Length、Stretch、Fade In、Fade Out、Tighten、Pre-Delay、Low Cut、
//! Hi Cut、Width、In Width、Dry、Wet（保存状态按顺序读）。

mod dsp;

use ds_kit::{Control, Kind, Levels, Mark, Setting, SmallFx, Sound, Spec};
use nih_plug::prelude::*;
use os_ui::{Canvas, Color, Font, Rect};
use std::sync::Arc;

/// 参数下标：顺序固定（保存状态按顺序读）。
const IR: usize = 0;
const REVERSE: usize = 1;
const START: usize = 2;
const LENGTH: usize = 3;
const STRETCH: usize = 4;
const FADE_IN: usize = 5;
const FADE_OUT: usize = 6;
const TIGHTEN: usize = 7;
const PREDELAY: usize = 8;
const LOWCUT: usize = 9;
const HICUT: usize = 10;
const WIDTH: usize = 11;
const IN_WIDTH: usize = 12;
const DRY: usize = 13;
const WET: usize = 14;

/// 参数个数（控件数与它相同；`SETTINGS` / `CONTROLS` 的数组长度写成字面量，方便仓库里的版式检查脚本）。
const PARAM_COUNT: usize = 15;

/// IR 的四档名字：0 = ROOM、1 = HALL、2 = PLATE、3 = SPRING（DSP 里的顺序一样）。
const IR_NAMES: [&str; 4] = ["ROOM", "HALL", "PLATE", "SPRING"];

/// 标题带右侧显示的 IR 名字（原版那里放预设名，这里放当前 IR）。
const IR_TITLES: [&str; 4] = ["Room", "Hall", "Plate", "Spring"];

/// 井头那行 `Reverb – …` 的房间名（照原版写法）。
const IR_SPACES: [&str; 4] = ["Small room", "Concert space", "Bright plate", "Spring tank"];

/// Reverse 的两档。
const REVERSE_NAMES: [&str; 2] = ["FWD", "REV"];

/// 十五个设置：IR 种类（0..3）、反向（0..1）、IR 起点（%）、IR 长度（%）、衰减缩放（%）、淡入 / 淡出（%）、
/// 收紧（%）、预延迟（毫秒）、低切（Hz）、高切（0.1 kHz，10 = 1 kHz / 200 = 20 kHz）、立体声宽度（%）、
/// 输入宽度（%）、干声（%）、湿声（%）。
const SETTINGS: [Setting; 15] = [
    Setting { id: "ir", name: "IR", range: (0, 3), start: 1, magnet: None },
    Setting { id: "reverse", name: "Reverse", range: (0, 1), start: 0, magnet: None },
    Setting { id: "start", name: "Start", range: (0, 50), start: 0, magnet: Some(0) },
    Setting { id: "length", name: "Length", range: (0, 100), start: 100, magnet: None },
    Setting { id: "stretch", name: "Stretch", range: (50, 150), start: 100, magnet: Some(100) },
    Setting { id: "fadein", name: "Fade In", range: (0, 50), start: 4, magnet: Some(0) },
    Setting { id: "fadeout", name: "Fade Out", range: (0, 50), start: 0, magnet: Some(0) },
    Setting { id: "tighten", name: "Tighten", range: (0, 100), start: 35, magnet: Some(0) },
    Setting { id: "predelay", name: "Pre-Delay", range: (0, 200), start: 20, magnet: Some(0) },
    Setting { id: "lowcut", name: "Low Cut", range: (20, 1000), start: 20, magnet: None },
    Setting { id: "hicut", name: "Hi Cut", range: (10, 200), start: 200, magnet: None },
    Setting { id: "width", name: "Width", range: (0, 100), start: 100, magnet: Some(100) },
    Setting { id: "in_width", name: "In Width", range: (0, 100), start: 100, magnet: Some(100) },
    Setting { id: "dry", name: "Dry", range: (0, 100), start: 100, magnet: Some(100) },
    Setting { id: "wet", name: "Wet", range: (0, 100), start: 35, magnet: Some(0) },
];

/// 面板 420×256。整块自绘（见 [`backdrop`] / [`paint`]），不套卡片。
const SIZE: (u32, u32) = (420, 256);

/// 标题带高度（0..26）。
const HEAD_H: f32 = 26.0;
/// 信息带（26..50）：绿字标题、IR 分段按钮、FWD/REV、NORMALIZE、IN / OUT 表。
const BAND_TOP: f32 = 26.0;
const BAND_BOT: f32 = 50.0;
/// 视角页签（50..62）：IMPULSE / EQUALIZER。
const TAB_Y: f32 = 50.0;
const TAB_H: f32 = 12.0;
/// 主井（63..127）。
const WELL: Rect = Rect::new(10.0, 63.0, 400.0, 64.0);
/// 脉冲面板（131..187）与第二排的两个面板（189..249）。
const ROW_A: Rect = Rect::new(6.0, 131.0, 408.0, 56.0);
const ROW_EQ: Rect = Rect::new(6.0, 189.0, 124.0, 60.0);
const ROW_MAIN: Rect = Rect::new(134.0, 189.0, 280.0, 60.0);

/// 第一排六个小旋钮：cy 155、r 9；名字在 136，数值由框架画在 170。
const A_Y: f32 = 155.0;
const A_R: f32 = 9.0;
const A_X: [f32; 6] = [42.0, 109.0, 176.0, 243.0, 310.0, 377.0];

/// 第二排：左边 LOW CUT / HI CUT（r 13），右边图中最大的那排五个（r 13）。
const B_Y: f32 = 213.0;
const B_R: f32 = 13.0;
const EQ_X: [f32; 2] = [36.0, 100.0];
const M_X: [f32; 5] = [158.0, 217.0, 276.0, 335.0, 394.0];

/// 十五个控件：两条分段按钮 + 十三个旋钮，一个参数正好一个控件。
const CONTROLS: [Control; 15] = [
    Control::Segments { id: "ir", x0: 96.0, x1: 244.0, y: 28.0, names: &IR_NAMES },
    Control::Segments { id: "reverse", x0: 248.0, x1: 300.0, y: 28.0, names: &REVERSE_NAMES },
    Control::Knob { id: "start", cx: A_X[0], cy: A_Y, r: A_R, caption: "", bipolar: false },
    Control::Knob { id: "length", cx: A_X[1], cy: A_Y, r: A_R, caption: "", bipolar: false },
    Control::Knob { id: "stretch", cx: A_X[2], cy: A_Y, r: A_R, caption: "", bipolar: true },
    Control::Knob { id: "fadein", cx: A_X[3], cy: A_Y, r: A_R, caption: "", bipolar: false },
    Control::Knob { id: "fadeout", cx: A_X[4], cy: A_Y, r: A_R, caption: "", bipolar: false },
    Control::Knob { id: "tighten", cx: A_X[5], cy: A_Y, r: A_R, caption: "", bipolar: false },
    Control::Knob { id: "lowcut", cx: EQ_X[0], cy: B_Y, r: B_R, caption: "", bipolar: false },
    Control::Knob { id: "hicut", cx: EQ_X[1], cy: B_Y, r: B_R, caption: "", bipolar: false },
    Control::Knob { id: "predelay", cx: M_X[0], cy: B_Y, r: B_R, caption: "", bipolar: false },
    Control::Knob { id: "in_width", cx: M_X[1], cy: B_Y, r: B_R, caption: "", bipolar: false },
    Control::Knob { id: "width", cx: M_X[2], cy: B_Y, r: B_R, caption: "", bipolar: false },
    Control::Knob { id: "dry", cx: M_X[3], cy: B_Y, r: B_R, caption: "", bipolar: false },
    Control::Knob { id: "wet", cx: M_X[4], cy: B_Y, r: B_R, caption: "", bipolar: false },
];

/// 旋钮名字（caption 留空，好让框架把数值画在旋钮下面）：名字都在自己旋钮的正上方。
const LABELS: [(f32, f32, &'static str); 13] = [
    (A_X[0], 136.0, "START"),
    (A_X[1], 136.0, "LENGTH"),
    (A_X[2], 136.0, "STRETCH"),
    (A_X[3], 136.0, "FADE IN"),
    (A_X[4], 136.0, "FADE OUT"),
    (A_X[5], 136.0, "TIGHTEN"),
    (EQ_X[0], 190.0, "LOW CUT"),
    (EQ_X[1], 190.0, "HI CUT"),
    (M_X[0], 190.0, "PRE-DELAY"),
    (M_X[1], 190.0, "IN WIDTH"),
    (M_X[2], 190.0, "WIDTH"),
    (M_X[3], 190.0, "DRY"),
    (M_X[4], 190.0, "WET"),
];

// ---------------------------------------------------------------------------------------------------------------
// 配色：石板灰蓝面板 + 黄绿强调色（照参考截图）

/// 面板底色：灰蓝的竖向渐变。
const PANEL_TOP: Color = Color::rgb(0x3C434B);
const PANEL_BOTTOM: Color = Color::rgb(0x333A41);
/// 标题带：比面板亮一档。
const HEAD: Color = Color::rgb(0x454D56);
const HEAD_LINE: Color = Color::rgb(0x272D33);
/// 信息带：比面板暗一点点，把标题带和井分开。
const BAND: Color = Color::rgb(0x3A4149);
const BAND_LINE: Color = Color::rgb(0x2B3138);
/// 页签：点亮的那格亮一档。
const TAB_ON: Color = Color::rgb(0x515B64);
const TAB_OFF: Color = Color::rgb(0x343B42);
const TAB_LINE: Color = Color::rgb(0x5E6872);
/// 主井的底与网格。
const WELL_TOP: Color = Color::rgb(0x282E35);
const WELL_BOT: Color = Color::rgb(0x21262C);
const WELL_LINE: Color = Color::rgb(0x454E57);
const GRID: Color = Color::rgb(0x333B43);
/// 旋钮面板。
const PANEL: Color = Color::rgb(0x30373E);
const PANEL_LINE: Color = Color::rgb(0x454E57);
/// 字段 / 电平表的槽。
const FIELD: Color = Color::rgb(0x2C3238);
/// 强调色：黄绿（页签、分段按钮、波形、频率曲线、数值）。
const ACCENT: Color = Color::rgb(0xA6D05C);
/// 面板上的亮字 / 淡字 / 更淡的字。
const INK: Color = Color::rgb(0xE7EAEE);
const DIM: Color = Color::rgb(0x9AA3AB);
const FAINT: Color = Color::rgb(0x6E777F);
/// 左上角的红色指示灯。
const LED: Color = Color::rgb(0xD96C77);

const F_TITLE: Font = Font::condensed(16, 0).bold();
const F_SUB: Font = Font::new(6).bold();
const F_NAME: Font = Font::new(9).bold();
const F_TINY: Font = Font::new(6);
const F_MICRO: Font = Font::new(5);

pub const SPEC: &Spec = &Spec {
    name: "DS Convolver",
    word: "CONVOLVER",
    about: "DS Studio's convolution reverb",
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
    // 卷积的尾巴比输入长：输入停了之后宿主还要继续跑块，混响才收得干净。
    rings: true,
};

/// 存进去的整数和给人看的文字的换算。
///
/// IR / Reverse 是名字，Pre-Delay 是 ms，Low Cut 是 Hz，Hi Cut 用 kHz（存的是 0.1 kHz），其余都是 %。
fn text(setting: usize, v: i32) -> String {
    match setting {
        IR => IR_NAMES[v.clamp(0, 3) as usize].to_owned(),
        REVERSE => if v != 0 { "REV" } else { "FWD" }.to_owned(),
        PREDELAY => format!("{v}ms"),
        LOWCUT => format!("{v}Hz"),
        HICUT => {
            if v % 10 == 0 {
                format!("{}kHz", v / 10)
            } else {
                format!("{}.{}kHz", v / 10, v % 10)
            }
        }
        _ => format!("{v}%"),
    }
}

/// `text` 的逆：IR / Reverse 认名字（也认 0 / 1），其余认 kHz / Hz / ms / % 后缀，也认纯数字，最后夹回范围。
///
/// Hi Cut 存的是 0.1 kHz：`20kHz` → 200；不带单位又给了 1000 以上的数时按 Hz 理解（`20000` → 200）。
fn parse(setting: usize, s: &str) -> Option<i32> {
    let t = s.trim();
    if setting == IR {
        if let Some(i) = IR_NAMES.iter().position(|n| n.eq_ignore_ascii_case(t)) {
            return Some(i as i32);
        }
    }
    if setting == REVERSE {
        if t.eq_ignore_ascii_case("fwd") || t.eq_ignore_ascii_case("forward") {
            return Some(0);
        }
        if t.eq_ignore_ascii_case("rev") || t.eq_ignore_ascii_case("reverse") {
            return Some(1);
        }
    }
    let lower = t.to_ascii_lowercase();
    let (num, scale) = if let Some(x) = lower.strip_suffix("khz") {
        (x, 10.0)
    } else if let Some(x) = lower.strip_suffix("hz") {
        (x, 1.0)
    } else {
        (lower.as_str(), 1.0)
    };
    // 其余单位（ms / %）一并去掉，只留数字。
    let num = num.trim().trim_end_matches(|c: char| c.is_ascii_alphabetic() || c == '%').trim();
    let f: f64 = num.parse().ok()?;
    if !f.is_finite() {
        return None;
    }
    // Hi Cut 不带单位、又明显是按 Hz 写的，就按 Hz 换算成 0.1 kHz。
    let scaled = if setting == HICUT && scale == 1.0 && f >= 1000.0 { f / 100.0 } else { f * scale };
    let (lo, hi) = SETTINGS[setting].range;
    Some((scaled.round() as i32).clamp(lo, hi))
}

struct ConvolverSound {
    dsp: dsp::Convolver,
    v: [i32; PARAM_COUNT],
}

impl Sound for ConvolverSound {
    fn set(&mut self, v: &[i32]) {
        for (i, slot) in self.v.iter_mut().enumerate() {
            if let Some(x) = v.get(i) {
                *slot = *x;
            }
        }
        self.dsp.set(&self.v);
    }

    fn set_sample_rate(&mut self, rate: u32) {
        self.dsp.set_sample_rate(rate as f64);
        self.dsp.set(&self.v);
    }

    fn reset(&mut self) {
        self.dsp.reset();
    }

    fn set_meters(&mut self, meters: Arc<ds_kit::Meters>) {
        self.dsp.set_meters(meters);
    }

    fn process(&mut self, left: &mut [f32], right: &mut [f32]) {
        self.dsp.process(left, right);
    }
}

fn sound(rate: u32, v: &[i32]) -> Box<dyn Sound> {
    let mut s = ConvolverSound { dsp: dsp::Convolver::new(rate as f64), v: [0; PARAM_COUNT] };
    s.v = std::array::from_fn(|i| SETTINGS[i].start);
    s.set(v);
    Box::new(s)
}

// ---------------------------------------------------------------------------------------------------------------
// 绘制

/// `Spec::backdrop`：面板渐变、标题带、信息带、页签、主井、三块旋钮面板、页脚。这些都和参数无关，先画；
/// 和参数有关的部分（井里的波形 / 频率曲线、电平表、读数）在 [`paint`] 里画。
fn backdrop(c: &mut Canvas, panel: Rect) {
    c.fill_rect_gradient(panel, PANEL_TOP, PANEL_BOTTOM, 0.0);

    // 标题带：亮一档的横条，下缘一条深色细线收边。
    c.fill_rect(Rect::new(0.0, 0.0, panel.w, HEAD_H), HEAD);
    c.fill_rect(Rect::new(0.0, HEAD_H - 1.0, panel.w, 1.0), HEAD_LINE);
    // 左上角：亮一档的胶囊 + 红灯（原版的电源位）。
    c.fill_rrect(Rect::new(10.0, 4.0, 20.0, 18.0), 6.0, HEAD.mix(Color::rgb(0xFFFFFF), 0.06));
    c.fill_circle(20.0, 13.0, 4.6, LED.with_alpha(50));
    c.fill_circle(20.0, 13.0, 3.0, LED);
    // 三根推子的图标。
    sliders(c, 38.0, 7.0, INK.with_alpha(210));
    // 标题。
    c.text(F_TITLE, 60.0, 4.0, INK, "DS CONVOLVER");
    // 右上角：全屏括号与汉堡菜单（原版有，这里只是装饰）。
    brackets(c, 350.0, 6.0, 14.0, INK.with_alpha(200));
    hamburger(c, 378.0, 9.0, INK.with_alpha(200));

    // 信息带。
    c.fill_rect(Rect::new(0.0, BAND_TOP, panel.w, BAND_BOT - BAND_TOP), BAND);
    c.fill_rect(Rect::new(0.0, BAND_BOT - 1.0, panel.w, 1.0), BAND_LINE);
    c.text(F_NAME, 14.0, 28.0, ACCENT, "Convolver");
    c.text(F_SUB, 14.0, 38.0, DIM, "SYNTHETIC IR · GPL-3.0");
    // 常亮的 NORMALIZE 指示（IR 一律归一化，原版默认也是开的）。
    let chip = Rect::new(304.0, 30.0, 50.0, 14.0);
    c.fill_rrect(chip, 3.0, FIELD);
    c.stroke_rrect(chip.inset(0.5), 3.0, 1.0, Color::rgb(0x20262B));
    c.fill_rrect(Rect::new(307.0, 33.0, 8.0, 8.0), 2.0, ACCENT);
    c.text(F_MICRO, 318.0, 33.5, DIM, "NORMALIZE");
    // IN / OUT 电平表的槽（填的绿条在 paint 里按实时电平画）。
    for x in [362.0f32, 369.0] {
        c.fill_rrect(Rect::new(x, 30.0, 4.0, 14.0), 1.5, FIELD);
    }
    c.text(F_MICRO, 376.0, 30.0, FAINT, "IN");
    c.text(F_MICRO, 376.0, 37.5, FAINT, "OUT");

    // 视角页签：IMPULSE 点亮，EQUALIZER 暗着。
    tab(c, Rect::new(260.0, TAB_Y, 66.0, TAB_H), "IMPULSE", true);
    tab(c, Rect::new(330.0, TAB_Y, 80.0, TAB_H), "EQUALIZER", false);

    // 主井的底与网格。
    c.fill_rect_gradient(WELL, WELL_TOP, WELL_BOT, 5.0);
    c.stroke_rrect(WELL.inset(0.5), 5.0, 1.0, WELL_LINE);
    for i in 1..8 {
        let x = (WELL.x + WELL.w * i as f32 / 8.0).round();
        c.fill_rect(Rect::new(x, WELL.y + 3.0, 1.0, WELL.h - 6.0), GRID);
    }

    // 三块旋钮面板。
    for r in [ROW_A, ROW_EQ, ROW_MAIN] {
        c.fill_rrect(r, 5.0, PANEL);
        c.stroke_rrect(r.inset(0.5), 5.0, 1.0, PANEL_LINE);
    }

    // 页脚。
    c.text(F_MICRO, 14.0, 249.0, FAINT, "15 PARAMETERS · 4 SYNTHETIC IRS · NO FILES");
}

/// `Spec::paint`：标题带右侧的 IR 名、井里的 IR 波形 / 频率曲线 / 读数、IN / OUT 实时电平。
fn paint(c: &mut Canvas, _area: Rect, v: &[i32], levels: Levels) {
    let g = |k: usize, d: i32| v.get(k).copied().unwrap_or(d);
    let ir = g(IR, 1).clamp(0, 3) as usize;
    let reverse = g(REVERSE, 0) != 0;
    let start = g(START, 0).clamp(0, 50) as f32;
    let length = g(LENGTH, 100).clamp(0, 100) as f32;
    let stretch = g(STRETCH, 100).clamp(50, 150) as f32;
    let fadein = g(FADE_IN, 4).clamp(0, 50) as f32;
    let fadeout = g(FADE_OUT, 0).clamp(0, 50) as f32;
    let tighten = g(TIGHTEN, 35).clamp(0, 100) as f32;
    let lowcut = g(LOWCUT, 20).clamp(20, 1000) as f32;
    let hicut = (g(HICUT, 200).clamp(10, 200) as f32) * 100.0;

    // 标题带右侧：当前 IR 的名字（原版这里放预设名 `Default`）。
    c.text_right(F_NAME, 336.0, 7.0, DIM, IR_TITLES[ir]);

    // 井头：房间名 + 标称长度 / 抽头数（48 kHz 下的名义值）。
    let taps = (dsp::IR_MS[ir] * 48.0).round() as i32;
    c.text(F_TINY, WELL.x + 8.0, WELL.y + 2.0, INK, &format!("REVERB – {}", IR_SPACES[ir].to_uppercase()));
    c.text_right(F_TINY, WELL.right() - 8.0, WELL.y + 2.0, DIM, &format!("{:.1} MS · {taps} TAPS", dsp::IR_MS[ir]));

    // 井的上半：镜像的 IR 波形；Length 之后压暗，Start 处一道竖线，截断点再一道。
    let lane = Rect::new(WELL.x + 8.0, WELL.y + 13.0, WELL.w - 16.0, 26.0);
    let cy = lane.cy();
    c.fill_rect(Rect::new(lane.x, cy.round(), lane.w, 1.0), GRID.mix(INK, 0.08));
    let cols = 128usize;
    let step = lane.w / (cols - 1) as f32;
    let active_from = start / 100.0;
    let active_to = (start / 100.0 + 0.2 + 0.8 * length / 100.0).min(1.0);
    for i in 0..cols {
        let t = i as f32 / (cols - 1) as f32;
        let e = envelope(ir, t, stretch, tighten, fadein, fadeout, reverse);
        let n = noise(i as u32, 0x9E37_0000 ^ ir as u32);
        let amp = (e * (0.32 + 0.68 * n)).clamp(0.0, 1.0);
        let h = (amp * 11.0).max(0.5).round();
        let x = lane.x + i as f32 * step;
        let col = if t >= active_from && t <= active_to { ACCENT.with_alpha(170) } else { ACCENT.with_alpha(55) };
        c.fill_rect(Rect::new(x, (cy - h).round(), 2.0, h * 2.0), col);
    }
    // 包络线：柱子的顶连起来，看得清衰减的形状。
    let mut pts = Vec::with_capacity(cols);
    for i in 0..cols {
        let t = i as f32 / (cols - 1) as f32;
        let e = envelope(ir, t, stretch, tighten, fadein, fadeout, reverse).clamp(0.0, 1.0);
        pts.push((lane.x + i as f32 * step, (cy - e * 11.0)));
    }
    c.polyline(&pts, 1.0, ACCENT.with_alpha(120));
    // Start 与 Length 截断点。
    for (t, a) in [(active_from, 90u8), (active_to, 120u8)] {
        let x = (lane.x + t.clamp(0.0, 1.0) * lane.w).round();
        c.fill_rect(Rect::new(x, lane.y, 1.0, lane.h), ACCENT.with_alpha(a));
    }

    // 井的下半：低切 / 高切叠出来的频率曲线。
    let fret = Rect::new(lane.x, lane.y + lane.h + 4.0, lane.w, 13.0);
    c.fill_rect(Rect::new(fret.x, fret.bottom().round(), fret.w, 1.0), GRID);
    let points = freq_curve(fret, lowcut, hicut);
    if points.len() >= 2 {
        // 曲线下面垫一层淡绿，再画实线。
        let mut area = points.clone();
        area.push((fret.right(), fret.bottom()));
        area.push((fret.x, fret.bottom()));
        c.fill_polygon(&area, ACCENT.with_alpha(26));
        c.polyline(&points, 1.2, ACCENT.with_alpha(200));
    }
    c.text(F_MICRO, fret.x, fret.bottom() + 1.0, FAINT, "20");
    c.text_center(F_MICRO, Rect::new(fret.cx() - 20.0, fret.bottom() + 1.0, 40.0, 6.0), FAINT, "1k");
    c.text_right(F_MICRO, fret.right(), fret.bottom() + 1.0, FAINT, "20k");

    // IN / OUT 实时电平（-60..0 dBFS 铺满 14 px）。
    meter(c, Rect::new(362.0, 30.0, 4.0, 14.0), levels.input);
    meter(c, Rect::new(369.0, 30.0, 4.0, 14.0), levels.output);
}

/// 一根电平条：从底往上按 `-60..0 dBFS` 填强调色。
fn meter(c: &mut Canvas, r: Rect, db: f32) {
    let f = ((db + 60.0) / 60.0).clamp(0.0, 1.0);
    if f <= 0.0 {
        return;
    }
    let h = (r.h * f).max(1.0);
    c.fill_rect(Rect::new(r.x, r.bottom() - h, r.w, h), ACCENT.with_alpha(210));
}

/// 井里的频率曲线：一阶高通（Low Cut）乘一阶低通（Hi Cut），横轴 20 Hz..20 kHz 对数，纵轴 -30..+6 dB。
fn freq_curve(r: Rect, lowcut: f32, hicut: f32) -> Vec<(f32, f32)> {
    let (lo, hi) = (20.0f32, 20_000.0f32);
    let steps = 96usize;
    let mut pts = Vec::with_capacity(steps + 1);
    for i in 0..=steps {
        let x = i as f32 / steps as f32;
        let f = lo * (hi / lo).powf(x);
        // 一阶高通的幅度：f / √(f² + fc²)；一阶低通：1 / √(1 + (f/fc)²)。
        let hp = f / (f * f + lowcut * lowcut).sqrt();
        let lp = 1.0 / (1.0 + (f / hicut).powi(2)).sqrt();
        let db = 20.0 * (hp * lp).max(1e-6).log10();
        let y = r.bottom() - ((db + 30.0) / 36.0).clamp(0.0, 1.0) * r.h;
        pts.push((r.x + x * r.w, y));
    }
    pts
}

/// 一个 0..1 的确定性噪声：画波形柱用，不占状态、每帧画出来都一样。
fn noise(i: u32, seed: u32) -> f32 {
    let mut h = i.wrapping_mul(0x9E37_79B9) ^ seed.wrapping_mul(0x85EB_CA6B);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2545_F491);
    h ^= h >> 13;
    (h & 0xFFFF) as f32 / 65_535.0
}

/// 当前 IR 的相对包络（0..1），和 [`dsp`] 里生成的形状一一对应：先按 Stretch 把时间轴拉开 / 收拢，
/// 再叠 Tighten 的额外衰减与淡入 / 淡出窗口，Reverse 时从尾巴往回看。
fn envelope(ir: usize, t: f32, stretch: f32, tighten: f32, fadein: f32, fadeout: f32, reverse: bool) -> f32 {
    let t = t.clamp(0.0, 1.0);
    let t = if reverse { 1.0 - t } else { t };
    let raw = (t * 100.0 / stretch.max(1.0)).min(1.0);
    let mut e = match ir {
        0 => (-5.5 * raw).exp(),
        1 => (-2.6 * raw).exp(),
        2 => (-4.2 * raw).exp() * (1.0 + 1.5 * (-45.0 * raw).exp()),
        _ => {
            let mut a = 0.0f32;
            let clusters = 7usize;
            for c in 0..clusters {
                let u = c as f32 / (clusters - 1) as f32;
                let centre = u * u * 0.9 + 0.03;
                let d = (t - centre) / 0.018;
                a += (-d * d).exp() * (-2.6 * u).exp();
            }
            a
        }
    };
    // Tighten：额外的早期衰减。
    e *= (-3.0 * tighten * 0.01 * t).exp();
    // 淡入 / 淡出窗口。
    let fin = fadein * 0.01;
    if fin > 0.0 && t < fin {
        e *= t / fin;
    }
    let fout = fadeout * 0.01;
    if fout > 0.0 && t > 1.0 - fout {
        e *= ((1.0 - t) / fout).max(0.0);
    }
    e.clamp(0.0, 1.5)
}

/// 一根页签：点亮的填亮一档 + 亮字，暗的只填暗色 + 灰字。
fn tab(c: &mut Canvas, r: Rect, name: &str, on: bool) {
    c.fill_rrect(r, 3.0, if on { TAB_ON } else { TAB_OFF });
    if on {
        c.stroke_rrect(r.inset(0.5), 3.0, 1.0, TAB_LINE);
    }
    c.text_center(Font::new(7).bold(), r, if on { INK } else { FAINT }, name);
}

/// 三根推子的图标（一条细线和一颗滑块）。
fn sliders(c: &mut Canvas, x: f32, y: f32, col: Color) {
    for (k, nub) in [(0.0f32, 0.32f32), (5.0, 0.72), (10.0, 0.48)] {
        c.fill_rect(Rect::new(x + k, y, 1.0, 12.0), col.with_alpha(150));
        c.fill_rect(Rect::new(x + k - 1.5, y + 11.0 * nub, 4.0, 2.0), col);
    }
}

/// 右上角的四个角括号（全屏图标）。
fn brackets(c: &mut Canvas, x: f32, y: f32, s: f32, col: Color) {
    let w = 1.2;
    let a = s * 0.42;
    // 左上
    c.fill_rect(Rect::new(x, y, a, w), col);
    c.fill_rect(Rect::new(x, y, w, a), col);
    // 右上
    c.fill_rect(Rect::new(x + s - a, y, a, w), col);
    c.fill_rect(Rect::new(x + s - w, y, w, a), col);
    // 左下
    c.fill_rect(Rect::new(x, y + s - w, a, w), col);
    c.fill_rect(Rect::new(x, y + s - a, w, a), col);
    // 右下
    c.fill_rect(Rect::new(x + s - a, y + s - w, a, w), col);
    c.fill_rect(Rect::new(x + s - w, y + s - a, w, a), col);
}

/// 汉堡菜单图标（三条横线）。
fn hamburger(c: &mut Canvas, x: f32, y: f32, col: Color) {
    for k in 0..3 {
        c.fill_rect(Rect::new(x, y + k as f32 * 4.0, 14.0, 1.4), col);
    }
}

pub struct DsConvolverKind;

impl Kind for DsConvolverKind {
    const SPEC: &'static Spec = SPEC;
    const CLAP_ID: &'static str = "org.openstudio.ds-convolver";
    const CLAP_DESCRIPTION: &'static str = "DS Studio's convolution reverb";
    const CLAP_FEATURES: &'static [ClapFeature] = &[ClapFeature::AudioEffect, ClapFeature::Reverb];
    const VST3_CLASS_ID: [u8; 16] = *b"DSStudioConvolve";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] = &[Vst3SubCategory::Fx, Vst3SubCategory::Reverb];
}

pub type DsConvolver = SmallFx<DsConvolverKind>;

#[cfg(not(feature = "linked"))]
nih_export_clap!(DsConvolver);
#[cfg(not(feature = "linked"))]
nih_export_vst3!(DsConvolver);
os_plugkit::linked_clap_entry!(DsConvolver);

#[cfg(test)]
mod tests {
    use super::*;

    /// 十五个参数、十五个控件，全在 420×256 面板里，每个参数正好一个控件；两条分段按钮都在信息带里。
    #[test]
    fn one_control_per_setting_and_all_inside_the_panel() {
        assert_eq!(SPEC.size, (420, 256));
        assert_eq!(SETTINGS.len(), PARAM_COUNT);
        assert_eq!(SPEC.controls.len(), SETTINGS.len(), "控件数必须等于参数数");
        assert!(SPEC.cards.is_empty(), "面板整块自绘，不再套卡片");
        assert!(SPEC.presets.is_empty(), "没有卡片就不放预设按钮（画不出来）");

        for control in SPEC.controls {
            match control {
                Control::Knob { id, cx, cy, r, .. } => {
                    // 旋钮的命中区是 cx ± (r + 3)、cy ± (r + 3)。
                    let (left, right) = (*cx - *r - 3.0, *cx + *r + 3.0);
                    let (top, bottom) = (*cy - *r - 3.0, *cy + *r + 3.0);
                    assert!(left >= 8.0 && right <= 412.0, "{id} 的左右出了面板：{left}..{right}");
                    assert!(top >= 28.0 && bottom <= 248.0, "{id} 的上下出了面板：{top}..{bottom}");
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
                    let names: &[&str] = names;
                    assert_eq!(names.len() as i32, hi - lo + 1, "{id} 的档数与参数的 {lo}..{hi} 对不上");
                    assert!(*x0 >= 8.0 && *x1 <= 412.0, "{id} 的按钮条左右出了面板");
                    assert!(*y >= BAND_TOP + 1.0 && *y + 18.0 <= BAND_BOT, "{id} 的按钮条不在信息带里");
                }
                _ => panic!("Convolver 只应有旋钮和分段按钮"),
            }
        }

        // 反过来：每个参数也都能找到一个控件。
        for setting in SPEC.settings.iter() {
            assert!(SPEC.controls.iter().any(|c| c.id() == setting.id), "{} 没有对应控件", setting.id);
        }
    }

    /// 两排旋钮、名字和数值都留在自己的面板里，互不重叠；井在旋钮上面，页签在井上面。
    #[test]
    fn the_rows_do_not_overlap() {
        // 先确认两排的位置关系。
        assert!(ROW_A.bottom() < ROW_EQ.y, "两排旋钮压在一起了");
        assert_eq!(ROW_EQ.y, ROW_MAIN.y);
        assert!(ROW_A.y > WELL.bottom(), "旋钮压到了主井");
        assert!(TAB_Y + TAB_H < WELL.y, "页签压到了主井");

        for control in SPEC.controls {
            match control {
                Control::Knob { id, cx, cy, r, .. } => {
                    let (cx, cy, r) = (*cx, *cy, *r);
                    let panel = if cy < 180.0 {
                        ROW_A
                    } else if cx < 130.0 {
                        ROW_EQ
                    } else {
                        ROW_MAIN
                    };
                    assert!(cx - r >= panel.x && cx + r <= panel.right(), "{id} 左右出了旋钮面板");
                    assert!(cy - r >= panel.y && cy + r <= panel.bottom(), "{id} 上下出了旋钮面板");
                    // 名字在旋钮正上方，数值（cy + r + 6，高 13）在正下方，都还在面板里。
                    let label = SPEC
                        .labels
                        .iter()
                        .find(|(lx, _, _)| (lx - cx).abs() < 0.5)
                        .unwrap_or_else(|| panic!("{id} 没有名字"));
                    assert!(label.1 >= panel.y, "{id} 的名字出了面板");
                    assert!(label.1 + 9.0 <= cy - r, "{id} 的名字压到了旋钮");
                    assert!(cy + r + 6.0 + 13.0 <= panel.bottom(), "{id} 的数值出了面板");
                }
                _ => {}
            }
        }

        // 同一排里相邻两个旋钮的命中区不重叠。
        for xs in [&A_X[..], &EQ_X[..], &M_X[..]] {
            for w in xs.windows(2) {
                assert!(w[1] - w[0] >= 2.0 * A_R + 6.0, "同排旋钮挨得太近：{} / {}", w[0], w[1]);
            }
        }
    }

    /// 每个参数的每个值，显示成文字后都能原样解析回来。
    #[test]
    fn every_value_survives_text_and_parse() {
        for setting in 0..SETTINGS.len() {
            let (lo, hi) = SETTINGS[setting].range;
            for v in lo..=hi {
                let shown = text(setting, v);
                let back =
                    parse(setting, &shown).unwrap_or_else(|| panic!("参数 {setting} 的 {v} 显示为 {shown} 解不回来"));
                assert_eq!(back, v, "参数 {setting} 的值 {v} 显示为 {shown} 后解析成了 {back}");
                assert_eq!(text(setting, back), shown, "参数 {setting} 的值 {v} 来回一趟文字变了");
            }
        }

        // 显示的文字就是约定的那几种。
        assert_eq!(text(IR, 0), "ROOM");
        assert_eq!(text(IR, 1), "HALL");
        assert_eq!(text(IR, 2), "PLATE");
        assert_eq!(text(IR, 3), "SPRING");
        assert_eq!(text(REVERSE, 0), "FWD");
        assert_eq!(text(REVERSE, 1), "REV");
        assert_eq!(text(LENGTH, 60), "60%");
        assert_eq!(text(STRETCH, 100), "100%");
        assert_eq!(text(PREDELAY, 20), "20ms");
        assert_eq!(text(LOWCUT, 200), "200Hz");
        assert_eq!(text(HICUT, 200), "20kHz");
        assert_eq!(text(HICUT, 12), "1.2kHz");
        assert_eq!(text(WET, 35), "35%");

        // 几种手输的写法。
        assert_eq!(parse(IR, "hall"), Some(1));
        assert_eq!(parse(IR, "SPRING"), Some(3));
        assert_eq!(parse(IR, "2"), Some(2));
        assert_eq!(parse(REVERSE, "rev"), Some(1));
        assert_eq!(parse(REVERSE, "0"), Some(0));
        assert_eq!(parse(HICUT, "20kHz"), Some(200));
        assert_eq!(parse(HICUT, "20000"), Some(200), "按 Hz 写的也要认");
        assert_eq!(parse(LOWCUT, " 60 Hz "), Some(60));
        assert_eq!(parse(PREDELAY, "10 ms"), Some(10));
        assert_eq!(parse(WET, "120"), Some(100), "越界要夹回去");
        assert_eq!(parse(PREDELAY, "-5"), Some(0), "低于下限要夹回去");
        assert_eq!(parse(WET, "loud"), None, "不是数字就不认");
    }

    /// 默认值能直接跑起来：喂一个脉冲，两个声道都是有限值，湿声不为零。
    #[test]
    fn the_default_sound_runs() {
        let v: Vec<i32> = SETTINGS.iter().map(|s| s.start).collect();
        let mut s = sound(48_000, &v);
        let mut l = vec![0.0f32; 1024];
        let mut r = vec![0.0f32; 1024];
        l[0] = 1.0;
        r[0] = 1.0;
        s.process(&mut l, &mut r);
        assert!(l.iter().chain(r.iter()).all(|x| x.is_finite()));
        assert!(l.iter().any(|x| x.abs() > 1e-6), "默认参数下应该听得到混响");

        // 换采样率、改一组参数、reset 之后还能继续跑。
        s.set_sample_rate(44_100);
        let mut v2 = v;
        v2[IR] = 2;
        v2[LENGTH] = 40;
        v2[REVERSE] = 1;
        s.set(&v2);
        s.reset();
        let mut l = vec![0.0f32; 512];
        let mut r = vec![0.0f32; 512];
        s.process(&mut l, &mut r);
        assert!(l.iter().chain(r.iter()).all(|x| x.is_finite()));
    }

    /// 四条 IR 的名字、房间名、标题名一一对应。
    #[test]
    fn the_four_irs_are_named() {
        assert_eq!(IR_NAMES.len(), dsp::IR_COUNT);
        assert_eq!(IR_NAMES.len(), dsp::IR_MS.len());
        assert_eq!(IR_NAMES.len(), IR_SPACES.len());
        assert_eq!(IR_NAMES.len(), IR_TITLES.len());
        assert_eq!(REVERSE_NAMES.len(), 2);
        // 48 kHz 下四条的抽头数都不超过 1024，而且真的长短不一。
        let taps: Vec<f64> = dsp::IR_MS.iter().map(|ms| (ms * 48.0).round()).collect();
        assert!(taps.iter().all(|t| *t <= dsp::MAX_TAPS as f64), "抽头数超过了上限");
        assert!(taps[0] < taps[2] && taps[2] < taps[3] && taps[3] < taps[1], "四条 IR 的长度顺序不对：{taps:?}");
    }
}
