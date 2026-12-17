//! DS Para EQ 3：DS Studio 的八段动态参数 EQ（照 FabFilter Pro-Q 3 的页面形态重画的面板）。
//!
//! 参数顺序固定为 band1..band8 的增益、选中段（band）、Q、Dyn、Output、Mix：八个频段的中心频率在
//! [`dsp::CENTERS`] 里定死（63 Hz..8 kHz，一个倍频程一格），增益各按 0.1 dB 存成整数（±180 = ±18 dB），
//! Q（0.30..8.00）八段共用；Dyn（0..100）用输入包络把八段的增益幅度最多放大到 `1 + dyn/100`——输入越响、
//! 增益越明显；末端是 ±12 dB 的输出增益与干湿。`band` 只决定面板上「选中段」是哪一段（读数、节点描边、
//! 底下的频段按钮、推子列的高亮）；DSP 在本 crate 的 [`dsp`] 里，不碰 `ds-dsp`。
//!
//! 面板是 840×520 的高密度画布：工具条 0..50（左边名字 + 中间选中段读数 + 右边 OUT / MIX / DYN），
//! 一块 808×286 的近黑频谱井 58..344——井里左边是 20 Hz..20 kHz 的对数频率轴、±18 dB 网格与 0 dB 中线、
//! 八段合成后的彩色频响曲线（与 DSP 同一套 RBJ 系数，320 点），以及八个彩色节点（band1..band8，画在各段的
//! 中心频率、各自增益的高度上）；井的右侧 192 px 是一条推子列（八个竖直推子，每段一个，读每段的增益）。
//!
//! 每个频段有两只「手」，改的是同一个参数：
//! * 井里的节点——框架给每个节点铺了一条看不见的竖直推子（[`CONTROLS`] 里的第一组 `Control::Fader`），
//!   `paint` 把推子的轨道盖进井底，只在推子的位置上画 Pro-Q 那样的圆点，所以上下拖节点改的就是该段增益；
//! * 井右侧推子列里的推子（第二组 `Control::Fader`）——八个都露在外面，带段号与 dB 读数。
//!
//! 井下面一排八个彩色频段按钮（框架的 `Segments`，选中段点亮，按钮上有段号、中心频率与增益）；再下面一条
//! 选中段信息带；最下面一排四颗半径 30 的旋钮（Q / DYN / OUTPUT / MIX），名字与数值都用 26 px 画。
//!
//! 面板整块按「2 倍图」画：卡片把它按宽度缩到约 0.47 倍显示，所以线宽 2–4 px、字号 18–44 px 下笔，
//! 缩下来才是 1 个设备像素的细线和 10–13 px 的字（1 px 的线、9 px 的字缩完只剩半像素，全是锯齿）。
//!
//! 面板整块自绘（`backdrop` + `paint`），没有 `display`、没有卡片、没有预设按钮；保存 / 载入与宿主预设照常。

mod dsp;

use ds_kit::{Card, Control, Kind, Levels, Mark, Setting, SmallFx, Sound, Spec};
use nih_plug::prelude::*;
use os_ui::{Canvas, Color, Font, Rect};

use dsp::{BANDS, CENTERS, PARAMS};

/// 参数下标，顺序同 [`SETTINGS`]：八个频段的增益占 0..8，后面是选中段、Q、Dyn、输出与干湿。
const GAIN_0: usize = dsp::GAIN_0;
const BAND: usize = dsp::BAND_PARAM;
const Q: usize = dsp::Q_PARAM;
const DYN: usize = dsp::DYN_PARAM;
const OUTPUT: usize = dsp::OUTPUT_PARAM;
const MIX: usize = dsp::MIX_PARAM;

/// 八个频段的增益起点：照参考图那条「低频切一点、高频抬起来」的曲线（0.1 dB 一格），一打开面板井里就有东西看。
const STARTS: [i32; BANDS] = [-120, -40, 10, 18, 28, 38, 48, 30];

/// 十三个设置：八个频段的增益（0.1 dB 一格）、选中段、Q（百分之一）、Dyn（%）、输出（0.1 dB 一格）、Mix（%）。
const SETTINGS: [Setting; PARAMS] = [
    Setting { id: "band1", name: "Band 1", range: (-180, 180), start: STARTS[0], magnet: Some(0) },
    Setting { id: "band2", name: "Band 2", range: (-180, 180), start: STARTS[1], magnet: Some(0) },
    Setting { id: "band3", name: "Band 3", range: (-180, 180), start: STARTS[2], magnet: Some(0) },
    Setting { id: "band4", name: "Band 4", range: (-180, 180), start: STARTS[3], magnet: Some(0) },
    Setting { id: "band5", name: "Band 5", range: (-180, 180), start: STARTS[4], magnet: Some(0) },
    Setting { id: "band6", name: "Band 6", range: (-180, 180), start: STARTS[5], magnet: Some(0) },
    Setting { id: "band7", name: "Band 7", range: (-180, 180), start: STARTS[6], magnet: Some(0) },
    Setting { id: "band8", name: "Band 8", range: (-180, 180), start: STARTS[7], magnet: Some(0) },
    Setting { id: "band", name: "Band", range: (1, 8), start: 1, magnet: None },
    Setting { id: "q", name: "Q", range: (30, 800), start: 100, magnet: Some(100) },
    Setting { id: "dyn", name: "Dyn", range: (0, 100), start: 0, magnet: Some(0) },
    Setting { id: "output", name: "Output", range: (-120, 120), start: 0, magnet: Some(0) },
    Setting { id: "mix", name: "Mix", range: (0, 100), start: 100, magnet: Some(100) },
];

/// 面板 840×520：工具条 0..50、频谱井 58..344（808×286，右侧 192 px 是推子列）、频段按钮 354..382、
/// 选中段信息 386..412、四颗旋钮圆心 y = 468（半径 30，26 px 的数值落在 495..519）。
const SIZE: (u32, u32) = (840, 520);

