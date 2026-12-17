//! DS Neutron 4：照 EPSM「Neutron 4」截图重绘的通道条，面板 840×520。
//!
//! 页面：深色面板 + 橙色强调。顶部 Neutron 字标 + Stereo Out 框 + 预设框 + 小图标 + TONE / PUNCH / DISTORT / WIDTH
//! 四个宏旋钮；一排 EQ / Compressor / Transient / Exciter / Gate 页签（带各自图标，EQ 为当前页）；左边大 EQ 图
//! （dB 网格、8 个彩色编号节点、响应曲线、底部 Band 4 读数与 Q 旋钮）；右边窄条 Limiter 面板（CEILING 旋钮、
//! IN PEAK / OUT PEAK 表、Bypass 按钮、Pan / Width）。
//!
//! 页面为了在 840×520 里放下全部参数，把各模块的旋钮放在 EQ 图下方的一条 10 列模块条上：Compressor 6 个、
//! Transient 2 个、Exciter 2 个 + 类型（Tube / Tape / Warm）、Gate 4 个、HP / LP / Mix 一组；8 段增益直接是 EQ 图上
//! 那 8 个可拖动节点（竖拖改增益，整列都是命中区）；Q 旋钮在 EQ 图右下角。页签是照截图画的（当前页 EQ），
//! 所有模块的参数都在这一页上。
//!
//! EQ 图底部那行读数默认是截图里的「Band 4: 1000 Hz / 1.00 / +0.0 dB / Bell」：所有段都是 0 dB 时选 Band 4；
//! 调过增益后，读数和实心节点跟着 |增益| 最大的段走（框架没有「点了哪个节点」的回调，用这个当当前段；Q 是全局的）。
//!
//! 参数共 32 个（[`ds_kit::MAX`] 的上限），前 13 个保持 146 版旧顺序与旧 id：
//! hp、lp、eql、eqm、eqh、thresh、ratio、attack、release、transient、exciter、gate、mix；
//! 新参数追加在后面：eq2、eq3、eq5、eq6、eq7、eq_q、comp_knee、comp_makeup、trans_sustain、exc_tone、exc_type、
//! gate_range、gate_attack、gate_release、lim_ceiling、lim_bypass、punch、width、pan。
//!
//! * EQ 8 段 = 低架（60 Hz，增益 eql）+ 六段峰值（150 / 350 / 1000 / 2500 / 5000 / 9000 Hz，增益 eq2 / eq3 / eqm /
//!   eq5 / eq6 / eq7）+ 高架（12 kHz，增益 eqh）；峰值共用 Q（eq_q），HP / LP 是另外两只滤波器（hp / lp）。
//!   频点固定、形状固定、没有单独的每段开关（32 格排满；0 dB 的带在 DSP 里就是单位响应），符合任务里
//!   「8 段固定频点 + gain 每段」的简化。
//! * 顶部四个宏：TONE 就是 exc_tone（0 = 暖、50 = 平、100 = 亮，带 ±3 dB 倾斜 + 激励器高通频点）、PUNCH 是 punch
//!   （50 为中性，同时推动瞬态 attack / sustain 与压缩 make-up）、DISTORT 就是 exciter 量（激励器的驱动量）、
//!   WIDTH 就是 width（顶部按 0..100 的宏视角显示 v/2，右侧 Width 字段显示真实百分比 0..200%，同一个参数）。
//! * `transient` 是瞬态 attack（-100..100），`trans_sustain` 是瞬态 sustain；顶部 PUNCH 是它们的宏。
//! * 限幅器：ceiling（-12.0..0.0 dBFS，默认 -0.3）、bypass；立体声联动、瞬时 attack + 80 ms release，硬封顶。
//! * Mix 是整条链的干湿（干声取输入）；Pan 是平衡，Width 是 M/S 宽度。
//!
//! 参数表满 32 格后的取舍在任务允许范围内：EQ 形状固定为「低架 + 6 个峰值 + 高架」、Q 全局、每段不单独设开关；
//! 宏里的 TONE / DISTORT / WIDTH 与对应基础参数共用一个 id（顶部和模块里各有一个旋钮，两个旋钮显示同一个值），
//! 只有 PUNCH 额外占一格，这样 146 版 13 个老 id 与老工程按顺序读的状态全部保持原样。
//!
//! DSP 在本 crate 的 [`dsp`]：HP / LP + 8 段 biquad + TONE 倾斜 → 压缩（阈值 / 比率 / attack / release / knee /
//! makeup）→ 瞬态（attack / sustain，快慢包络）→ 激励器（高通 + 三种饱和曲线）→ 门（阈值 / range / attack /
//! release）→ Width / Pan → 限幅器（ceiling / bypass）→ Mix。每个参数都真的进 DSP。

mod dsp;

use std::sync::Arc;

use ds_kit::{Card, Control, Kind, Levels, Mark, Meters, Setting, SmallFx, Sound, Spec, SILENT};
use nih_plug::prelude::*;
use os_ui::{Canvas, Color, Font, Rect};

use dsp::{EqDesign, NeutronDsp};

// ---------------------------------------------------------------------------------------------------------------
// 参数下标：顺序固定（保存状态按顺序读）

const HP: usize = 0;
const LP: usize = 1;
const EQL: usize = 2;
const EQM: usize = 3;
const EQH: usize = 4;
const THRESH: usize = 5;
const RATIO: usize = 6;
const ATTACK: usize = 7;
const RELEASE: usize = 8;
const TRANSIENT: usize = 9;
const EXCITER: usize = 10;
const GATE: usize = 11;
const MIX: usize = 12;
const EQ2: usize = 13;
const EQ3: usize = 14;
const EQ5: usize = 15;
const EQ6: usize = 16;
const EQ7: usize = 17;
const EQ_Q: usize = 18;
const COMP_KNEE: usize = 19;
const COMP_MAKEUP: usize = 20;
const TRANS_SUSTAIN: usize = 21;
const EXC_TONE: usize = 22;
const EXC_TYPE: usize = 23;
const GATE_RANGE: usize = 24;
const GATE_ATTACK: usize = 25;
const GATE_RELEASE: usize = 26;
const LIM_CEILING: usize = 27;
const LIM_BYPASS: usize = 28;
const PUNCH: usize = 29;
const WIDTH: usize = 30;
const PAN: usize = 31;

/// 参数个数（[`ds_kit::MAX`] = 32 的上限，这里正好排满）。
pub(crate) const N_PARAMS: usize = 32;

/// 8 段 EQ 的固定中心频率（Hz）；第 1 段是低架、第 8 段是高架。
pub(crate) const BAND_FREQS: [f64; 8] = [60.0, 150.0, 350.0, 1000.0, 2500.0, 5000.0, 9000.0, 12000.0];

/// 8 段对应的参数 id（与 [`BAND_FREQS`] 同序）。
const BAND_IDS: [&str; 8] = ["eql", "eq2", "eq3", "eqm", "eq5", "eq6", "eq7", "eqh"];

/// 8 段对应的参数下标（与 [`BAND_FREQS`] 同序）。
const BAND_PARAMS: [usize; 8] = [EQL, EQ2, EQ3, EQM, EQ5, EQ6, EQ7, EQH];

/// 8 个节点在 EQ 图上的横坐标（与 `graph_x(BAND_FREQS)` 一致，固定不动；band 1 / 8 的频率也是固定的）。
const BAND_X: [f32; 8] = [104.0, 189.0, 267.5, 364.9, 449.9, 514.1, 568.7, 595.3];

/// 8 个节点的颜色（照截图：红橙 / 青绿 / 黄绿 / 粉 / 铜橙 / 蓝 / 紫 / 黄）。
const NODE_COLORS: [Color; 8] = [
    Color::rgb(0xD85A4A),
    Color::rgb(0x58C8B8),
    Color::rgb(0xB0D868),
    Color::rgb(0xF070B0),
    Color::rgb(0xD89058),
    Color::rgb(0x60B0D8),
    Color::rgb(0xB088E0),
    Color::rgb(0xE0C860),
];

/// 32 个设置：前 13 个是老版本的 id / 顺序 / 起始值（hp、lp、eql、eqm、eqh、thresh、ratio、attack、release、
/// transient、exciter、gate、mix），后面是新加的 19 个。
const SETTINGS: [Setting; 32] = [
    Setting { id: "hp", name: "HP Freq", range: (20, 500), start: 20, magnet: None },
    Setting { id: "lp", name: "LP Freq", range: (2000, 20000), start: 20000, magnet: None },
    Setting { id: "eql", name: "EQ Low", range: (-120, 120), start: 0, magnet: Some(0) },
    Setting { id: "eqm", name: "EQ Mid", range: (-120, 120), start: 0, magnet: Some(0) },
    Setting { id: "eqh", name: "EQ High", range: (-120, 120), start: 0, magnet: Some(0) },
    Setting { id: "thresh", name: "Comp Thresh", range: (-480, 0), start: -180, magnet: None },
    Setting { id: "ratio", name: "Comp Ratio", range: (10, 200), start: 30, magnet: None },
    Setting { id: "attack", name: "Comp Attack", range: (0, 100), start: 10, magnet: None },
    Setting { id: "release", name: "Comp Release", range: (10, 1000), start: 120, magnet: None },
    Setting { id: "transient", name: "Transient", range: (-100, 100), start: 0, magnet: Some(0) },
    Setting { id: "exciter", name: "Exciter", range: (0, 100), start: 0, magnet: Some(0) },
    Setting { id: "gate", name: "Gate Thresh", range: (-600, -100), start: -600, magnet: None },
    Setting { id: "mix", name: "Mix", range: (0, 100), start: 100, magnet: None },
    Setting { id: "eq2", name: "EQ Band 2", range: (-120, 120), start: 0, magnet: Some(0) },
    Setting { id: "eq3", name: "EQ Band 3", range: (-120, 120), start: 0, magnet: Some(0) },
    Setting { id: "eq5", name: "EQ Band 5", range: (-120, 120), start: 0, magnet: Some(0) },
    Setting { id: "eq6", name: "EQ Band 6", range: (-120, 120), start: 0, magnet: Some(0) },
    Setting { id: "eq7", name: "EQ Band 7", range: (-120, 120), start: 0, magnet: Some(0) },
    Setting { id: "eq_q", name: "EQ Q", range: (30, 800), start: 100, magnet: Some(100) },
    Setting { id: "comp_knee", name: "Comp Knee", range: (0, 24), start: 6, magnet: Some(0) },
    Setting { id: "comp_makeup", name: "Comp Makeup", range: (0, 240), start: 0, magnet: Some(0) },
    Setting { id: "trans_sustain", name: "Transient Sustain", range: (-100, 100), start: 0, magnet: Some(0) },
    Setting { id: "exc_tone", name: "Exciter Tone", range: (0, 100), start: 50, magnet: Some(50) },
    Setting { id: "exc_type", name: "Exciter Type", range: (0, 2), start: 0, magnet: None },
    Setting { id: "gate_range", name: "Gate Range", range: (-600, 0), start: -600, magnet: None },
    Setting { id: "gate_attack", name: "Gate Attack", range: (0, 100), start: 1, magnet: None },
    Setting { id: "gate_release", name: "Gate Release", range: (10, 1000), start: 80, magnet: None },
    Setting { id: "lim_ceiling", name: "Limiter Ceiling", range: (-120, 0), start: -3, magnet: Some(0) },
    Setting { id: "lim_bypass", name: "Limiter Bypass", range: (0, 1), start: 0, magnet: None },
    Setting { id: "punch", name: "Punch", range: (0, 100), start: 50, magnet: Some(50) },
    Setting { id: "width", name: "Width", range: (0, 200), start: 100, magnet: Some(100) },
    Setting { id: "pan", name: "Pan", range: (-100, 100), start: 0, magnet: Some(0) },
];