/// 没有卡片：整块面板都是自绘的。
const CARDS: [Card; 0] = [];

/// 顶部工具条的高度（名字、选中段读数、OUT / MIX / DYN）。
const TOOLBAR_H: f32 = 50.0;

/// 频谱井：左右各留 16 px，宽 808、高 286（面板上最大的一块，Pro-Q 的「大井」）。
const WELL: Rect = Rect::new(16.0, 58.0, 808.0, 286.0);

/// 推子列：井的右段（x 632..824，宽 192）：八个竖直推子一人一条 23 px 宽的车道。
const BAY: Rect = Rect::new(632.0, 58.0, 192.0, 286.0);

/// 井里画曲线的区域：左留 28 px（dB 刻度在那儿）、上留 22、下留 28（频率刻度），宽 574。
const PLOT: Rect = Rect::new(44.0, 80.0, 574.0, 236.0);

/// 井左侧盖掉节点推子轨道的那块底：从井内左缘到推子列的分隔线（留出 2 px 的分隔线，别把它盖掉）。
const PLOT_BG: Rect = Rect::new(WELL.x + 1.0, WELL.y + 1.0, BAY.x - WELL.x - 2.0, WELL.h - 2.0);

/// 井里的增益量程（dB）：上下各 18，0 dB 在曲线区的中间。
const PLOT_DB: f32 = 18.0;

/// 图上频率的下限 / 上限（Hz）。
const PLOT_MIN_HZ: f32 = 20.0;
const PLOT_MAX_HZ: f32 = 20_000.0;

/// 频响曲线的点数（两端都算）：840 宽的画布上 320 点足够顺滑。
const POINTS: usize = 320;

/// 网格竖线的频率：对数轴上每条十倍频程几条。
const GRID_HZ: [f32; 13] =
    [20.0, 30.0, 50.0, 100.0, 200.0, 300.0, 500.0, 1_000.0, 2_000.0, 3_000.0, 5_000.0, 10_000.0, 20_000.0];

/// 八个频段节点的横坐标：`freq_x(CENTERS[i])`（63 Hz..8 kHz 在对数轴上），节点车道的间距约 57.5 px。
const NODE_X: [f32; BANDS] = [139.3, 196.3, 253.9, 311.5, 369.1, 426.7, 484.3, 541.9];

/// 节点推子的行程：和 [`PLOT`] 的上下边对齐，所以推子的位置和画出来的节点完全重合。
const FADER_TOP: f32 = PLOT.y;
const FADER_BOT: f32 = 316.0;

/// 右侧推子列的八条车道：x 从 650 起，每条 23.2 px（命中区 22 px 宽，互不重叠），上下 100..306。
const BAY_FADER_X: [f32; BANDS] = [650.0, 673.2, 696.4, 719.6, 742.8, 766.0, 789.2, 812.4];
const BAY_FADER_TOP: f32 = 100.0;
const BAY_FADER_BOT: f32 = 306.0;

/// 节点推子不画刻度；推子列的推子在 0 dB（中点）画一对小刻度。
const NO_MARKS: &[f32] = &[];
const UNITY_MARK: &[f32] = &[0.5];

/// 八个频段的参数 id / 按钮文字，顺序同 [`SETTINGS`]。
const BAND_IDS: [&str; BANDS] = ["band1", "band2", "band3", "band4", "band5", "band6", "band7", "band8"];
const BAND_NAMES: [&str; BANDS] = ["1", "2", "3", "4", "5", "6", "7", "8"];

/// 井里的节点推子：双极、该段的颜色、0 dB 在中点；`label` 留空（名字由 `paint` 画），轨道会被井底盖掉。
const fn node_fader(i: usize) -> Control {
    Control::Fader {
        id: BAND_IDS[i],
        x: NODE_X[i],
        top: FADER_TOP,
        bot: FADER_BOT,
        label: "",
        col: BAND_COLORS[i],
        bipolar: true,
        marks: NO_MARKS,
    }
}

/// 右侧推子列的推子：同一个增益参数的另一只手，露在外面，带 0 dB 刻度。
const fn bay_fader(i: usize) -> Control {
    Control::Fader {
        id: BAND_IDS[i],
        x: BAY_FADER_X[i],
        top: BAY_FADER_TOP,
        bot: BAY_FADER_BOT,
        label: "",
        col: BAND_COLORS[i],
        bipolar: true,
        marks: UNITY_MARK,
    }
}

/// 底下四颗旋钮的圆心与半径：Q / DYN / OUTPUT / MIX（间距 200，半径 30）。
const KNOB_R: f32 = 30.0;
const KNOB_Y: f32 = 468.0;
const KNOB_X: [f32; 4] = [120.0, 320.0, 520.0, 720.0];
/// 名字那一行：26 px 的字站在旋钮上方（旋钮球的上缘在 438，信息带的下缘在 412），字高约 29 px。
const KNOB_LABEL_Y: f32 = 409.0;
/// 数值那一行：26 px 的字盖掉框架那行 10 px 的数值，压在旋钮球下面（球心 468、半径 30，球的下缘约 493），
/// 面板底在 520，所以这一行放 495..519。
const KNOB_VALUE_Y: f32 = 495.0;

/// 四颗旋钮对应的参数下标，顺序同 [`KNOB_X`]。
const KNOB_PARAMS: [usize; 4] = [Q, DYN, OUTPUT, MIX];

/// 二十一个控件：八个井里的节点推子 + 八个推子列的推子（都是 band1..band8 的增益，一只参数两只手）
/// + 一排频段按钮 + 四颗旋钮。
const CONTROLS: [Control; 2 * BANDS + 5] = [
    node_fader(0),
    node_fader(1),
    node_fader(2),
    node_fader(3),
    node_fader(4),
    node_fader(5),
    node_fader(6),
    node_fader(7),
    bay_fader(0),
    bay_fader(1),
    bay_fader(2),
    bay_fader(3),
    bay_fader(4),
    bay_fader(5),
    bay_fader(6),
    bay_fader(7),
    Control::Segments { id: "band", x0: 16.0, x1: 824.0, y: 359.0, names: &BAND_NAMES },
    Control::Knob { id: "q", cx: KNOB_X[0], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "dyn", cx: KNOB_X[1], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "output", cx: KNOB_X[2], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: true },
    Control::Knob { id: "mix", cx: KNOB_X[3], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: false },
];

/// 旋钮的名字：`paint` 画在旋钮上方；数值由框架画在旋钮下面（`paint` 再按 26 px 重画一遍）。
const KNOB_LABELS: [(f32, &str); 4] = [(KNOB_X[0], "Q"), (KNOB_X[1], "DYN"), (KNOB_X[2], "OUTPUT"), (KNOB_X[3], "MIX")];

// ---------------------------------------------------------------------------------------------------------------
// 配色（深灰面板 + Pro-Q 蓝强调，八个频段各自一个颜色）

/// 面板底色：深灰的竖向渐变。
const PANEL_TOP: Color = Color::rgb(0x2E3033);
const PANEL_BOTTOM: Color = Color::rgb(0x232528);
/// 顶部工具条。
const TOOLBAR: Color = Color::rgb(0x35373A);
const TOOLBAR_LINE: Color = Color::rgb(0x1B1D1F);
/// 频谱井的底、边与网格。
const WELL_BG: Color = Color::rgb(0x191A1C);
const WELL_LINE: Color = Color::rgb(0x3C3F43);
const GRID: Color = Color::rgb(0x2E3033);
const GRID_ZERO: Color = Color::rgb(0x4A4D52);
/// 井右侧推子列的底（比井底再深一点，和曲线区分开）。
const BAY_BG: Color = Color::rgb(0x151619);
/// 强调色：Pro-Q 蓝（曲线柔光、旋钮弧线、选中读数）。
const ACCENT: Color = Color::rgb(0x4A9EFF);
/// 面板上的亮字 / 淡字 / 更暗的辅助字。
const INK: Color = Color::rgb(0xE8EAED);
const FAINT: Color = Color::rgb(0x8C9198);
const DIM: Color = Color::rgb(0x62676D);
/// 频段按钮的底与节点的描边。
const CHIP_BG: Color = Color::rgb(0x2A2C2F);
/// 频段按钮那一行盖掉框架分段轨道的底色（面板渐变在 y ≈ 368 附近的值）。
const SEG_BG: Color = Color::rgb(0x26282B);
/// 选中段信息带的底。
const INFO_BG: Color = Color::rgb(0x232527);
const NODE_EDGE: Color = Color::rgb(0x141517);

/// 八个频段的颜色（红 / 橙 / 黄 / 绿 / 青 / 蓝 / 紫 / 粉），节点、按钮、曲线、推子都用这一套。
const BAND_COLORS: [Color; BANDS] = [
    Color::rgb(0xE5484D),
    Color::rgb(0xF76B15),
    Color::rgb(0xF2C94C),
    Color::rgb(0x4CC38A),
    Color::rgb(0x2BB6A3),
    Color::rgb(0x4A9EFF),
    Color::rgb(0x9B7BFF),
    Color::rgb(0xE45BA8),
];

/// 2 倍图上的线宽：面板缩到约 0.47 倍显示，2 px 的线缩下来约 1 个设备像素，3–4 px 的描边才立得住。
const HAIR: f32 = 2.0;
/// 边框 / 按钮描边。
const EDGE: f32 = 3.0;
/// 合成频响曲线的主线（外加一圈柔光）。
const CURVE: f32 = 4.0;
const GLOW: f32 = 10.0;
/// 选中段自己的钟形。
const BAND_CURVE: f32 = 3.2;

/// 工具条上的大字 / 小字；2 倍图上名字 44 px，读数 24–26 px，辅助字 20 px。
const TITLE: Font = Font::condensed(44, 0).bold();
const TOOL: Font = Font::new(24).bold();
const TOOL_SUB: Font = Font::new(20);
/// 选中段信息带。
const INFO: Font = Font::new(26).bold();
const INFO_SUB: Font = Font::new(24);
/// 频段按钮上的段号 / 中心频率 / 增益。
const CHIP: Font = Font::new(26).bold();
const CHIP_SUB: Font = Font::new(24);
const CHIP_GAIN: Font = Font::new(20).bold();
/// 井里的刻度与推子列的表头。
const TINY: Font = Font::new(18);
const BAY_HEAD: Font = Font::new(20).bold();
/// 推子列的段号与 dB 读数（车道只有 23 px 宽，读数用 20 / 18 px；太长时退回整数 dB）。
const FADER_NUM: Font = Font::new(20).bold();
const FADER_DB: Font = Font::new(18);
/// 底部四颗旋钮的名字与数值。
const KNOB_LABEL: Font = Font::new(26).bold();
const KNOB_VALUE: Font = Font::new(26).bold();