/// 起始值（`<Default>` 预设）：与 [`SETTINGS`] 的 `start` 一一对应。
const DEFAULT_VALUES: [i32; N_PARAMS] = [
    20, 20000, 0, 0, 0, -180, 30, 10, 120, 0, 0, -600, 100, // 老的 13 个
    0, 0, 0, 0, 0, 100, // eq2、eq3、eq5、eq6、eq7、eq_q
    6, 0, // comp_knee、comp_makeup
    0, // trans_sustain
    50, 0, // exc_tone、exc_type
    -600, 1, 80, // gate_range、gate_attack、gate_release
    -3, 0, // lim_ceiling、lim_bypass
    50, 100, 0, // punch、width、pan
];

/// 预设名带“(reset all)”是为了把框架的预设按钮撑宽到快占满整个预设框（点框的大部分地方都能复位）；
/// 框里显示的名字仍是截图里的 `<Default>`。
const PRESET_NAME: &str = "<Default> (reset all)";
const PRESETS: &[(&str, &[i32])] = &[(PRESET_NAME, &DEFAULT_VALUES)];

const TYPE_NAMES: &[&str] = &["Tube", "Tape", "Warm"];

// ---------------------------------------------------------------------------------------------------------------
// 版面：840×520

const SIZE: (u32, u32) = (840, 520);

/// 标题带高度。
const HEADER_H: f32 = 44.0;

/// 左边的主面板（EQ 图 + 各模块旋钮），x 6..646、y 75..476。
const MAIN: Rect = Rect::new(6.0, 75.0, 640.0, 401.0);

/// 右边的 Limiter 窄条，x 652..834、y 46..472。
const LIM: Rect = Rect::new(652.0, 46.0, 182.0, 426.0);

/// EQ 图区域（x 104..622、y 100..300），纵轴 +18..-18 dB。
const GRAPH: Rect = Rect::new(104.0, 100.0, 518.0, 200.0);
const GRAPH_DB: f32 = 18.0;
const GRAPH_LO: f64 = 60.0;
const GRAPH_HI: f64 = 16000.0;

const TAB_Y: f32 = 47.0;
const TAB_H: f32 = 24.0;
const KNOB_R: f32 = 10.0;
const ROW1_Y: f32 = 398.0;
const ROW2_Y: f32 = 447.0;
const Q_X: f32 = 596.0;
const Q_Y: f32 = 338.0;
const Q_R: f32 = 13.0;
/// 下方模块条：10 列（每列 63.6 px）的中心 x。
const COL: [f32; 10] = [39.8, 103.4, 167.0, 230.6, 294.2, 357.8, 421.4, 485.0, 548.6, 612.2];
/// 下方模块条的分区标题顶边。
const SEC_Y: f32 = 371.0;
/// 下方模块条的竖分隔线（列边界）。
const SEC_SEPS: [f32; 4] = [198.8, 262.4, 389.6, 516.8];
/// 分区标题的 x 中心。
const SEC_TITLES: [(f32, &str); 5] = [
    (103.4, "COMPRESSOR"),
    (230.6, "TRANSIENT"),
    (326.0, "EXCITER"),
    (453.2, "GATE"),
    (580.4, "FILTER / MIX"),
];

const CARDS: [Card; 1] = [Card { x0: 330.0, x1: 462.0, y0: 10.0, y1: 32.0, heading: "" }];