pub const SPEC: &Spec = &Spec {
    name: "DS Para EQ 3",
    word: "PARA EQ 3",
    about: "DS Studio's dynamic eight-band parametric EQ",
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
    mark: Mark { x: 824.0, y: 510.0, anchor: 1.0, stacked: false },
    hint: None,
    labels: &[],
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

/// Hz 换成人看的文字：`63`、`1k`、`20k`。
fn hz_label(hz: f64) -> String {
    if hz >= 1_000.0 { format!("{:.0}k", hz / 1_000.0) } else { format!("{hz:.0}") }
}

/// 存进去的整数和给人看的文字的换算：增益 `+2.5dB`，选中段 `3`，Q `1.00`，Dyn / Mix `0%`。
fn text(setting: usize, v: i32) -> String {
    if setting < BANDS {
        return format!("{:+.1}dB", v as f32 / 10.0);
    }
    match setting {
        BAND => format!("{v}"),
        Q => format!("{:.2}", v as f32 / 100.0),
        DYN | MIX => format!("{v}%"),
        OUTPUT => format!("{:+.1}dB", v as f32 / 10.0),
        _ => format!("{v}"),
    }
}

/// 从字符串里抠出数字（连同结尾有没有 `k`，频率的 kHz 用）。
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

/// `text` 的逆：认 `dB` / `%` 后缀，也认不带后缀的纯数字，最后夹回该参数的范围。
fn parse(setting: usize, s: &str) -> Option<i32> {
    let (v, kilo) = number(s)?;
    let (lo, hi) = SETTINGS.get(setting)?.range;
    let scaled = if setting < BANDS {
        v * 10.0
    } else {
        match setting {
            BAND => v,
            Q => v * 100.0,
            OUTPUT => v * 10.0,
            // Dyn / Mix 是百分数；`k` 不参与，但也不该让 `1k` 变成 1000 %（夹回范围就够了）。
            _ => {
                if kilo {
                    v * 1_000.0
                } else {
                    v
                }
            }
        }
    };
    if !scaled.is_finite() {
        return None;
    }
    Some((scaled.round() as i32).clamp(lo, hi))
}

/// 面板底色：深灰渐变 + 50 px 工具条 + 工具条下缘一道暗线 + 圆角的频谱井 / 推子列。
fn backdrop(c: &mut Canvas, panel: Rect) {
    c.fill_rect_gradient(panel, PANEL_TOP, PANEL_BOTTOM, 0.0);
    c.fill_rect(Rect::new(0.0, 0.0, panel.w, TOOLBAR_H), TOOLBAR);
    // 工具条下缘那道暗线：2 倍图上 2 px，落在工具栏之外，免得压住小字的下缘。
    c.fill_rect(Rect::new(0.0, TOOLBAR_H, panel.w, HAIR), TOOLBAR_LINE);

    // 井是一整块圆角深色板；右段再铺一层更深的推子列底，用一道 2 px 的竖线分开。
    c.fill_rrect(WELL, 8.0, WELL_BG);
    c.fill_rrect(BAY.inset(1.0), 7.0, BAY_BG);
    c.stroke_rrect(WELL.inset(EDGE / 2.0), 8.0, EDGE, WELL_LINE);
    c.fill_rect(Rect::new(BAY.x - HAIR / 2.0, WELL.y + 10.0, HAIR, WELL.h - 20.0), WELL_LINE);
}

/// 频率 → 井里的横坐标（对数刻度）。
fn freq_x(hz: f32) -> f32 {
    let t = (hz.max(PLOT_MIN_HZ) / PLOT_MIN_HZ).log10() / (PLOT_MAX_HZ / PLOT_MIN_HZ).log10();
    PLOT.x + t.clamp(0.0, 1.0) * PLOT.w
}

/// 把 dB 换成井里的纵坐标（0 dB 在曲线区中间）。
fn db_y(db: f32) -> f32 {
    PLOT.cy() - db.clamp(-PLOT_DB, PLOT_DB) / PLOT_DB * (PLOT.h / 2.0)
}

/// 曲线颜色按横坐标过渡：左端红、右端粉，中间过一遍八个频段的颜色。
fn rainbow(x: f32) -> Color {
    let t = ((x - PLOT.x) / PLOT.w).clamp(0.0, 1.0) * (BANDS - 1) as f32;
    let i = (t.floor() as usize).min(BANDS - 1);
    let j = (i + 1).min(BANDS - 1);
    BAND_COLORS[i].mix(BAND_COLORS[j], t - i as f32)
}

/// 井里的网格：对数频率竖线 + 每 6 dB 一条横线，0 dB 那条更亮。2 px 的线以刻度为中心、落在整像素上，
/// 缩到 0.47 倍也不会糊成两半。
fn grid(c: &mut Canvas) {
    for hz in GRID_HZ {
        let x = freq_x(hz).round() - HAIR / 2.0;
        let col = if hz <= 20.0 || hz >= 20_000.0 { DIM } else { GRID };
        c.fill_rect(Rect::new(x, PLOT.y, HAIR, PLOT.h), col);
    }
    for db in [-12.0f32, -6.0, 0.0, 6.0, 12.0] {
        let y = db_y(db).round() - HAIR / 2.0;
        let col = if db == 0.0 { GRID_ZERO } else { GRID };
        c.fill_rect(Rect::new(PLOT.x, y, PLOT.w, HAIR), col);
    }
}

/// 八段合成后的频响曲线：和 DSP 相同的 RBJ 公式，对数频率上取 [`POINTS`] 个点。点不对齐到整像素——
/// 2 倍图上 4 px 宽的线本来就压在亚像素上，对齐反而把斜的地方画成台阶。
fn curve(gains: &[f64; BANDS], q: f64) -> Vec<(f32, f32)> {
    let mut pts = Vec::with_capacity(POINTS);
    for i in 0..POINTS {
        let t = i as f32 / (POINTS - 1) as f32;
        let hz = PLOT_MIN_HZ * (PLOT_MAX_HZ / PLOT_MIN_HZ).powf(t);
        let db = dsp::response_db(gains, q, f64::from(hz)) as f32;
        pts.push((freq_x(hz), db_y(db)));
    }
    pts
}

/// 选中段自己的钟形（淡色细线）：看得见这一段的 Q 到底多宽。
fn band_curve(index: usize, gain_db: f64, q: f64) -> Vec<(f32, f32)> {
    let mut pts = Vec::with_capacity(POINTS);
    for i in 0..POINTS {
        let t = i as f32 / (POINTS - 1) as f32;
        let hz = PLOT_MIN_HZ * (PLOT_MAX_HZ / PLOT_MIN_HZ).powf(t);
        let db = dsp::band_db(index, gain_db, q, f64::from(hz)) as f32;
        pts.push((freq_x(hz), db_y(db)));
    }
    pts
}

/// 一个频段的节点：Pro-Q 那样的实心彩色圆点，选中的多一圈光晕。画在推子的行程上，拖它就是这个推子的参数。
fn node(c: &mut Canvas, i: usize, gain_db: f64, selected: bool) {
    let x = NODE_X.get(i).copied().unwrap_or(PLOT.cx());
    let y = db_y(gain_db as f32);
    let col = BAND_COLORS.get(i).copied().unwrap_or(ACCENT);
    if selected {
        c.stroke_circle(x, y, 14.0, 3.2, col.with_alpha(130));
        c.fill_circle(x, y, 12.0, col.with_alpha(30));
    }
    c.fill_circle(x, y, 8.0, col);
    c.stroke_circle(x, y, 8.0, 4.0, NODE_EDGE.with_alpha(220));
    c.fill_circle(x, y, 2.2, Color::rgb(0xFFFFFF).with_alpha(150));
}

/// 一根推子的把手在 `col` 里的纵坐标（和框架推子的算法一致：0 = 底部，1 = 顶部）。
fn fader_y(top: f32, bot: f32, v: i32) -> f32 {
    let n = (f64::from(v.clamp(-180, 180)) + 180.0) / 360.0;
    bot - (bot - top) * n as f32
}

/// 增益的短写法（推子列与频段按钮用）：`+1.0`、`-12.5`。
fn db_short(v: i32) -> String {
    format!("{:+.1}", v as f32 / 10.0)
}

/// [`db_short`] 放不下时的整数写法：`+3`、`-13`、`0`（别写出 `-0`）。
fn db_int(v: i32) -> String {
    let db = (v as f32 / 10.0).round();
    if db == 0.0 { "0".to_string() } else { format!("{db:+.0}") }
}

/// `Spec::paint`：工具条上的名字与读数、井里的网格 / 彩色曲线 / 八个节点、右侧推子列的读数、底下的
/// 频段按钮 / 选中段信息 / 四颗旋钮的名字与数值。
fn paint(c: &mut Canvas, _area: Rect, v: &[i32], _levels: Levels) {
    let band = at(v, BAND, 1).clamp(1, BANDS as i32);
    let sel = (band - 1) as usize;
    let hz = CENTERS.get(sel).copied().unwrap_or(63.0);
    let q = at(v, Q, 100) as f32 / 100.0;
    let gains: [f64; BANDS] = std::array::from_fn(|i| f64::from(at(v, GAIN_0 + i, 0)) / 10.0);
    let gain = at(v, GAIN_0 + sel, 0) as f32 / 10.0;
    let dyn_v = at(v, DYN, 0);
    let out_db = at(v, OUTPUT, 0) as f32 / 10.0;
    let mix_v = at(v, MIX, 100);

    // 井的左段先重铺一遍不透明底：框架已经把八条节点推子（轨道 + 把手）画在这里，这一铺把它们盖掉，
    // 只留下命中区，节点由下面自己画。右段的推子列不盖，那是给人看的推子。
    c.fill_rrect(PLOT_BG, 7.0, WELL_BG);

    // 网格、左侧 dB 刻度、底部频率刻度。
    grid(c);
    c.text_right(TINY, PLOT.right(), 62.0, DIM, "20 Hz - 20 kHz");

    // 合成频响：曲线和 0 dB 之间填一层很淡的同色，先铺一层半透明粗线当柔光，再压一条彩色细线。
    let pts = curve(&gains, f64::from(q));
    if let (Some(first), Some(last)) = (pts.first(), pts.last()) {
        let zero = db_y(0.0).round();
        let mut poly = Vec::with_capacity(pts.len() + 2);
        poly.extend_from_slice(&pts);
        poly.push((last.0, zero));
        poly.push((first.0, zero));
        c.fill_polygon_columns(&poly, &mut |x: f32| rainbow(x).with_alpha(26));
        c.polyline_columns(&pts, GLOW, &mut |x: f32| rainbow(x).with_alpha(38));
        c.polyline_columns(&pts, CURVE, &mut |x: f32| rainbow(x));
    }

    // 选中段自己的钟形：用该段的颜色画一条细线，选它的时候能看出 Q 的宽窄。
    let bpts = band_curve(sel, gains.get(sel).copied().unwrap_or(0.0), f64::from(q));
    c.polyline(&bpts, BAND_CURVE, BAND_COLORS.get(sel).copied().unwrap_or(ACCENT).with_alpha(110));

    // 八个节点：选中的最后画，压在别的上面。
    for i in 0..BANDS {
        if i != sel {
            node(c, i, gains.get(i).copied().unwrap_or(0.0), false);
        }
    }
    node(c, sel, gains.get(sel).copied().unwrap_or(0.0), true);

    // dB 刻度压在曲线上面，0 dB 那条不至于被频响盖住。18 px 的 "+12" 宽约 20 px，正好停在曲线区左缘外。
    for (db, s) in [(12.0f32, "+12"), (0.0, "0"), (-12.0, "-12")] {
        let y = db_y(db) - 10.0;
        c.text(TINY, 20.0, y.round(), if db == 0.0 { FAINT } else { DIM }, s);
    }

    // 井底的频率刻度（Pro-Q 的 20 / 100 / 1k / 10k / 20k）。
    for hz in [20.0f32, 100.0, 1_000.0, 10_000.0, 20_000.0] {
        let x = freq_x(hz).round();
        let s = hz_label(f64::from(hz));
        let w = c.text_width(TINY, &s);
        let tx = if hz <= 20.0 {
            x
        } else if hz >= 20_000.0 {
            x - w
        } else {
            x - w / 2.0
        };
        c.text(TINY, tx.round(), 320.0, DIM, &s);
    }

    // 右侧推子列：表头（左边「GAIN dB」、右边量程）、每段的段号与 dB 读数（推子本身由框架画，这里只补字）。
    // 表头与段号挤在推子行程（100..306）上面那 42 px 里，所以表头贴着井框内缘（61）排，段号压在它下面。
    c.text(BAY_HEAD, BAY.x + 8.0, 57.3, FAINT, "GAIN dB");
    c.text_right(TINY, BAY.right() - 8.0, 59.1, DIM, "±18 dB");
    for i in 0..BANDS {
        let x = BAY_FADER_X.get(i).copied().unwrap_or(BAY.cx());
        let col = BAND_COLORS.get(i).copied().unwrap_or(ACCENT);
        let g = at(v, GAIN_0 + i, 0);
        c.text_center(FADER_NUM, Rect::new(x - 11.0, 76.0, 22.0, 20.0), col, &format!("{}", i + 1));
        // 车道只有 23 px：0.1 dB 的读数放不下时退回整数 dB（选中段的 0.1 dB 在上面的信息带里）。
        let mut s = db_short(g);
        if c.text_width(FADER_DB, &s) > 21.0 {
            s = db_int(g);
        }
        c.text_center(FADER_DB, Rect::new(x - 11.0, 308.0, 22.0, 20.0), col.with_alpha(200), &s);
        // 选中段：推子把手外面再描一圈，和井里节点的光晕对上。
        if i == sel {
            let y = fader_y(BAY_FADER_TOP, BAY_FADER_BOT, g).round();
            c.stroke_circle(x, y, 9.0, 2.4, col.with_alpha(170));
        }
    }

    // 井下的八个彩色频段按钮：先把框架那条分段轨道整条盖掉，再画自己的按钮（圆点 + 段号 + 中心频率 + 增益）。
    c.fill_rect(Rect::new(16.0, 353.0, 808.0, 30.0), SEG_BG);
    let cw = WELL.w / BANDS as f32;
    for i in 0..BANDS {
        let x = WELL.x + i as f32 * cw;
        let r = Rect::new(x + 2.0, 354.0, cw - 4.0, 28.0);
        let col = BAND_COLORS.get(i).copied().unwrap_or(ACCENT);
        if i == sel {
            c.fill_rrect(r, 5.0, col.with_alpha(55));
            c.stroke_rrect(r.inset(EDGE / 2.0), 5.0, EDGE, col.with_alpha(200));
        } else {
            c.fill_rrect(r, 5.0, CHIP_BG);
        }
        c.fill_circle(r.x + 11.0, r.cy(), 4.5, col);
        c.text(CHIP, r.x + 17.0, 356.5, if i == sel { INK } else { FAINT }, &format!("{}", i + 1));
        // 按钮里只有 97 px 宽：中心频率省掉 "Hz"（工具栏和信息带上都带单位），增益放不下 0.1 dB 时退回整数。
        let label = hz_label(CENTERS.get(i).copied().unwrap_or(0.0));
        let fw = c.text(CHIP_SUB, r.x + 30.0, 358.0, col.with_alpha(if i == sel { 230 } else { 140 }), &label);
        let g = at(v, GAIN_0 + i, 0);
        let mut s = db_short(g);
        if c.text_width(CHIP_GAIN, &s) > r.right() - 4.0 - (r.x + 30.0 + fw) {
            s = db_int(g);
        }
        c.text_right(CHIP_GAIN, r.right() - 4.0, 361.0, col.with_alpha(if i == sel { 235 } else { 160 }), &s);
    }

    // 选中段信息带：段号 / 形状 / 中心频率 / 增益 / Q / Dyn，右边是输出与干湿。
    let info = Rect::new(16.0, 386.0, 808.0, 26.0);
    c.fill_rrect(info, 5.0, INFO_BG);
    c.fill_rect(
        Rect::new(info.x + 3.0, info.y + 5.0, 6.0, info.h - 10.0),
        BAND_COLORS.get(sel).copied().unwrap_or(ACCENT),
    );
    c.fill_circle(31.0, info.cy(), 5.0, BAND_COLORS.get(sel).copied().unwrap_or(ACCENT));
    c.text(INFO, 42.0, 387.0, INK, &format!("BAND {band} - BELL"));
    c.text(INFO_SUB, 198.0, 388.7, FAINT, &format!("{} Hz   {gain:+.1} dB   Q {q:.2}", hz_label(hz)));
    c.text_right(TOOL_SUB, 816.0, 392.0, DIM, &format!("DYN {dyn_v}%   OUT {out_db:+.1} dB   MIX {mix_v}%"));

    // 四颗旋钮：名字（26 px）画在旋钮上方；数值（26 px）盖掉框架那行 10 px 的数值，改用同样的强调色重画。
    for (cx, name) in KNOB_LABELS {
        c.text_center(KNOB_LABEL, Rect::new(cx - 50.0, KNOB_LABEL_Y, 100.0, 32.0), FAINT, name);
    }
    for (i, &cx) in KNOB_X.iter().enumerate() {
        let k = KNOB_PARAMS.get(i).copied().unwrap_or(Q);
        let s = text(k, at(v, k, SETTINGS.get(k).map_or(0, |s| s.start)));
        let row = Rect::new(cx - 50.0, KNOB_VALUE_Y, 100.0, 24.0);
        let bg = PANEL_TOP.mix(PANEL_BOTTOM, row.cy() / SIZE.1 as f32);
        c.fill_rect(row, bg);
        c.text_center(KNOB_VALUE, row, ACCENT, &s);
    }

    // 工具条：左边名字，中间选中段读数（Pro-Q 的预设框位置），右边输出 / 干湿 / Dyn。
    // 44 px 的名字 + 20 px 的小字把 50 px 的工具条填满了：名字往上抬 7.5 px，小字贴着下缘。
    c.fill_circle(26.0, 25.0, 7.0, ACCENT);
    c.text(TITLE, 38.0, -7.5, INK, "DS PARA EQ 3");
    c.text(TOOL_SUB, 39.0, 30.0, FAINT, "DYNAMIC 8-BAND PARAMETRIC");
    let field = Rect::new(330.0, 4.0, 254.0, 42.0);
    c.fill_rrect(field, 6.0, CHIP_BG);
    c.stroke_rrect(field.inset(EDGE / 2.0), 6.0, EDGE, WELL_LINE);
    c.fill_circle(348.0, field.cy(), 5.0, BAND_COLORS.get(sel).copied().unwrap_or(ACCENT));
    c.text(INFO, 358.0, 2.7, INK, &format!("BAND {band} - BELL"));
    c.text(TOOL_SUB, 358.0, 23.6, FAINT, &format!("{} Hz  {gain:+.1} dB  Q {q:.2}", hz_label(hz)));
    c.text_right(TOOL, 808.0, 8.0, INK, &format!("OUT {out_db:+.1} dB"));
    c.text_right(TOOL_SUB, 808.0, 28.0, FAINT, &format!("MIX {mix_v}%   DYN {dyn_v}%"));
}

/// 取一个参数值；`v` 比十三个短时用默认值兜底（画的时候不该 panic）。
fn at(v: &[i32], k: usize, fallback: i32) -> i32 {
    v.get(k).copied().unwrap_or(fallback)
}

/// 插件外壳：参数存成整数，交给 [`dsp::ParaEq`] 时由它自己换算。
struct ParaEqSound {
    dsp: dsp::ParaEq,
    v: [i32; PARAMS],
}

impl Sound for ParaEqSound {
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
        self.dsp.process(left, right, &v);
    }
}

fn sound(rate: u32, v: &[i32]) -> Box<dyn Sound> {
    let mut s = ParaEqSound { dsp: dsp::ParaEq::new(f64::from(rate)), v: [0; PARAMS] };
    s.set_sample_rate(rate);
    s.v = std::array::from_fn(|i| SETTINGS.get(i).map_or(0, |s| s.start));
    s.set(v);
    Box::new(s)
}

pub struct DsParaEq3Kind;

impl Kind for DsParaEq3Kind {
    const SPEC: &'static Spec = SPEC;
    const CLAP_ID: &'static str = "org.openstudio.ds-para-eq-3";
    const CLAP_DESCRIPTION: &'static str = "DS Studio's dynamic eight-band parametric EQ";
    const CLAP_FEATURES: &'static [ClapFeature] = &[ClapFeature::AudioEffect, ClapFeature::Equalizer];
    const VST3_CLASS_ID: [u8; 16] = *b"DSStudioParaEq30";
    const VST3_SUBCATEGORIES: &[Vst3SubCategory] = &[Vst3SubCategory::Fx, Vst3SubCategory::Eq];
}

pub type DsParaEq3 = SmallFx<DsParaEq3Kind>;

#[cfg(not(feature = "linked"))]
nih_export_clap!(DsParaEq3);
#[cfg(not(feature = "linked"))]
nih_export_vst3!(DsParaEq3);
os_plugkit::linked_clap_entry!(DsParaEq3);