const CONTROLS: [Control; 42] = [
    // ---- 标题带上的四个宏（TONE / PUNCH / DISTORT / WIDTH）----
    Control::Knob { id: "exc_tone", cx: 606.0, cy: 17.0, r: 9.0, caption: "", bipolar: false },
    Control::Knob { id: "punch", cx: 654.0, cy: 17.0, r: 9.0, caption: "", bipolar: false },
    Control::Knob { id: "exciter", cx: 706.0, cy: 17.0, r: 9.0, caption: "", bipolar: false },
    Control::Knob { id: "width", cx: 758.0, cy: 17.0, r: 9.0, caption: "", bipolar: false },
    // ---- EQ 图的 8 个节点（竖拖改该段增益；画面由 paint 自绘）----
    Control::Fader { id: BAND_IDS[0], x: BAND_X[0], top: 100.0, bot: 300.0, label: "", col: ACCENT, bipolar: true, marks: &[] },
    Control::Fader { id: BAND_IDS[1], x: BAND_X[1], top: 100.0, bot: 300.0, label: "", col: ACCENT, bipolar: true, marks: &[] },
    Control::Fader { id: BAND_IDS[2], x: BAND_X[2], top: 100.0, bot: 300.0, label: "", col: ACCENT, bipolar: true, marks: &[] },
    Control::Fader { id: BAND_IDS[3], x: BAND_X[3], top: 100.0, bot: 300.0, label: "", col: ACCENT, bipolar: true, marks: &[] },
    Control::Fader { id: BAND_IDS[4], x: BAND_X[4], top: 100.0, bot: 300.0, label: "", col: ACCENT, bipolar: true, marks: &[] },
    Control::Fader { id: BAND_IDS[5], x: BAND_X[5], top: 100.0, bot: 300.0, label: "", col: ACCENT, bipolar: true, marks: &[] },
    Control::Fader { id: BAND_IDS[6], x: BAND_X[6], top: 100.0, bot: 300.0, label: "", col: ACCENT, bipolar: true, marks: &[] },
    Control::Fader { id: BAND_IDS[7], x: BAND_X[7], top: 100.0, bot: 300.0, label: "", col: ACCENT, bipolar: true, marks: &[] },
    // ---- EQ 图底行：Q 旋钮 ----
    Control::Knob { id: "eq_q", cx: Q_X, cy: Q_Y, r: Q_R, caption: "", bipolar: false },
    // ---- Compressor（6）----
    Control::Knob { id: "thresh", cx: COL[0], cy: ROW1_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "ratio", cx: COL[1], cy: ROW1_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "attack", cx: COL[2], cy: ROW1_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "release", cx: COL[0], cy: ROW2_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "comp_knee", cx: COL[1], cy: ROW2_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "comp_makeup", cx: COL[2], cy: ROW2_Y, r: KNOB_R, caption: "", bipolar: false },
    // ---- Transient（2）----
    Control::Knob { id: "transient", cx: COL[3], cy: ROW1_Y, r: KNOB_R, caption: "", bipolar: true },
    Control::Knob { id: "trans_sustain", cx: COL[3], cy: ROW2_Y, r: KNOB_R, caption: "", bipolar: true },
    // ---- Exciter（Amount / Tone + Type）----
    Control::Knob { id: "exciter", cx: COL[4], cy: ROW1_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "exc_tone", cx: COL[5], cy: ROW1_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Segments { id: "exc_type", x0: 265.0, x1: 387.0, y: 438.0, names: TYPE_NAMES },
    // ---- Gate（4）----
    Control::Knob { id: "gate", cx: COL[6], cy: ROW1_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "gate_range", cx: COL[7], cy: ROW1_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "gate_attack", cx: COL[6], cy: ROW2_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "gate_release", cx: COL[7], cy: ROW2_Y, r: KNOB_R, caption: "", bipolar: false },
    // ---- HP / LP 滤波器与 Mix（放在下面模块条的最右一组）----
    Control::Knob { id: "hp", cx: COL[8], cy: ROW1_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "lp", cx: COL[9], cy: ROW1_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "mix", cx: 580.4, cy: ROW2_Y, r: KNOB_R, caption: "", bipolar: false },
    // ---- Limiter 窄条：CEILING、Bypass（4 个可点区都切同一个开关）、Pan、Width ----
    Control::Knob { id: "lim_ceiling", cx: 742.0, cy: 101.0, r: 13.0, caption: "", bipolar: false },
    Control::Shape { id: "lim_bypass", cx: 684.0, cy: 409.0 },
    Control::Shape { id: "lim_bypass", cx: 724.0, cy: 409.0 },
    Control::Shape { id: "lim_bypass", cx: 764.0, cy: 409.0 },
    Control::Shape { id: "lim_bypass", cx: 804.0, cy: 409.0 },
    Control::Knob { id: "pan", cx: 676.0, cy: 459.0, r: 9.0, caption: "", bipolar: true },
    Control::Knob { id: "pan", cx: 700.0, cy: 459.0, r: 9.0, caption: "", bipolar: true },
    Control::Knob { id: "pan", cx: 724.0, cy: 459.0, r: 9.0, caption: "", bipolar: true },
    Control::Knob { id: "width", cx: 760.0, cy: 459.0, r: 9.0, caption: "", bipolar: false },
    Control::Knob { id: "width", cx: 784.0, cy: 459.0, r: 9.0, caption: "", bipolar: false },
    Control::Knob { id: "width", cx: 808.0, cy: 459.0, r: 9.0, caption: "", bipolar: false },
];

// ---------------------------------------------------------------------------------------------------------------
// 配色

const APP_BG: Color = Color::rgb(0x0B0C10);
const HEADER_BG: Color = Color::rgb(0x2D313D);
const TABS_BG: Color = Color::rgb(0x282C37);
const TAB_FILL: Color = Color::rgb(0x2D313D);
const TAB_ON: Color = Color::rgb(0x353944);
const TAB_LINE: Color = Color::rgb(0x3A3F4B);
const PANEL_BG: Color = Color::rgb(0x0B0C10);
const PANEL_LINE: Color = Color::rgb(0x1D2028);
const LIM_BG: Color = Color::rgb(0x242832);
const LIM_LINE: Color = Color::rgb(0x3A3F4B);
const LIM_FIELD: Color = Color::rgb(0x1A1E27);
const ACCENT: Color = Color::rgb(0xF88818);
const ACCENT_HI: Color = Color::rgb(0xFFB35A);
const INK: Color = Color::rgb(0xE6E8ED);
const VALUE_INK: Color = Color::rgb(0xDDE0E7);
const LABEL_INK: Color = Color::rgb(0xAEB4BF);
const DIM: Color = Color::rgb(0x8A8F9A);
const FAINT: Color = Color::rgb(0x6F7480);
const FIELD_BG: Color = Color::rgb(0x1B1F28);
const FIELD_LINE: Color = Color::rgb(0x363B47);
const GRID: Color = Color::rgb(0x25272E);
const ZERO_LINE: Color = Color::rgb(0x3C3F47);
const CURVE: Color = Color::rgb(0xF1F2F5);
const METER_TRACK: Color = Color::rgb(0x10131A);
const METER_CAP: Color = Color::rgb(0x8A8D93);
const ICON: Color = Color::rgb(0xB9BEC8);
const READOUT_INK: Color = Color::rgb(0xE7D6B9);
const SEP: Color = Color::rgb(0x1E2128);
const SOFT_WHITE: Color = Color::rgb(0xD5D8DE);

// 字标与字号（840 宽，按截图 1850 宽约 0.45 倍缩放；框架旋钮值用 10 号粗体，这里自绘的标签 7 号）
const TITLE: Font = Font::new(16).bold();
const TAB_FONT: Font = Font::new(8).bold();
const MACRO_LABEL: Font = Font::new(7).bold();
const SMALL: Font = Font::new(7);
const SMALL_B: Font = Font::new(7).bold();
const FIELD_TEXT: Font = Font::new(8);
const FIELD_BOLD: Font = Font::new(8).bold();
const SECTION: Font = Font::new(7).bold();
const READOUT: Font = Font::new(8).bold();
const LIM_TITLE: Font = Font::new(9).bold();
const BTN_FONT: Font = Font::new(9).bold();
const VALUE_FONT: Font = Font::new(10).bold();
const NODE_FONT: Font = Font::new(6).bold();
const HINT_FONT: Font = Font::new(7);
const FOOTER_FONT: Font = Font::new(7);

// ---------------------------------------------------------------------------------------------------------------
// 文字与解析

fn hz_text(v: i32) -> String {
    if v >= 1000 && v % 100 == 0 {
        format!("{:.1}kHz", v as f32 / 1000.0)
    } else {
        format!("{v}Hz")
    }
}

/// 一位小数的带符号 dB（0 写作 0.0）。
fn signed_db(v: i32, unit: &str) -> String {
    if v == 0 {
        format!("0.0 {unit}")
    } else {
        format!("{:+.1} {unit}", v as f32 / 10.0)
    }
}

fn signed_int(v: i32) -> String {
    if v > 0 {
        format!("+{v}")
    } else {
        format!("{v}")
    }
}

fn pan_text(v: i32) -> String {
    match v {
        0 => "C".to_string(),
        v if v < 0 => format!("L{}", -v),
        v => format!("R{v}"),
    }
}

/// 一个设置的显示值。
fn text(setting: usize, v: i32) -> String {
    match setting {
        HP | LP => hz_text(v),
        EQL | EQM | EQH | EQ2 | EQ3 | EQ5 | EQ6 | EQ7 | THRESH | COMP_MAKEUP | GATE | GATE_RANGE => signed_db(v, "dB"),
        RATIO => format!("{:.1}:1", v as f32 / 10.0),
        ATTACK | RELEASE | GATE_ATTACK | GATE_RELEASE => format!("{v}ms"),
        TRANSIENT | TRANS_SUSTAIN => signed_int(v),
        EXCITER | EXC_TONE | PUNCH => format!("{v}"),
        MIX => format!("{v}%"),
        EQ_Q => format!("{:.2}", v as f32 / 100.0),
        COMP_KNEE => format!("{v} dB"),
        EXC_TYPE => TYPE_NAMES.get(v.clamp(0, 2) as usize).copied().unwrap_or("Tube").to_string(),
        LIM_CEILING => signed_db(v, "dBFS"),
        LIM_BYPASS => if v == 0 { "Active".to_string() } else { "Bypass".to_string() },
        WIDTH => format!("{v}%"),
        PAN => pan_text(v),
        _ => format!("{v}"),
    }
}

/// 把显示值读回整数（认单位与大小写；认不出的返回 None）。
fn parse(setting: usize, s: &str) -> Option<i32> {
    let trimmed = s.trim();
    let low = trimmed.to_ascii_lowercase();
    let Some(setting_def) = SETTINGS.get(setting) else { return None };
    let (lo, hi) = setting_def.range;

    if setting == EXC_TYPE {
        if let Ok(n) = trimmed.parse::<i32>() {
            return Some(n.clamp(lo, hi));
        }
        if low.is_empty() {
            return None;
        }
        return TYPE_NAMES
            .iter()
            .position(|n| {
                let n = n.to_ascii_lowercase();
                low.starts_with(&n) || n.starts_with(&low)
            })
            .map(|i| i as i32);
    }
    if setting == LIM_BYPASS {
        return match low.as_str() {
            "active" | "off" | "0" | "no" | "false" => Some(0),
            "bypass" | "on" | "1" | "yes" | "true" => Some(1),
            _ => None,
        };
    }
    if setting == PAN {
        if low == "c" || low == "center" {
            return Some(0);
        }
        let (sign, rest) = if let Some(r) = low.strip_prefix('l') {
            (-1.0, r)
        } else if let Some(r) = low.strip_prefix('r') {
            (1.0, r)
        } else {
            (1.0, low.as_str())
        };
        let rest = rest.trim_start_matches([' ', ':']).trim().trim_end_matches('%');
        let x: f64 = rest.parse().ok()?;
        if !x.is_finite() {
            return None;
        }
        return Some(((sign * x).round() as i32).clamp(lo, hi));
    }

    // 先认单位（多字母优先），再是纯数字。
    let (num, unit) = if let Some(n) = low.strip_suffix("dbfs") {
        (trimmed.get(..n.len())?, "dbfs")
    } else if let Some(n) = low.strip_suffix("db") {
        (trimmed.get(..n.len())?, "db")
    } else if let Some(n) = low.strip_suffix("ms") {
        (trimmed.get(..n.len())?, "ms")
    } else if let Some(n) = low.strip_suffix("khz") {
        (trimmed.get(..n.len())?, "khz")
    } else if let Some(n) = low.strip_suffix("hz") {
        (trimmed.get(..n.len())?, "hz")
    } else if let Some(n) = low.strip_suffix(":1") {
        (trimmed.get(..n.len())?, ":1")
    } else if let Some(n) = low.strip_suffix('%') {
        (trimmed.get(..n.len())?, "%")
    } else {
        (trimmed, "")
    };
    let x: f64 = num.trim().parse().ok()?;
    if !x.is_finite() {
        return None;
    }
    let value = match setting {
        HP | LP => {
            if unit == "khz" {
                x * 1000.0
            } else {
                x
            }
        }
        EQL | EQM | EQH | EQ2 | EQ3 | EQ5 | EQ6 | EQ7 | THRESH | COMP_MAKEUP | GATE | GATE_RANGE | LIM_CEILING | RATIO => {
            x * 10.0
        }
        EQ_Q => x * 100.0,
        _ => x,
    };
    Some((value.round() as i32).clamp(lo, hi))
}

fn val(v: &[i32], i: usize) -> i32 {
    v.get(i).copied().unwrap_or(SETTINGS[i].start)
}

// ---------------------------------------------------------------------------------------------------------------
// 声音包装：把参数交给 DSP，并把峰值 / 限幅器 GR 写进表

fn peak_db(left: &[f32], right: &[f32]) -> f32 {
    let peak = left.iter().chain(right.iter()).fold(0.0f32, |m, &s| if s.is_finite() { m.max(s.abs()) } else { m });
    if peak > 0.0 {
        (20.0 * peak.log10()).max(SILENT)
    } else {
        SILENT
    }
}

struct NeutronSound {
    dsp: NeutronDsp,
    v: [i32; N_PARAMS],
    meters: Option<Arc<Meters>>,
}

impl Sound for NeutronSound {
    fn set(&mut self, v: &[i32]) {
        for (i, slot) in self.v.iter_mut().enumerate() {
            if let Some(x) = v.get(i) {
                *slot = *x;
            }
        }
        self.dsp.set(&self.v);
    }

    fn set_sample_rate(&mut self, rate: u32) {
        self.dsp.set_sample_rate(rate);
    }

    fn reset(&mut self) {
        self.dsp.reset();
    }

    fn set_meters(&mut self, meters: Arc<Meters>) {
        self.meters = Some(meters);
    }

    fn process(&mut self, left: &mut [f32], right: &mut [f32]) {
        let n = left.len().min(right.len());
        let input = peak_db(&left[..n], &right[..n]);
        self.dsp.process(left, right);
        let output = peak_db(&left[..n], &right[..n]);
        if let Some(m) = &self.meters {
            // gr = 压缩器的 GR（dB，正数）；band_gr[0] 借来放限幅器的 GR（界面右侧表底下的读数）。
            m.set(self.dsp.comp_gr() as f32, input, output);
            m.set_bands([self.dsp.lim_gr() as f32, 0.0, 0.0], [0.0; 3]);
        }
    }
}

fn sound(rate: u32, v: &[i32]) -> Box<dyn Sound> {
    let s = NeutronSound {
        dsp: NeutronDsp::new(f64::from(rate), v),
        v: std::array::from_fn(|i| v.get(i).copied().unwrap_or(SETTINGS[i].start)),
        meters: None,
    };
    Box::new(s)
}

// ---------------------------------------------------------------------------------------------------------------
// 描述

pub const SPEC: &Spec = &Spec {
    name: "DS Neutron 4",
    word: "NEUTRON 4",
    about: "DS Studio's Neutron 4 channel strip",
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
    mark: Mark { x: 834.0, y: 512.0, anchor: 1.0, stacked: false },
    hint: None,
    labels: &[],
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

// ---------------------------------------------------------------------------------------------------------------
// 绘制：底色 / 面板

fn backdrop(c: &mut Canvas, panel: Rect) {
    c.fill_rect(panel, APP_BG);
    // 标题带与页签条
    c.fill_rect(Rect::new(0.0, 0.0, panel.w, HEADER_H), HEADER_BG);
    c.fill_rect(Rect::new(0.0, HEADER_H, 646.0, 75.0 - HEADER_H), TABS_BG);
    // 主面板与右侧 Limiter 条
    c.fill_rrect(MAIN, 7.0, PANEL_BG);
    c.stroke_rrect(MAIN.inset(0.5), 7.0, 1.0, PANEL_LINE);
    c.fill_rrect(LIM, 7.0, LIM_BG);
    c.stroke_rrect(LIM.inset(0.5), 7.0, 1.0, LIM_LINE);
}

/// 居中画一行字（`y` 是字格顶边）。
fn centered(c: &mut Canvas, f: Font, cx: f32, y: f32, col: Color, s: &str) {
    let w = c.text_width(f, s);
    c.text(f, (cx - w / 2.0).round(), y, col, s);
}

/// 在框架旋钮下面画自己的数值（白色），并盖掉框架用强调色画的同一个值。
///
/// 框架的旋钮值固定画在 `cy + r + 6`、字号 10 粗体、宽 100 居中；这里用同样的字体盖住再写一遍，
/// 让数值和截图一样是浅灰而不是橙色（旋钮弧线仍是橙色）。
fn knob_value(c: &mut Canvas, cx: f32, cy: f32, r: f32, bg: Color, s: &str) {
    let lh = c.line_height(VALUE_FONT);
    let top = cy + r + 6.0;
    let w = c.text_width(VALUE_FONT, s);
    c.fill_rect(Rect::new((cx - w / 2.0).floor() - 2.0, top - 2.0, w + 4.0, lh + 4.0), bg);
    c.text(VALUE_FONT, (cx - w / 2.0).round(), top, VALUE_INK, s);
}

// ---------------------------------------------------------------------------------------------------------------
// 绘制：标题带与页签

fn draw_power(c: &mut Canvas, cx: f32, cy: f32, col: Color) {
    c.stroke_circle(cx, cy, 4.4, 1.5, col);
    c.line(cx, cy - 6.0, cx, cy - 1.2, 1.5, col);
}

fn draw_tab_icon(c: &mut Canvas, kind: usize, cx: f32, cy: f32, col: Color) {
    match kind {
        0 => {
            // EQ：中间一个尖峰
            c.polyline(
                &[(cx - 6.0, cy + 3.0), (cx - 3.0, cy + 3.0), (cx - 3.0, cy), (cx, cy - 4.5), (cx + 3.0, cy), (cx + 3.0, cy + 3.0), (cx + 6.0, cy + 3.0)],
                1.2,
                col,
            );
        }
        1 => {
            // Compressor：抬起来的折线
            c.polyline(&[(cx - 6.0, cy + 3.0), (cx - 2.0, cy + 0.5), (cx + 1.5, cy - 3.5), (cx + 6.0, cy - 3.5)], 1.2, col);
        }
        2 => {
            // Transient：一根尖刺
            c.polyline(
                &[(cx - 6.0, cy + 3.0), (cx - 2.0, cy + 3.0), (cx - 2.0, cy - 2.5), (cx, cy - 4.5), (cx + 2.0, cy - 2.5), (cx + 2.0, cy + 3.0), (cx + 6.0, cy + 3.0)],
                1.2,
                col,
            );
        }
        3 => {
            // Exciter：星芒
            for (dx, dy) in [(6.0, 0.0), (0.0, 6.0), (4.2, 4.2), (4.2, -4.2)] {
                c.line(cx - dx, cy - dy, cx + dx, cy + dy, 1.2, col);
            }
        }
        _ => {
            // Gate：台阶
            c.polyline(&[(cx - 6.0, cy + 3.0), (cx - 2.0, cy + 3.0), (cx - 2.0, cy - 3.0), (cx + 6.0, cy - 3.0)], 1.2, col);
        }
    }
}

fn draw_tabs(c: &mut Canvas) {
    let tabs: [(&str, f32, f32); 5] = [("EQ", 6.0, 112.0), ("Compressor", 119.0, 252.0), ("Transient", 259.0, 378.0), ("Exciter", 385.0, 508.0), ("Gate", 515.0, 644.0)];
    for (i, (name, x0, x1)) in tabs.iter().enumerate() {
        let active = i == 0;
        let r = Rect::new(*x0, TAB_Y, *x1 - *x0, TAB_H);
        c.fill_rrect(r, 5.0, if active { TAB_ON } else { TAB_FILL });
        c.stroke_rrect(r.inset(0.75), 5.0, if active { 1.5 } else { 1.0 }, if active { ACCENT } else { TAB_LINE });
        let cy = TAB_Y + TAB_H / 2.0;
        draw_power(c, x0 + 14.0, cy, ACCENT);
        c.text_mid(TAB_FONT, x0 + 25.0, cy + 0.5, if active { ACCENT } else { SOFT_WHITE }, name);
        draw_tab_icon(c, i, x1 - 16.0, cy, if active { ICON } else { Color::rgb(0xAEB3BD) });
    }
}

fn chevron_button(c: &mut Canvas, r: Rect, right: bool, col: Color) {
    c.fill_rrect(r, 5.0, FIELD_BG);
    c.stroke_rrect(r.inset(0.5), 5.0, 1.0, FIELD_LINE);
    let (cx, cy) = (r.cx(), r.cy());
    let d = if right { 1.0 } else { -1.0 };
    c.polyline(&[(cx - 2.4 * d, cy - 4.0), (cx + 2.4 * d, cy), (cx - 2.4 * d, cy + 4.0)], 1.5, col);
}

fn draw_orb(c: &mut Canvas, cx: f32, cy: f32) {
    c.fill_circle(cx, cy, 9.0, Color::rgb(0x2D4FD0));
    c.fill_circle(cx - 2.0, cy - 2.0, 6.0, Color::rgb(0x4F75F2));
    c.fill_circle(cx - 3.2, cy - 3.2, 3.2, Color::rgb(0x7C9BFF));
    c.arc(cx, cy, 8.2, -0.65, 1.25, 1.6, ACCENT);
    c.fill_circle(cx + 5.6, cy - 7.6, 1.1, INK);
    c.fill_circle(cx - 6.8, cy + 6.2, 1.0, INK);
}

fn draw_graph_icon(c: &mut Canvas, cx: f32, cy: f32) {
    c.polyline(
        &[(cx - 9.0, cy + 3.0), (cx - 6.0, cy - 3.0), (cx - 2.0, cy + 2.5), (cx + 2.0, cy - 4.0), (cx + 6.0, cy + 1.5), (cx + 9.0, cy - 2.0)],
        1.2,
        DIM,
    );
}

fn draw_header(c: &mut Canvas, v: &[i32]) {
    // 盖掉框架画的预设卡片 / 预设按钮、以及宏旋钮下面的橙色数值
    c.fill_rect(Rect::new(324.0, 4.0, 144.0, 31.0), HEADER_BG);
    c.fill_rect(Rect::new(586.0, 31.0, 246.0, 13.0), HEADER_BG);

    // Neutron 字标左侧的橙色点簇
    let dots: [(f32, f32, f32, Color); 10] = [
        (20.0, 10.5, 1.3, ACCENT),
        (13.5, 14.0, 1.5, ACCENT_HI),
        (26.5, 13.0, 1.6, Color::rgb(0xFFC07A)),
        (10.5, 19.5, 1.4, ACCENT),
        (18.0, 19.0, 1.2, Color::rgb(0xFFD24A)),
        (27.0, 21.0, 1.5, Color::rgb(0xFFC07A)),
        (14.0, 26.0, 1.5, ACCENT_HI),
        (21.5, 27.5, 1.4, ACCENT),
        (29.5, 27.0, 1.2, ACCENT),
        (22.0, 14.5, 1.1, ACCENT),
    ];
    for (x, y, r, col) in dots {
        c.fill_circle(x, y, r, col);
    }
    c.text(TITLE, 36.0, 6.0, INK, "Neutron");

    // Stereo Out 框
    let so = Rect::new(122.0, 9.0, 104.0, 24.0);
    c.fill_rrect(so, 5.0, FIELD_BG);
    c.stroke_rrect(so.inset(0.5), 5.0, 1.0, FIELD_LINE);
    c.text_mid(FIELD_TEXT, 132.0, so.cy(), SOFT_WHITE, "Stereo Out");
    c.icon_stroke(&os_ui::tabler::PENCIL, Rect::new(208.0, 15.0, 12.0, 12.0), DIM, 1.2);

    draw_orb(c, 244.0, 21.0);

    // 四宫格图标
    for (dx, dy) in [(0.0, 0.0), (7.0, 0.0), (0.0, 7.0), (7.0, 7.0)] {
        c.fill_rrect(Rect::new(264.0 + dx, 15.0 + dy, 5.0, 5.0), 1.0, ICON);
    }

    // 预设框左右的箭头
    chevron_button(c, Rect::new(298.0, 9.0, 22.0, 24.0), false, DIM);
    chevron_button(c, Rect::new(470.0, 9.0, 22.0, 24.0), true, DIM);

    // 预设框：按钮本身由框架画（被上面盖住），这里画截图里的框和当前预设名
    let pf = Rect::new(328.0, 9.0, 136.0, 24.0);
    c.fill_rrect(pf, 5.0, FIELD_BG);
    c.stroke_rrect(pf.inset(0.5), 5.0, 1.0, FIELD_LINE);
    let is_default = PRESETS.iter().any(|(_, vals)| vals.iter().enumerate().all(|(k, &x)| val(v, k) == x));
    if is_default {
        c.text_center(FIELD_BOLD, pf, ACCENT, "<Default>");
    } else {
        c.text_center(FIELD_BOLD, pf, INK, "Custom");
    }

    // 小图标：心、时钟、闪电、齿轮、问号
    let (hx, hy) = (500.0, 21.0);
    c.fill_circle(hx - 2.0, hy - 1.0, 2.2, DIM);
    c.fill_circle(hx + 2.0, hy - 1.0, 2.2, DIM);
    c.fill_polygon(&[(hx - 4.1, hy + 0.2), (hx + 4.1, hy + 0.2), (hx, hy + 4.2)], DIM);
    c.icon_stroke(&os_ui::tabler::STOPWATCH, Rect::new(514.0, 15.0, 11.0, 11.0), DIM, 1.2);
    c.fill_polygon(&[(541.0, 14.5), (535.5, 22.0), (540.0, 22.0), (538.5, 28.0), (546.0, 19.5), (541.0, 19.5)], DIM);
    c.icon_stroke(&os_ui::tabler::SETTINGS, Rect::new(553.0, 15.0, 11.0, 11.0), DIM, 1.2);
    c.text_center(SMALL_B, Rect::new(568.0, 13.0, 14.0, 16.0), DIM, "?");

    // 四个宏：名字在上，数值在下（数值照截图用浅灰）
    let macros: [(&str, f32, String); 4] = [
        ("TONE", 606.0, format!("{}", val(v, EXC_TONE))),
        ("PUNCH", 654.0, format!("{}", val(v, PUNCH))),
        ("DISTORT", 706.0, format!("{}", val(v, EXCITER))),
        ("WIDTH", 758.0, format!("{}", (val(v, WIDTH) as f32 / 2.0).round() as i32)),
    ];
    for (name, cx, value) in macros {
        centered(c, MACRO_LABEL, cx, 0.0, LABEL_INK, name);
        c.text_center(VALUE_FONT, Rect::new(cx - 50.0, 32.0, 100.0, 11.0), VALUE_INK, &value);
    }
    draw_graph_icon(c, 802.0, 21.0);
}

// ---------------------------------------------------------------------------------------------------------------
// 绘制：EQ 图、读数、下方各模块

fn graph_x(f: f64) -> f32 {
    let t = (f / GRAPH_LO).ln() / (GRAPH_HI / GRAPH_LO).ln();
    GRAPH.x + t as f32 * GRAPH.w
}

fn graph_y(db: f32) -> f32 {
    GRAPH.y + (GRAPH_DB - db) / (2.0 * GRAPH_DB) * GRAPH.h
}

fn draw_eq_curve_grid(c: &mut Canvas) {
    // 横向网格（每 6 dB 一条），0 dB 线略亮一点
    for db in [18.0f32, 12.0, 6.0, 0.0, -6.0, -12.0, -18.0] {
        let y = graph_y(db).round();
        c.fill_rect(Rect::new(GRAPH.x, y, GRAPH.w, 1.0), if db == 0.0 { ZERO_LINE } else { GRID });
    }
    // 纵向网格（60 Hz .. 16 kHz）
    for f in [60.0f64, 100.0, 300.0, 600.0, 1000.0, 3000.0, 6000.0, 10000.0, 16000.0] {
        let x = graph_x(f).round();
        c.fill_rect(Rect::new(x, GRAPH.y, 1.0, GRAPH.h), GRID);
    }
    // 左右两边的 dB 标注
    c.text(SMALL, 20.0, GRAPH.y, DIM, "dB");
    c.text_right(SMALL, 46.0, graph_y(12.0) - 4.0, DIM, "+12");
    c.text_right(SMALL, 46.0, graph_y(0.0) - 4.0, DIM, "0");
    c.text_right(SMALL, 46.0, graph_y(-12.0) - 4.0, DIM, "-12");
    c.text(SMALL, 630.0, GRAPH.y, DIM, "dB");
    for (db, s) in [(12.0f32, "12"), (6.0, "6"), (0.0, "0"), (-6.0, "-6"), (-12.0, "-12"), (-18.0, "-18")] {
        c.text(SMALL, 630.0, graph_y(db) - 4.0, DIM, s);
    }
    // 横轴的频率刻度
    let ticks: [(f64, &str); 8] = [
        (60.0, "60 Hz"),
        (100.0, "100 Hz"),
        (300.0, "300 Hz"),
        (600.0, "600 Hz"),
        (1000.0, "1.0 kHz"),
        (3000.0, "3.0 kHz"),
        (6000.0, "6.0 kHz"),
        (10000.0, "10.0 kHz"),
    ];
    for (f, s) in ticks {
        centered(c, SMALL, graph_x(f), GRAPH.bottom() + 4.0, DIM, s);
    }
}

/// 当前段：所有增益为 0 时是截图里的第 4 段；否则取 |增益| 最大的段（并列时仍是第 4 段优先）。
fn selected_band(v: &[i32]) -> usize {
    let mut sel = 3usize;
    let mut best = val(v, BAND_PARAMS[3]).abs();
    for (i, &param) in BAND_PARAMS.iter().enumerate() {
        let g = val(v, param).abs();
        if g > best {
            best = g;
            sel = i;
        }
    }
    sel
}

fn draw_eq_panel(c: &mut Canvas, v: &[i32]) {
    // 先把框架画在 8 个可拖列上的推子（轨道、手柄、填充）整块盖掉，再自己画节点；命中区仍由这些 Fader 提供。
    c.fill_rect(Rect::new(8.0, 94.0, 636.0, 218.0), PANEL_BG);

    // 图上方的一行：Soft Saturation / Masking / Learn / 提示
    c.text(FIELD_TEXT, 16.0, 82.0, Color::rgb(0xC9CDD5), "Soft Saturation");
    c.fill_rect(Rect::new(120.0, 80.0, 1.0, 13.0), SEP);
    c.polyline(&[(130.0, 90.0), (133.0, 85.5), (136.0, 90.0), (139.0, 85.5), (142.0, 90.0)], 1.1, Color::rgb(0xC9CDD5));
    c.text(FIELD_TEXT, 146.0, 82.0, Color::rgb(0xC9CDD5), "Masking");
    let none = Rect::new(194.0, 79.0, 50.0, 14.0);
    c.fill_rrect(none, 3.0, FIELD_BG);
    c.stroke_rrect(none.inset(0.5), 3.0, 1.0, FIELD_LINE);
    c.text_center(SMALL, none.inset(4.0), INK, "None");
    c.fill_polygon(&[(none.right() - 12.0, none.cy() - 1.5), (none.right() - 6.0, none.cy() - 1.5), (none.right() - 9.0, none.cy() + 2.0)], DIM);
    c.fill_rect(Rect::new(252.0, 80.0, 1.0, 13.0), SEP);
    c.text(FIELD_TEXT, 260.0, 82.0, Color::rgb(0xC9CDD5), "Learn");
    c.icon_stroke(&os_ui::tabler::ROTATE_CLOCKWISE_2, Rect::new(288.0, 79.0, 13.0, 13.0), Color::rgb(0xC9CDD5), 1.2);
    c.text_right(HINT_FONT, 636.0, 83.0, FAINT, "drag node - freq + gain - wheel - Q - right-click - shape");

    // 网格与标注
    draw_eq_curve_grid(c);

    // 整条 EQ 的频响曲线（和 DSP 用同一组系数）
    let design = EqDesign::new(48000.0, v);
    let mut pts: Vec<(f32, f32)> = Vec::with_capacity(121);
    for i in 0..=120 {
        let t = i as f64 / 120.0;
        let f = GRAPH_LO * (GRAPH_HI / GRAPH_LO).powf(t);
        let db = design.response_db(48000.0, f) as f32;
        pts.push((graph_x(f), graph_y(db.clamp(-GRAPH_DB, GRAPH_DB))));
    }
    c.polyline(&pts, 1.2, CURVE);

    // 选中段：默认（所有增益为 0）是截图里的 Band 4；某个 band 的 |增益| 最大时，读数与实心节点跟着它走
    // （点节点无法被框架回调，所以用「增益最大的段」当当前段；Q 是全局的）。
    let sel = selected_band(v);

    // 8 个节点：0 dB 线以上/以下按增益移动，水平位置固定（freq 固定，拖节点只改增益）
    let zero_y = graph_y(0.0);
    for (i, &param) in BAND_PARAMS.iter().enumerate() {
        let x = BAND_X[i];
        let db = (val(v, param) as f32 / 10.0).clamp(-12.0, 12.0);
        let y = graph_y(db);
        let col = NODE_COLORS[i];
        if (y - zero_y).abs() > 0.5 {
            c.line(x, zero_y, x, y, 1.2, col.with_alpha(150));
        }
    }
    for (i, &param) in BAND_PARAMS.iter().enumerate() {
        let x = BAND_X[i];
        let db = (val(v, param) as f32 / 10.0).clamp(-12.0, 12.0);
        let y = graph_y(db);
        let col = NODE_COLORS[i];
        let num = (i + 1).to_string();
        let r = Rect::new(x - 5.0, y - 5.0, 10.0, 10.0);
        if i == sel {
            // 选中的段用实心节点（照截图里实心的 4 号）
            c.fill_circle(x, y, 5.0, col);
            c.text_center(NODE_FONT, r, Color::rgb(0x151016), &num);
        } else {
            c.fill_circle(x, y, 5.0, Color::rgb(0x0E1015));
            c.stroke_circle(x, y, 5.0, 1.7, col);
            c.text_center(NODE_FONT, r, col, &num);
        }
    }

    // 选中段的读数（默认就是截图里的 Band 4: 1000 Hz / 1.00 / +0.0 dB / Bell）
    let q = text(EQ_Q, val(v, EQ_Q));
    let gain = format!("{:+.1} dB", val(v, BAND_PARAMS[sel]) as f32 / 10.0);
    let shape = match sel {
        0 => "Low Shelf",
        7 => "High Shelf",
        _ => "Bell",
    };
    c.text(
        READOUT,
        16.0,
        314.0,
        READOUT_INK,
        &format!("Band {}: {:.0} Hz / {q} / {gain} / {shape}", sel + 1, BAND_FREQS[sel]),
    );

    // Q 旋钮上面的小读数（选中段的增益）
    let g = val(v, BAND_PARAMS[sel]);
    let gl = if g == 0 { "0".to_string() } else { format!("{:+.1}", g as f32 / 10.0) };
    c.text_center(FIELD_BOLD, Rect::new(Q_X - 30.0, 313.0, 60.0, 11.0), VALUE_INK, &gl);
    knob_value(c, Q_X, Q_Y, Q_R, PANEL_BG, &q);

    // 下方模块条：一条竖线 + 五个分区标题（COMPRESSOR / TRANSIENT / EXCITER / GATE / FILTER / MIX）
    // 横线在 Q 旋钮的数值左边收住，不穿过右下角的 1.00。
    c.fill_rect(Rect::new(8.0, 365.0, 552.0, 1.0), SEP);
    for (cx, name) in SEC_TITLES {
        centered(c, SECTION, cx, SEC_Y, LABEL_INK, name);
    }
    for x in SEC_SEPS {
        c.fill_rect(Rect::new(x, SEC_Y + 2.0, 1.0, 96.0), SEP);
    }

    // Compressor：两行三列
    let comp: [(usize, &str, f32, f32); 6] = [
        (THRESH, "THRESH", COL[0], ROW1_Y),
        (RATIO, "RATIO", COL[1], ROW1_Y),
        (ATTACK, "ATTACK", COL[2], ROW1_Y),
        (RELEASE, "RELEASE", COL[0], ROW2_Y),
        (COMP_KNEE, "KNEE", COL[1], ROW2_Y),
        (COMP_MAKEUP, "MAKEUP", COL[2], ROW2_Y),
    ];
    for (id, name, cx, cy) in comp {
        centered(c, SMALL_B, cx, cy - 18.0, LABEL_INK, name);
        knob_value(c, cx, cy, KNOB_R, PANEL_BG, &text(id, val(v, id)));
    }

    // Transient：一列两个
    for (id, name, cy) in [(TRANSIENT, "ATTACK", ROW1_Y), (TRANS_SUSTAIN, "SUSTAIN", ROW2_Y)] {
        centered(c, SMALL_B, COL[3], cy - 18.0, LABEL_INK, name);
        knob_value(c, COL[3], cy, KNOB_R, PANEL_BG, &text(id, val(v, id)));
    }

    // Exciter：Amount / Tone 两个旋钮，第二行是 Type 分段开关（框架画，标签这里补）
    for (id, name, cx) in [(EXCITER, "AMOUNT", COL[4]), (EXC_TONE, "TONE", COL[5])] {
        centered(c, SMALL_B, cx, ROW1_Y - 18.0, LABEL_INK, name);
        knob_value(c, cx, ROW1_Y, KNOB_R, PANEL_BG, &text(id, val(v, id)));
    }
    centered(c, SMALL_B, 326.0, ROW2_Y - 18.0, LABEL_INK, "TYPE");

    // Gate：两行两列
    let gate: [(usize, &str, f32, f32); 4] = [
        (GATE, "THRESH", COL[6], ROW1_Y),
        (GATE_RANGE, "RANGE", COL[7], ROW1_Y),
        (GATE_ATTACK, "ATTACK", COL[6], ROW2_Y),
        (GATE_RELEASE, "RELEASE", COL[7], ROW2_Y),
    ];
    for (id, name, cx, cy) in gate {
        centered(c, SMALL_B, cx, cy - 18.0, LABEL_INK, name);
        knob_value(c, cx, cy, KNOB_R, PANEL_BG, &text(id, val(v, id)));
    }

    // 最右一组：HP / LP 滤波器和 Mix
    for (id, name, cx, cy) in [(HP, "HP", COL[8], ROW1_Y), (LP, "LP", COL[9], ROW1_Y), (MIX, "MIX", 580.4f32, ROW2_Y)] {
        centered(c, SMALL_B, cx, cy - 18.0, LABEL_INK, name);
        knob_value(c, cx, cy, KNOB_R, PANEL_BG, &text(id, val(v, id)));
    }
}

// ---------------------------------------------------------------------------------------------------------------
// 绘制：右侧 Limiter 窄条

fn peak_text(db: f32) -> String {
    if !db.is_finite() || db <= -89.5 {
        "-120".to_string()
    } else if db > 0.0 {
        format!("{db:+.1}")
    } else {
        format!("{db:.1}")
    }
}

fn meter_y(top: f32, bot: f32, db: f32) -> f32 {
    let d = if db.is_finite() { db.clamp(-60.0, 0.0) } else { -60.0 };
    top + (-d / 60.0) * (bot - top)
}

fn draw_meter(c: &mut Canvas, x: f32, top: f32, bot: f32, db: f32) {
    let w = 6.0;
    c.fill_rrect(Rect::new(x - w / 2.0, top, w, bot - top), 3.0, METER_TRACK);
    let y = meter_y(top, bot, db);
    let h = bot - y;
    if h > 0.5 {
        c.fill_rrect(Rect::new(x - w / 2.0, y, w, h), 3.0, ACCENT);
    }
    // 柱顶的灰色小路标（照截图）
    c.fill_rrect(Rect::new(x - 9.0, y - 5.0, 18.0, 10.0), 4.0, METER_CAP);
    c.fill_rect(Rect::new(x - 4.0, y - 0.5, 8.0, 1.0), Color::rgb(0x3A3D44));
}

fn draw_limiter(c: &mut Canvas, v: &[i32], levels: Levels) {
    // 盖掉框架画在 Bypass 上的 4 个 Shape 按钮，画成一个整条的胶囊
    c.fill_rect(Rect::new(660.0, 394.0, 166.0, 30.0), LIM_BG);

    // 标题条
    let tf = Rect::new(662.0, 52.0, 162.0, 21.0);
    c.fill_rrect(tf, 4.0, LIM_FIELD);
    c.stroke_rrect(tf.inset(0.5), 4.0, 1.0, LIM_LINE);
    c.text_center(LIM_TITLE, tf, ACCENT, "Limiter");

    // CEILING
    centered(c, SMALL_B, 742.0, 79.0, LABEL_INK, "CEILING");
    knob_value(c, 742.0, 101.0, 13.0, LIM_BG, &text(LIM_CEILING, val(v, LIM_CEILING)));

    // IN / OUT PEAK 的读数和表
    let (bin, bout) = (700.0f32, 784.0f32);
    let (mtop, mbot) = (160.0f32, 348.0f32);
    for (x, db, name) in [(bin, levels.input, "IN PEAK"), (bout, levels.output, "OUT PEAK")] {
        c.text_center(SMALL_B, Rect::new(x - 45.0, 133.0, 90.0, 10.0), VALUE_INK, &peak_text(db));
        c.text_center(SMALL_B, Rect::new(x - 45.0, 144.0, 90.0, 10.0), LABEL_INK, name);
        draw_meter(c, x, mtop, mbot, db);
    }

    // 中间的两根深色导轨和 dB 刻度（0 .. -Inf）
    for x in [724.0f32, 760.0] {
        c.fill_rect(Rect::new(x, mtop, 2.0, mbot - mtop), Color::rgb(0x1B1E27));
    }
    for (db, s) in [(0.0f32, "0"), (-3.0, "-3"), (-6.0, "-6"), (-10.0, "-10"), (-15.0, "-15"), (-20.0, "-20"), (-30.0, "-30"), (-40.0, "-40"), (-50.0, "-50")] {
        let y = meter_y(mtop, mbot, db);
        centered(c, SMALL, 742.0, y - 4.0, DIM, s);
    }
    centered(c, SMALL, 742.0, mbot - 7.0, DIM, "-Inf");

    // 表底下的读数：限幅器当前的增益变化（没有限幅时 +0.0 dB，和截图一致）
    let gr = levels.band_gr[0];
    let gr_text = if gr > 0.05 { format!("-{:.1} dB", gr) } else { "+0.0 dB".to_string() };
    for x in [bin, bout] {
        c.text_center(SMALL_B, Rect::new(x - 40.0, 354.0, 80.0, 10.0), VALUE_INK, &gr_text);
    }

    // Bypass 按钮（命中区是上面那 4 个 Shape；这里按 bypass 的状态点亮）
    let bypass = val(v, LIM_BYPASS) != 0;
    let br = Rect::new(662.0, 396.0, 162.0, 26.0);
    if bypass {
        c.fill_rrect(br, 13.0, ACCENT);
        c.stroke_rrect(br.inset(0.5), 13.0, 1.0, ACCENT_HI);
        c.text_center(BTN_FONT, br, Color::rgb(0x1B1710), "Bypass");
    } else {
        c.fill_rrect(br, 13.0, Color::rgb(0x2E333F));
        c.stroke_rrect(br.inset(0.5), 13.0, 1.0, Color::rgb(0x454B59));
        c.text_center(BTN_FONT, br, INK, "Bypass");
    }

    // Pan / Width：上面小标题，下面是可拖的字段（命中区是盖住的 Knob，数值这里画）
    for (cx, label) in [(700.0f32, "Pan"), (784.0, "Width")] {
        centered(c, SMALL_B, cx, 436.0, LABEL_INK, label);
    }
    let pan = Rect::new(662.0, 448.0, 76.0, 22.0);
    let width = Rect::new(746.0, 448.0, 76.0, 22.0);
    for (r, s) in [(pan, text(PAN, val(v, PAN))), (width, format!("{}", val(v, WIDTH)))] {
        c.fill_rrect(r, 3.0, Color::rgb(0x12151C));
        c.stroke_rrect(r.inset(0.5), 3.0, 1.0, FIELD_LINE);
        c.text_center(FIELD_BOLD, r, INK, &s);
    }

    // 盖掉这两个隐藏旋钮在字段下面被框架画的数值（y ≈ 474），再画底注
    c.fill_rect(Rect::new(650.0, 472.0, 186.0, 16.0), APP_BG);
    c.text_right(FOOTER_FONT, 834.0, 481.0, DIM, "Intent macros are hand-operated — no AI, no Assistant");
}

// ---------------------------------------------------------------------------------------------------------------
// Spec::paint

fn paint(c: &mut Canvas, _area: Rect, v: &[i32], levels: Levels) {
    draw_header(c, v);
    draw_tabs(c);
    draw_eq_panel(c, v);
    draw_limiter(c, v, levels);
}

// ---------------------------------------------------------------------------------------------------------------
// 插件类型

pub struct DsNeutron4Kind;

impl Kind for DsNeutron4Kind {
    const SPEC: &'static Spec = SPEC;
    const CLAP_ID: &'static str = "org.openstudio.ds-neutron4";
    const CLAP_DESCRIPTION: &'static str = "DS Studio's Neutron 4 channel strip";
    const CLAP_FEATURES: &'static [ClapFeature] = &[
        ClapFeature::AudioEffect,
        ClapFeature::Equalizer,
        ClapFeature::Compressor,
        ClapFeature::TransientShaper,
        ClapFeature::Distortion,
        ClapFeature::Gate,
        ClapFeature::Limiter,
        ClapFeature::Stereo,
        ClapFeature::Utility,
    ];
    const VST3_CLASS_ID: [u8; 16] = *b"DSStudioNeutrn40";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] = &[Vst3SubCategory::Fx, Vst3SubCategory::Dynamics, Vst3SubCategory::Eq];
}