#[cfg(test)]
mod tests {
    use super::*;

    /// 十三个参数、二十一个控件：八个频段各有两只手（井里的节点推子 + 右侧推子列的推子，都是同一个增益参数），
    /// 其余五个参数各一个控件；每个控件都落在某个参数上，顺序也和 [`SETTINGS`] 一致。
    #[test]
    fn every_setting_has_its_controls() {
        assert_eq!(SPEC.settings.len(), PARAMS);
        assert_eq!(SPEC.controls.len(), 2 * BANDS + 1 + 4, "控件数：八个节点推子 + 八个推子列推子 + 按钮 + 四颗旋钮");

        let ids: Vec<&str> = SPEC.settings.iter().map(|s| s.id).collect();
        assert_eq!(
            ids,
            [
                "band1", "band2", "band3", "band4", "band5", "band6", "band7", "band8", "band", "q", "dyn", "output",
                "mix"
            ]
        );

        for (k, setting) in SPEC.settings.iter().enumerate() {
            let n = SPEC.controls.iter().filter(|c| c.id() == setting.id).count();
            // 增益有两只手（节点 / 推子列），其余参数一只。
            assert_eq!(n, if k < BANDS { 2 } else { 1 }, "{} 的控件数", setting.id);
            assert_eq!(SPEC.index(setting.id), Some(k), "{} 的顺序不对", setting.id);
        }
        for c in SPEC.controls {
            assert!(SPEC.index(c.id()).is_some(), "控件 {} 没有对应的参数", c.id());
        }
    }

    /// 八条节点推子在井的曲线区里、八条推子列的推子在井右侧的推子列里；频段按钮在井下面；
    /// 四颗旋钮在面板底部、名字与数值都画得下。
    #[test]
    fn controls_sit_inside_the_panel() {
        assert_eq!(SPEC.size, (840, 520));
        let mut nodes: Vec<f32> = Vec::new();
        let mut bay: Vec<f32> = Vec::new();
        for c in SPEC.controls {
            match *c {
                Control::Fader { x, top, bot, .. } => {
                    if x < BAY.x {
                        // 节点推子：轨道和节点的行程完全重合，命中区留在井里。
                        assert!(
                            (top - PLOT.y).abs() < 0.01 && (bot - PLOT.bottom()).abs() < 0.01,
                            "节点推子 {x} 的行程不对"
                        );
                        assert!(x - 11.0 >= PLOT.x && x + 11.0 <= PLOT.right(), "节点推子 {x} 的左右出了曲线区");
                        assert!(top - 8.0 >= WELL.y && bot + 8.0 <= WELL.bottom(), "节点推子 {x} 的上下出了井");
                        nodes.push(x);
                    } else {
                        // 推子列的推子：命中区在推子列里，段号与 dB 读数也在列里。
                        assert!(top - 8.0 >= BAY.y + 20.0 && bot + 8.0 <= BAY.bottom(), "推子列 {x} 的上下出了列");
                        assert!(x - 11.0 >= BAY.x && x + 11.0 <= BAY.right(), "推子列 {x} 的左右出了列");
                        bay.push(x);
                    }
                }
                Control::Segments { x0, x1, y, .. } => {
                    assert!(x0 >= WELL.x && x1 <= WELL.right(), "频段按钮的左右出了面板");
                    assert!(y >= WELL.bottom(), "频段按钮压到井上了");
                    assert!(y + 18.0 <= 382.0, "频段按钮压到选中段信息带上了");
                }
                Control::Knob { cx, cy, r, .. } => {
                    assert!(cx - r - 3.0 >= WELL.x && cx + r + 3.0 <= WELL.right() - 8.0, "旋钮 {cx} 的左右出了面板");
                    assert!(cy - r - 3.0 >= 382.0, "旋钮 {cx} 压到频段按钮了");
                    // 命中区在下、26 px 的数值再往下：都留在面板里。
                    assert!(cy + r + 22.0 <= SIZE.1 as f32, "旋钮 {cx} 的数值出了面板");
                }
                _ => panic!("Para EQ 的控件只该是推子 / 分段按钮 / 旋钮"),
            }
        }
        assert_eq!(nodes.len(), BANDS);
        assert_eq!(bay.len(), BANDS);
        nodes.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        bay.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        for pair in nodes.windows(2) {
            assert!(pair[1] - pair[0] > 22.0, "两个节点推子的命中区叠在一起：{} / {}", pair[0], pair[1]);
        }
        for pair in bay.windows(2) {
            assert!(pair[1] - pair[0] > 22.0, "两根推子列的命中区叠在一起：{} / {}", pair[0], pair[1]);
        }
    }