pub type DsNeutron4 = SmallFx<DsNeutron4Kind>;

#[cfg(not(feature = "linked"))]
nih_export_clap!(DsNeutron4);
#[cfg(not(feature = "linked"))]
nih_export_vst3!(DsNeutron4);
os_plugkit::linked_clap_entry!(DsNeutron4);

// ---------------------------------------------------------------------------------------------------------------
// 测试

#[cfg(test)]
mod tests {
    use super::*;

    fn defaults() -> [i32; N_PARAMS] {
        std::array::from_fn(|i| SETTINGS[i].start)
    }

    /// 中性信号链：EQ 平、压缩比 1、瞬态 / 激励关、门开、限幅旁路、无宽度 / 声像变化、全湿。
    fn neutral() -> [i32; N_PARAMS] {
        let mut v = defaults();
        v[EQL] = 0;
        v[EQM] = 0;
        v[EQH] = 0;
        for i in [EQ2, EQ3, EQ5, EQ6, EQ7] {
            v[i] = 0;
        }
        v[HP] = 20;
        v[LP] = 20000;
        v[EQ_Q] = 100;
        v[THRESH] = 0;
        v[RATIO] = 10;
        v[ATTACK] = 0;
        v[RELEASE] = 10;
        v[COMP_KNEE] = 0;
        v[COMP_MAKEUP] = 0;
        v[TRANSIENT] = 0;
        v[TRANS_SUSTAIN] = 0;
        v[EXCITER] = 0;
        v[EXC_TONE] = 50;
        v[EXC_TYPE] = 0;
        v[GATE] = -600;
        v[GATE_RANGE] = -600;
        v[GATE_ATTACK] = 1;
        v[GATE_RELEASE] = 80;
        v[LIM_BYPASS] = 1;
        v[PUNCH] = 50;
        v[WIDTH] = 100;
        v[PAN] = 0;
        v[MIX] = 100;
        v
    }