    /// 八个节点正好落在 63 Hz..8 kHz 的对数横坐标上（和画曲线用的是同一个 `freq_x`）。
    #[test]
    fn nodes_sit_on_their_band_centres() {
        for (i, &hz) in CENTERS.iter().enumerate() {
            let x = freq_x(hz as f32);
            let want = NODE_X.get(i).copied().unwrap_or(-1.0);
            assert!((want - x).abs() < 0.1, "band {}：节点在 {want}，中心频率在 {x}", i + 1);
            assert!(want > PLOT.x && want < PLOT.right());
        }
    }

    /// 界面文字和输入的互相换算：增益认 dB，Q 认小数，选中段认序号，Dyn / Mix 认 %，最后都夹回范围。
    #[test]
    fn text_and_parse_round_trip() {
        assert_eq!(text(0, 0), "+0.0dB");
        assert_eq!(text(2, 25), "+2.5dB");
        assert_eq!(text(7, -30), "-3.0dB");
        assert_eq!(text(OUTPUT, -120), "-12.0dB");
        assert_eq!(text(BAND, 3), "3");
        assert_eq!(text(Q, 100), "1.00");
        assert_eq!(text(Q, 800), "8.00");
        assert_eq!(text(DYN, 0), "0%");
        assert_eq!(text(MIX, 100), "100%");

        assert_eq!(parse(0, "+6.0dB"), Some(60));
        assert_eq!(parse(0, "-500"), Some(-180), "超出范围的输入夹到 +18 dB");
        assert_eq!(parse(BAND, "3"), Some(3));
        assert_eq!(parse(BAND, "99"), Some(8));
        assert_eq!(parse(Q, "1.00"), Some(100));
        assert_eq!(parse(Q, "8"), Some(800));
        assert_eq!(parse(DYN, "60%"), Some(60));
        assert_eq!(parse(MIX, "200%"), Some(100));
        assert_eq!(parse(0, "abc"), None);

        // 整个范围跑一遍：text → parse → text 不变（Q 的 771 个值也在里面）。
        for (k, s) in SETTINGS.iter().enumerate() {
            for v in s.range.0..=s.range.1 {
                let t = text(k, v);
                let back = parse(k, &t).unwrap_or_else(|| panic!("{} {v}: {t}", s.id));
                assert_eq!(back, v, "{} {v}: {t}", s.id);
                assert_eq!(text(k, back), t, "{} {v}", s.id);
            }
        }
    }

    /// 曲线固定 320 个点，横竖都落在曲线区里；20 Hz 与 20 kHz 正好是井的左右边界。
    #[test]
    fn the_curve_stays_inside_the_plot() {
        let pts = curve(&[0.0; BANDS], 1.0);
        assert_eq!(pts.len(), POINTS);
        for (x, y) in pts {
            assert!((PLOT.x - 0.5..=PLOT.right() + 0.5).contains(&x), "曲线点 x = {x} 出了井");
            assert!((PLOT.y - 0.5..=PLOT.bottom() + 0.5).contains(&y), "曲线点 y = {y} 出了井");
        }
        assert!((freq_x(20.0) - PLOT.x).abs() < 0.01);
        assert!((freq_x(20_000.0) - PLOT.right()).abs() < 0.01);
    }
}