    fn sine(freq: f64, amp: f64, rate: f64, n: usize, phase0: f64) -> Vec<f32> {
        (0..n).map(|i| (amp * (std::f64::consts::TAU * freq * i as f64 / rate + phase0).sin()) as f32).collect()
    }

    fn rms(x: &[f32]) -> f64 {
        let s: f64 = x.iter().map(|&v| (v as f64) * (v as f64)).sum();
        (s / x.len().max(1) as f64).sqrt()
    }

    fn peak(x: &[f32]) -> f64 {
        x.iter().fold(0.0f64, |m, &v| m.max((v as f64).abs()))
    }

    fn run(v: &[i32], rate: u32, left: &[f32], right: &[f32]) -> (Vec<f32>, Vec<f32>, f64, f64) {
        let mut d = NeutronDsp::new(f64::from(rate), v);
        let (mut l, mut r) = (left.to_vec(), right.to_vec());
        d.process(&mut l, &mut r);
        (l, r, d.comp_gr(), d.lim_gr())
    }

    #[test]
    fn the_table_keeps_the_old_ids_in_order_and_stays_within_the_limit() {
        assert_eq!(SETTINGS.len(), N_PARAMS);
        assert_eq!(N_PARAMS, 32);
        assert!(SETTINGS.len() <= ds_kit::MAX);
        let old = ["hp", "lp", "eql", "eqm", "eqh", "thresh", "ratio", "attack", "release", "transient", "exciter", "gate", "mix"];
        for (i, id) in old.iter().enumerate() {
            assert_eq!(SETTINGS[i].id, *id, "旧参数第 {i} 个应该是 {id}");
        }
        for (k, s) in SETTINGS.iter().enumerate() {
            assert_eq!(SETTINGS.iter().position(|x| x.id == s.id), Some(k), "{} 重复", s.id);
            assert!((s.range.0..=s.range.1).contains(&s.start), "{} 起始值不在范围内", s.id);
            if let Some(m) = s.magnet {
                assert!((s.range.0..=s.range.1).contains(&m), "{} 磁吸点不在范围内", s.id);
            }
        }
        assert_eq!(DEFAULT_VALUES, defaults());
    }

    #[test]
    fn the_new_features_are_all_present() {
        for id in [
            "eq2", "eq3", "eq5", "eq6", "eq7", "eq_q", "comp_knee", "comp_makeup", "trans_sustain", "exc_tone", "exc_type",
            "gate_range", "gate_attack", "gate_release", "lim_ceiling", "lim_bypass", "punch", "width", "pan",
        ] {
            assert!(SPEC.index(id).is_some(), "缺参数 {id}");
        }
        // 8 段增益 + Q + HP / LP、压缩 6 个、瞬态 2 个、激励 3 个、门 4 个、限幅 2 个、宏 4 个、Pan / Width、Mix。
        assert_eq!(BAND_IDS.len(), 8);
        assert_eq!(BAND_FREQS.len(), 8);
        assert_eq!(TYPE_NAMES.len(), 3);
    }

    #[test]
    fn every_setting_has_a_control_and_hits_do_not_overlap() {
        for s in SETTINGS.iter() {
            assert!(CONTROLS.iter().any(|c| c.id() == s.id), "{} 没有对应控件", s.id);
        }
        let hit = |c: &Control| -> (Rect, String) {
            match *c {
                Control::Knob { id, cx, cy, r, .. } => (Rect::new(cx - r - 3.0, cy - r - 3.0, 2.0 * r + 6.0, 2.0 * r + 6.0), id.to_string()),
                Control::Fader { id, x, top, bot, .. } => (Rect::new(x - 11.0, top - 8.0, 22.0, bot - top + 24.0), id.to_string()),
                Control::Shape { id, cx, cy } => (Rect::new(cx - 20.0, cy - 10.0, 40.0, 20.0), id.to_string()),
                Control::Segments { id, x0, x1, y, .. } => (Rect::new(x0, y, x1 - x0, 18.0), id.to_string()),
                _ => panic!("Neutron 只有旋钮、推子、分段开关和 Bypass 按钮"),
            }
        };
        let boxes: Vec<(Rect, String)> = CONTROLS.iter().map(hit).collect();
        for (r, id) in &boxes {
            assert!(r.x >= 0.0 && r.y >= 0.0 && r.right() <= SIZE.0 as f32 && r.bottom() <= SIZE.1 as f32, "{id} 出了面板: {r:?}");
        }
        for (i, (a, ai)) in boxes.iter().enumerate() {
            for (b, bi) in boxes.iter().skip(i + 1) {
                let apart = a.right() <= b.x || b.right() <= a.x || a.bottom() <= b.y || b.bottom() <= a.y;
                assert!(apart, "{ai} 的命中区 {a:?} 压到 {bi} 的 {b:?}");
            }
        }
        // 8 段节点都落在图里，band 4 的节点在 1 kHz 上。
        for (i, x) in BAND_X.iter().enumerate() {
            assert!(*x >= GRAPH.x && *x <= GRAPH.right(), "band {} 的 x {x} 不在图里", i + 1);
        }
        assert!((BAND_X[0] - graph_x(60.0)).abs() < 0.5);
        assert!((BAND_X[3] - graph_x(1000.0)).abs() < 0.5);
        assert!((BAND_X[7] - graph_x(12000.0)).abs() < 0.5);
    }

    #[test]
    fn value_texts_round_trip_and_read_like_the_screenshot() {
        for (k, s) in SETTINGS.iter().enumerate() {
            for v in s.range.0..=s.range.1 {
                let t = text(k, v);
                assert_eq!(parse(k, &t), Some(v), "{} 的 {v} 显示成 {t} 读不回来", s.id);
            }
        }
        // 截图里的几个读数
        assert_eq!(text(EQ_Q, 100), "1.00");
        assert_eq!(text(EQM, 0), "0.0 dB");
        assert_eq!(text(LP, 12000), "12.0kHz");
        assert_eq!(text(LIM_CEILING, -3), "-0.3 dBFS");
        assert_eq!(text(WIDTH, 100), "100%");
        assert_eq!(text(PAN, 0), "C");
        assert_eq!(text(PAN, -35), "L35");
        assert_eq!(text(PAN, 50), "R50");
        assert_eq!(text(PUNCH, 50), "50");
        assert_eq!(text(EXC_TONE, 50), "50");
        assert_eq!(text(EXCITER, 0), "0");
        assert_eq!(text(EXC_TYPE, 0), "Tube");
        assert_eq!(text(EXC_TYPE, 1), "Tape");
        assert_eq!(text(EXC_TYPE, 2), "Warm");
        assert_eq!(text(LIM_BYPASS, 0), "Active");
        assert_eq!(text(LIM_BYPASS, 1), "Bypass");
        // 几种输入写法
        assert_eq!(parse(LP, "12 kHz"), Some(12000));
        assert_eq!(parse(LP, "12000"), Some(12000));
        assert_eq!(parse(HP, "60 hz"), Some(60));
        assert_eq!(parse(THRESH, "-18.0 dB"), Some(-180));
        assert_eq!(parse(RATIO, "3:1"), Some(30));
        assert_eq!(parse(EQ_Q, "2.5"), Some(250));
        assert_eq!(parse(WIDTH, "150 %"), Some(150));
        assert_eq!(parse(PAN, "L 40"), Some(-40));
        assert_eq!(parse(PAN, "right 25"), None);
        assert_eq!(parse(EXC_TYPE, "tape"), Some(1));
        assert_eq!(parse(LIM_BYPASS, "on"), Some(1));
        assert_eq!(parse(EXCITER, "200"), Some(100));
        assert_eq!(parse(EXCITER, "abc"), None);
        assert_eq!(parse(TRANSIENT, "-150"), Some(-100));
        assert_eq!(parse(EQ_Q, ""), None);
    }

    #[test]
    fn the_default_preset_is_complete() {
        for (name, values) in PRESETS {
            assert_eq!(values.len(), SETTINGS.len(), "{name} 的预设没写全");
            for (k, &v) in values.iter().enumerate() {
                let (lo, hi) = SETTINGS[k].range;
                assert!((lo..=hi).contains(&v), "{name} 的第 {k} 个值 {v} 越界");
            }
        }
        assert_eq!(PRESETS[0].0, PRESET_NAME);
        assert_eq!(PRESETS[0].1, &DEFAULT_VALUES[..]);
    }

    /// 读数与实心节点默认是 Band 4；某个 band 的 |增益| 最大时跟着它走（并列时 Band 4 优先）。
    #[test]
    fn selected_band_follows_the_strongest_gain() {
        let mut v = defaults();
        assert_eq!(selected_band(&v), 3);
        v[EQ2] = 50;
        assert_eq!(selected_band(&v), 1, "Band 2 +5 dB 应成为当前段");
        v[EQM] = 80;
        assert_eq!(selected_band(&v), 3, "Band 4 +8 dB 应压过 Band 2");
        v[EQM] = -80;
        assert_eq!(selected_band(&v), 3, "负增益同样按绝对值比较");
        v[EQH] = 120;
        assert_eq!(selected_band(&v), 7, "Band 8 +12 dB 应成为当前段");
        v[EQH] = 0;
        v[EQ7] = 50;
        v[EQM] = 50;
        assert_eq!(selected_band(&v), 3, "并列时应保持 Band 4");
    }

    /// 8 段 EQ 的显示与 DSP 用同一组系数：默认平直，1 kHz 段 +6 dB 在 1 kHz 上正好 6 dB，Q 越大 500 Hz 处越少。
    #[test]
    fn eq_response_matches_the_bands() {
        let flat = EqDesign::new(48000.0, &neutral());
        assert!(flat.response_db(48000.0, 1000.0).abs() < 0.05);
        assert!(flat.response_db(48000.0, 100.0).abs() < 0.3);

        let mut v = neutral();
        v[EQM] = 60;
        let wide = EqDesign::new(48000.0, &v);
        assert!((wide.response_db(48000.0, 1000.0) - 6.0).abs() < 0.2, "{}", wide.response_db(48000.0, 1000.0));
        let at500_wide = wide.response_db(48000.0, 500.0);
        v[EQ_Q] = 400;
        let narrow = EqDesign::new(48000.0, &v);
        assert!((narrow.response_db(48000.0, 1000.0) - 6.0).abs() < 0.2);
        assert!(narrow.response_db(48000.0, 500.0) < at500_wide - 1.0, "Q 变大，500 Hz 处应更少");

        // 高架 + 低架、以及 HP / LP 都在响应里。
        let mut v = neutral();
        v[EQL] = 60;
        v[EQH] = -60;
        let shaped = EqDesign::new(48000.0, &v);
        assert!(shaped.response_db(48000.0, 30.0) > flat.response_db(48000.0, 30.0) + 3.0);
        assert!(shaped.response_db(48000.0, 16000.0) < flat.response_db(48000.0, 16000.0) - 3.0);
    }

    #[test]
    fn band_gain_actually_boosts_the_audio() {
        let rate = 48000u32;
        let input = sine(1000.0, 0.1, f64::from(rate), 24000, 0.0);
        let dry = neutral();
        let mut loud = neutral();
        loud[EQM] = 60;
        let (l0, _, _, _) = run(&dry, rate, &input, &input);
        let (l1, _, _, _) = run(&loud, rate, &input, &input);
        let ratio = rms(&l1[12000..]) / rms(&l0[12000..]);
        let db = 20.0 * ratio.log10();
        assert!((db - 6.0).abs() < 0.25, "1 kHz 段 +6 dB 实际 {db:.2} dB");
        // 默认平直时增益就是 1（通道链不改电平）
        assert!((rms(&l0[12000..]) - rms(&input[12000..])).abs() < 0.002);
    }

    #[test]
    fn compressor_reduces_level_and_reports_gain_reduction() {
        let rate = 48000u32;
        let input = sine(1000.0, 0.5, f64::from(rate), 24000, 0.0);
        let mut v = neutral();
        v[THRESH] = -200; // -20 dB
        v[RATIO] = 100; // 10:1
        v[ATTACK] = 0;
        v[RELEASE] = 100;
        v[COMP_KNEE] = 0;
        v[COMP_MAKEUP] = 0;
        v[PUNCH] = 50;
        let (l, _, gr, _) = run(&v, rate, &input, &input);
        assert!(gr > 7.0, "压缩器应报告 GR（{gr:.2} dB）");
        assert!(rms(&l[12000..]) < rms(&input[12000..]) * 0.5, "压缩后电平应明显下降");
        // 压缩比 1:1 时不应压缩
        let mut unity = v;
        unity[RATIO] = 10;
        let (lu, _, gr_u, _) = run(&unity, rate, &input, &input);
        assert!(gr_u < 0.01);
        assert!((rms(&lu[12000..]) - rms(&input[12000..])).abs() < 0.002);
    }

    #[test]
    fn transient_attack_and_sustain_work() {
        let rate = 48000u32;
        let n = 14400; // 0.3 s
        let mut burst = vec![0.0f32; n];
        for (i, x) in burst.iter_mut().enumerate().skip(4800) {
            *x = (0.2 * (std::f64::consts::TAU * 2000.0 * (i - 4800) as f64 / f64::from(rate)).sin()) as f32;
        }
        let mut pos = neutral();
        pos[TRANSIENT] = 100;
        let mut neg = neutral();
        neg[TRANSIENT] = -100;
        let (lp, _, _, _) = run(&pos, rate, &burst, &burst);
        let (ln, _, _, _) = run(&neg, rate, &burst, &burst);
        let onset = 4800..(4800 + 720); // 前 15 ms
        let pp = peak(&lp[onset.clone()]);
        let pn = peak(&ln[onset]);
        assert!(pp > pn * 1.4, "正 attack 的起音峰值 {pp:.3} 应大于负 attack 的 {pn:.3}");

        // sustain：稳态段落里 +100 应比 -100 响
        let steady = sine(1000.0, 0.2, f64::from(rate), 24000, 0.0);
        let mut sp = neutral();
        sp[TRANS_SUSTAIN] = 100;
        let mut sn = neutral();
        sn[TRANS_SUSTAIN] = -100;
        let (ls_p, _, _, _) = run(&sp, rate, &steady, &steady);
        let (ls_n, _, _, _) = run(&sn, rate, &steady, &steady);
        let rp = rms(&ls_p[12000..]);
        let rn = rms(&ls_n[12000..]);
        assert!(rp > rn * 1.5, "sustain +100 ({rp:.4}) 应明显大于 -100 ({rn:.4})");
    }

    #[test]
    fn punch_macro_is_audible_and_neutral_at_50() {
        let rate = 48000u32;
        let steady = sine(1000.0, 0.2, f64::from(rate), 24000, 0.0);
        let mut lo = neutral();
        lo[PUNCH] = 0;
        let mut hi = neutral();
        hi[PUNCH] = 100;
        let (l_lo, _, _, _) = run(&lo, rate, &steady, &steady);
        let (l_hi, _, _, _) = run(&hi, rate, &steady, &steady);
        let (l_neutral, _, _, _) = run(&neutral(), rate, &steady, &steady);
        assert!(rms(&l_hi[12000..]) > rms(&l_lo[12000..]) * 1.5, "PUNCH 拉高应更响");
        assert!((rms(&l_neutral[12000..]) - rms(&steady[12000..])).abs() < 0.002, "PUNCH 50 应中性");
        // PUNCH 提升的不只是电平，还有瞬态：起音峰值比稳态增益更大
        let mut burst = vec![0.0f32; 12000];
        for (i, x) in burst.iter_mut().enumerate().skip(4800) {
            *x = (0.2 * (std::f64::consts::TAU * 2000.0 * (i - 4800) as f64 / f64::from(rate)).sin()) as f32;
        }
        let mut hi_b = neutral();
        hi_b[PUNCH] = 100;
        let (l_b, _, _, _) = run(&hi_b, rate, &burst, &burst);
        let onset = peak(&l_b[4800..(4800 + 720)]);
        let late = peak(&l_b[9000..9600]);
        assert!(onset > late * 1.05, "PUNCH 100 起音应比尾部更突出（{onset:.3} vs {late:.3}）");
    }

    #[test]
    fn exciter_amount_tone_and_type_all_do_something() {
        let rate = 48000u32;
        let input = sine(4000.0, 0.2, f64::from(rate), 24000, 0.0);
        let (dry, _, _, _) = run(&neutral(), rate, &input, &input);
        let mut amount = neutral();
        amount[EXCITER] = 100;
        let (wet, _, _, _) = run(&amount, rate, &input, &input);
        assert!(rms(&wet[12000..]) > rms(&dry[12000..]) * 1.15, "激励器 100% 应明显改变 / 提升高频内容");

        // 三种 type 的波形不同
        let mut outs = Vec::new();
        for ty in 0..3 {
            let mut v = neutral();
            v[EXCITER] = 100;
            v[EXC_TYPE] = ty;
            let (l, _, _, _) = run(&v, rate, &input, &input);
            outs.push(l);
        }
        for i in 0..3 {
            for j in (i + 1)..3 {
                let diff = outs[i].iter().zip(&outs[j]).map(|(a, b)| (a - b).abs()).fold(0.0f32, f32::max);
                assert!(diff > 0.02, "Exciter type {i} 和 {j} 输出应不同");
            }
        }

        // TONE：低 / 高频的相对倾斜（宏 = exc_tone）
        let low = sine(100.0, 0.2, f64::from(rate), 24000, 0.0);
        let high = sine(8000.0, 0.2, f64::from(rate), 24000, 0.0);
        let gain = |v: &[i32], x: &[f32]| {
            let (l, _, _, _) = run(v, rate, x, x);
            rms(&l[12000..]) / rms(&x[12000..])
        };
        let mut warm = neutral();
        warm[EXC_TONE] = 0;
        let mut bright = neutral();
        bright[EXC_TONE] = 100;
        assert!(gain(&bright, &high) > gain(&warm, &high) * 1.4, "TONE 100 高频应更亮");
        assert!(gain(&bright, &low) < gain(&warm, &low) * 0.75, "TONE 100 低频应更少");

        // Type 改变激励器的高通频点，配合量也能听出来。
        let mut v = neutral();
        v[EXCITER] = 100;
        v[EXC_TONE] = 0;
        let warm_hp = run(&v, rate, &low, &low).0;
        v[EXC_TONE] = 100;
        let bright_hp = run(&v, rate, &low, &low).0;
        assert!(rms(&warm_hp[12000..]) != rms(&bright_hp[12000..]));
    }

    #[test]
    fn gate_closes_below_the_threshold_by_the_range() {
        let rate = 48000u32;
        let quiet = sine(1000.0, 0.01, f64::from(rate), 24000, 0.0); // -40 dBFS
        let mut closed = neutral();
        closed[GATE] = -200; // -20 dB
        closed[GATE_RANGE] = -400; // -40 dB
        let (lc, _, _, _) = run(&closed, rate, &quiet, &quiet);
        let (lo, _, _, _) = run(&neutral(), rate, &quiet, &quiet);
        let rc = rms(&lc[16000..]);
        let ro = rms(&lo[16000..]);
        assert!(ro > 0.006, "门开时电平应接近输入（{ro:.5}）");
        assert!(rc < ro * 0.1, "门关时应被 range 压下去（{rc:.5} vs {ro:.5}）");

        // 同样的门阈值，输入够响时打开
        let loud = sine(1000.0, 0.3, f64::from(rate), 24000, 0.0);
        let mut open = neutral();
        open[GATE] = -200;
        open[GATE_RANGE] = -400;
        let (ll, _, _, _) = run(&open, rate, &loud, &loud);
        assert!(rms(&ll[16000..]) > 0.15, "响信号应让门打开");
    }

    #[test]
    fn limiter_caps_the_ceiling_and_bypass_disables_it() {
        let rate = 48000u32;
        let input = sine(1000.0, 1.0, f64::from(rate), 24000, 0.0);
        let mut v = neutral();
        v[LIM_BYPASS] = 0;
        v[LIM_CEILING] = -60; // -6 dBFS
        let (l, _, _, lim_gr) = run(&v, rate, &input, &input);
        let ceiling = 10f64.powf(-6.0 / 20.0);
        assert!(peak(&l) <= ceiling + 1e-3, "限幅后峰值 {} 超过 ceiling {ceiling}", peak(&l));
        assert!(lim_gr > 3.0, "限幅器应报告 GR（{lim_gr:.2} dB）");

        // bypass 之后信号不再被压到 -6 dBFS
        let mut b = v;
        b[LIM_BYPASS] = 1;
        let (lb, _, _, gr_b) = run(&b, rate, &input, &input);
        assert!(peak(&lb) > 0.95, "bypass 后峰值应超过 ceiling（{}）", peak(&lb));
        assert!(gr_b < 0.01);

        // 更低 ceiling：-12 dBFS
        let mut low = v;
        low[LIM_CEILING] = -120;
        let (ll, _, _, _) = run(&low, rate, &input, &input);
        assert!(peak(&ll) <= 10f64.powf(-12.0 / 20.0) + 1e-3);
    }

    #[test]
    fn width_and_pan_do_what_they_say() {
        let rate = 48000u32;
        let n = 24000;
        let l = sine(1000.0, 0.25, f64::from(rate), n, 0.0);
        let r: Vec<f32> = l.iter().map(|&x| -x).collect(); // 纯 side 信号

        // width 0 收成单声道（side 归零 → 两声道都静音），width 200 把 side 放大一倍
        let mut mono = neutral();
        mono[WIDTH] = 0;
        let (l0, r0, _, _) = run(&mono, rate, &l, &r);
        assert!(rms(&l0[12000..]) < 1e-4 && rms(&r0[12000..]) < 1e-4);

        let mut wide = neutral();
        wide[WIDTH] = 200;
        let (l2, _, _, _) = run(&wide, rate, &l, &r);
        let (l1, _, _, _) = run(&neutral(), rate, &l, &r);
        assert!((rms(&l2[12000..]) / rms(&l1[12000..]) - 2.0).abs() < 0.05, "width 200 应把 side 放大 2 倍");

        // pan 极左 / 极右：另一边静音，另一边不变
        let mut left = neutral();
        left[PAN] = -100;
        let (lp, rp, _, _) = run(&left, rate, &l, &l);
        assert!(rms(&lp[12000..]) > 0.15);
        assert!(rms(&rp[12000..]) < 1e-4);
        let mut right = neutral();
        right[PAN] = 100;
        let (lr, rr, _, _) = run(&right, rate, &l, &l);
        assert!(rms(&lr[12000..]) < 1e-4);
        assert!(rms(&rr[12000..]) > 0.15);
    }

    #[test]
    fn mix_blends_dry_and_processed() {
        let rate = 48000u32;
        let input = sine(1000.0, 0.1, f64::from(rate), 24000, 0.0);
        let mut v = neutral();
        v[EQM] = 60;
        v[MIX] = 0;
        let (dry, _, _, _) = run(&v, rate, &input, &input);
        v[MIX] = 100;
        let (wet, _, _, _) = run(&v, rate, &input, &input);
        assert!((rms(&dry[12000..]) - rms(&input[12000..])).abs() < 0.002, "Mix 0 应为干声");
        assert!(rms(&wet[12000..]) > rms(&input[12000..]) * 1.7, "Mix 100 应为 +6 dB 的湿声");
    }

    #[test]
    fn extreme_settings_stay_finite_at_several_sample_rates() {
        let mut v = defaults();
        for i in [EQL, EQM, EQH, EQ2, EQ3, EQ5, EQ6, EQ7] {
            v[i] = 120;
        }
        v[HP] = 20;
        v[LP] = 20000;
        v[EQ_Q] = 30;
        v[THRESH] = -480;
        v[RATIO] = 200;
        v[ATTACK] = 0;
        v[RELEASE] = 10;
        v[COMP_KNEE] = 24;
        v[COMP_MAKEUP] = 240;
        v[TRANSIENT] = 100;
        v[TRANS_SUSTAIN] = 100;
        v[EXCITER] = 100;
        v[EXC_TONE] = 100;
        v[EXC_TYPE] = 2;
        v[GATE] = -100;
        v[GATE_RANGE] = 0;
        v[GATE_ATTACK] = 0;
        v[GATE_RELEASE] = 10;
        v[LIM_CEILING] = -3;
        v[LIM_BYPASS] = 0;
        v[PUNCH] = 100;
        v[WIDTH] = 200;
        v[PAN] = -100;
        v[MIX] = 100;

        for rate in [44100u32, 48000, 96000] {
            let input = sine(1000.0, 1.0, f64::from(rate), (f64::from(rate) * 0.05) as usize, 0.0);
            let (l, r, _, _) = run(&v, rate, &input, &input);
            for (x, y) in l.iter().zip(r.iter()) {
                assert!(x.is_finite() && y.is_finite(), "输出出现非数");
                assert!(x.abs() <= 8.0 && y.abs() <= 8.0);
            }
        }

        // 采样率切换、reset 后再跑也要稳定
        let mut d = NeutronDsp::new(48000.0, &v);
        let mut l = vec![0.2f32; 512];
        let mut r = vec![-0.2f32; 512];
        d.process(&mut l, &mut r);
        d.set_sample_rate(44100);
        d.process(&mut l, &mut r);
        d.reset();
        d.process(&mut l, &mut r);
        assert!(l.iter().chain(r.iter()).all(|x| x.is_finite()));
    }

    /// 编辑器层面：每个参数都有可点的命中区、彼此不重叠；拖 EQ 节点会改增益；Bypass 按钮能切旁路；
    /// 预设框那一下能回到 `<Default>`。
    #[cfg(feature = "editor")]
    #[test]
    fn the_editor_hits_work() {
        use ds_kit::editor::{Btn, Logic, Mods};
        use ds_kit::view::Target;

        let mut l = Logic::new(SPEC, Arc::new(ds_kit::params::FxParams::new(SPEC)), Arc::new(ds_kit::Shared::default()), None);
        let paint = |l: &mut Logic| {
            let mut c = os_ui::Canvas::new(SIZE.0, SIZE.1, 1.0).unwrap();
            l.paint(&mut c, &os_plugkit::palette());
        };
        paint(&mut l);
        for s in SETTINGS.iter() {
            assert!(l.hits.iter().any(|h| h.t.id() == s.id), "{} 在编辑器里没有命中区", s.id);
        }
        for (i, a) in l.hits.iter().enumerate() {
            assert!(a.r.x >= 0.0 && a.r.y >= 0.0 && a.r.right() <= SIZE.0 as f32 && a.r.bottom() <= SIZE.1 as f32, "{:?} 出了面板", a.t);
            for b in &l.hits[i + 1..] {
                let apart = a.r.right() <= b.r.x || b.r.right() <= a.r.x || a.r.bottom() <= b.r.y || b.r.bottom() <= a.r.y;
                assert!(apart, "{:?} 的 {:?} 和 {:?} 的 {:?} 压在一起", a.t, a.r, b.t, b.r);
            }
        }

        // 预设按钮：先改一个参数，再点预设框里框架的按钮，应当回到默认值。
        let preset = l.hits.iter().find(|h| matches!(h.t, Target::Preset(0))).expect("没有预设按钮的命中区").clone();
        l.vals.edit_plain("eqm", 60.0);
        assert_eq!(l.vals.plain("eqm").round() as i32, 60);
        let _ = l.down(preset.r.cx(), preset.r.cy(), Btn::Left, Mods::default(), false);
        assert_eq!(l.vals.plain("eqm").round() as i32, 0, "预设没有把 eqm 复位");

        // 拖一下 EQ 图里 Band 4 所在的那一列（向上拖 30 px 应加大该段增益）。
        paint(&mut l);
        let fader = l.hits.iter().find(|h| h.t.id() == "eqm").expect("没有 eqm 的推子命中区").clone();
        let _ = l.down(fader.r.cx(), fader.r.cy(), Btn::Left, Mods::default(), false);
        let _ = l.delta(0.0, -30.0, Mods::default());
        let _ = l.up(Btn::Left);
        assert!(l.vals.plain("eqm") > 0.0, "向上拖 EQ 节点应提高增益（现在 {}）", l.vals.plain("eqm"));

        // Bypass 按钮（四个可点区同一个开关）：点一下从 Active 切到 Bypass。
        paint(&mut l);
        let bypass = l.hits.iter().find(|h| h.t.id() == "lim_bypass").expect("没有 Bypass 的命中区").clone();
        assert_eq!(l.vals.plain("lim_bypass").round() as i32, 0);
        let _ = l.down(bypass.r.cx(), bypass.r.cy(), Btn::Left, Mods::default(), false);
        assert_eq!(l.vals.plain("lim_bypass").round() as i32, 1, "点 Bypass 没有切到旁路");

        // Pan 字段的命中区在字段里面，往右/左拖能改 pan。
        paint(&mut l);
        let pan = l.hits.iter().find(|h| h.t.id() == "pan").expect("没有 Pan 的命中区").clone();
        assert!(pan.r.cx() > 662.0 && pan.r.cx() < 738.0, "Pan 的命中区不在字段里");
        let _ = l.down(pan.r.cx(), pan.r.cy(), Btn::Left, Mods::default(), false);
        let _ = l.delta(0.0, -40.0, Mods::default());
        let _ = l.up(Btn::Left);
        assert!(l.vals.plain("pan") < 0.0 || l.vals.plain("pan") > 0.0, "拖 Pan 字段没有改 pan");
    }

    /// 渲染面板图（`NEUTRON4_RENDER=<dir> cargo test -p ds-neutron4 --features linked,embed -- --ignored render_panel`）。
    #[cfg(feature = "editor")]
    #[test]
    #[ignore]
    fn render_panel() {
        let Some(dir) = std::env::var_os("NEUTRON4_RENDER") else { return };
        use ds_kit::editor::Logic;
        let mut l = Logic::new(SPEC, Arc::new(ds_kit::params::FxParams::new(SPEC)), Arc::new(ds_kit::Shared::default()), None);
        let pal = os_plugkit::palette();
        let save = |l: &mut Logic, name: &str| {
            let (w, h) = (SIZE.0 * 2, SIZE.1 * 2);
            let mut c = os_ui::Canvas::new(w, h, 2.0).unwrap();
            l.paint(&mut c, &pal);
            let mut px = vec![0u32; (w * h) as usize];
            c.copy_to_xrgb(&mut px);
            let mut out = Vec::with_capacity(px.len() * 3 + 16);
            out.extend_from_slice(format!("P6\n{w} {h}\n255\n").as_bytes());
            for p in px {
                out.push((p >> 16) as u8);
                out.push((p >> 8) as u8);
                out.push(p as u8);
            }
            std::fs::write(std::path::Path::new(&dir).join(format!("{name}.ppm")), out).unwrap();
        };
        save(&mut l, "neutron4_default");
        for (id, value) in [
            ("eqm", 60.0),
            ("eq3", 35.0),
            ("eq7", -45.0),
            ("eq_q", 250.0),
            ("thresh", -260.0),
            ("ratio", 40.0),
            ("comp_makeup", 30.0),
            ("exciter", 60.0),
            ("punch", 80.0),
            ("width", 140.0),
            ("pan", -35.0),
            ("gate", -300.0),
        ] {
            l.vals.edit_plain(id, value);
        }
        l.shared.meters.set(3.2, -6.0, -4.5);
        l.shared.meters.set_bands([1.5, 0.0, 0.0], [0.0; 3]);
        save(&mut l, "neutron4_set");
    }
}
