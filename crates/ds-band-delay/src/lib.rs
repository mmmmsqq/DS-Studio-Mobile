//! DS Band Delay：DS Studio Mobile 的「分频延迟」。DSP 在本 crate 的 [`dsp`]，不碰 `crates/ds-dsp`。
//!
//! 界面照参考图里的原版 **Choongtai Band Delay**（Gridline port）重画：炭灰面板、左上角暖黄标题、
//! 一块大的频段井、井下一排 BAND / SHAPE 档位按钮、最底下一排深色旋钮。原版有 24 个参数、8 个预设，
//! 这里只留最显眼的 8 个旋钮和两条档位（10 个可操作控件），既保住原有 5 个参数，又补齐了
//! DRY / SMOOTH / SPLIT / MORPH / LOW CUT，并让 MORPH 同时控制高段延迟时间与立体声展开。
//!
//! 信号链：二阶 Linkwitz-Riley 分频（两级 Butterworth 串联，与 `ds-multiband` 一致）→ 低 / 高两段各自
//! 一条 3 秒的环形线（反馈只留在自己那条线上，回路里串一只 LOW CUT 高通）→ 高段按 MORPH 拉长 →
//! 按 SHAPE 做等功率声像展开 → 直通没选中的那一段相加 → 与干声按 DRY / WET 混合。

mod dsp;

use std::f32::consts::{PI, TAU};
use std::sync::Arc;

use ds_kit::{Control, Kind, Levels, Mark, Meters, Setting, SmallFx, Sound, Spec};
use nih_plug::prelude::*;
use os_ui::{Canvas, Color, Font, Rect};

/// 参数下标：顺序固定（保存状态按顺序读）。前五个是原有参数，id 与顺序都没动。
const TIME: usize = 0;
const FEEDBACK: usize = 1;
const SPLIT: usize = 2;
const BAND: usize = 3;
const MIX: usize = 4;
const DRY: usize = 5;
const SMOOTH: usize = 6;
const MORPH: usize = 7;
const LOW_CUT: usize = 8;
const SHAPE: usize = 9;

/// Band 的三档名字：0 = Low、1 = High、2 = Both（图里 BANK A/B/>B 的位置）。
const BAND_NAMES: [&str; 3] = ["LOW", "HIGH", "BOTH"];

/// Shape 的五档名字：0 = Flat、1 = Rise、2 = Fall、3 = Wave、4 = Random（图里右下那排曲线档）。
const SHAPE_NAMES: [&str; 5] = ["FLAT", "RISE", "FALL", "WAVE", "RND"];

/// 十个设置：延迟（毫秒）、反馈（%）、分频点（Hz）、频段（0..2）、干湿比（%）、干声增益（%）、
/// 时间平滑（%）、高段延迟比例（%）、反馈高通（Hz）、声像展开曲线（0..4）。
const SETTINGS: [Setting; 10] = [
    Setting { id: "time", name: "Time", range: (1, 1500), start: 300, magnet: None },
    Setting { id: "feedback", name: "Feedback", range: (0, 90), start: 35, magnet: Some(0) },
    Setting { id: "split", name: "Split", range: (100, 8000), start: 800, magnet: None },
    Setting { id: "band", name: "Band", range: (0, 2), start: 0, magnet: None },
    Setting { id: "mix", name: "Wet", range: (0, 100), start: 35, magnet: None },
    Setting { id: "dry", name: "Dry", range: (0, 100), start: 100, magnet: Some(100) },
    Setting { id: "smooth", name: "Smooth", range: (0, 100), start: 20, magnet: Some(0) },
    Setting { id: "morph", name: "Morph", range: (0, 100), start: 65, magnet: Some(0) },
    Setting { id: "low_cut", name: "Low Cut", range: (20, 1000), start: 80, magnet: None },
    Setting { id: "shape", name: "Shape", range: (0, 4), start: 1, magnet: None },
];

/// 面板 420×256：标题带 0..36、分频井 48..146、档位条 154..172、旋钮 186..216、名字 / 数值 219..237。
const SIZE: (u32, u32) = (420, 256);

/// 标题带的高度。
const HEAD_H: f32 = 36.0;

/// 频段井：整块面板宽的深色井，画分频后的低 / 高两段幅度响应和 MORPH 曲线。
const WELL: Rect = Rect::new(12.0, 48.0, 396.0, 98.0);

/// 井里横轴的范围（Hz）：与原来的 64 Hz..16 kHz 对数轴一致。
const F_LOW: f32 = 64.0;
const F_HIGH: f32 = 16_000.0;

/// 档位条：与图里 BANK / FLAT..RND 那排一样贴着井的下沿。
const SEG_Y: f32 = 154.0;
const SEG_H: f32 = 18.0;

/// 八个旋钮的半径、圆心 y 与横坐标（pitch 50；最后一个右边留 20 px）。
const KNOB_R: f32 = 15.0;
const KNOB_Y: f32 = 201.0;
const KNOB_X: [f32; 8] = [32.0, 82.0, 132.0, 182.0, 232.0, 282.0, 332.0, 382.0];

/// 旋钮名字与它所控制的参数：顺序照参考图（DRY / TIME / FEEDBACK / SMOOTH / … / WET），
/// 中间插进本插件必须有的 SPLIT。
const KNOB_KEYS: [usize; 8] = [DRY, TIME, FEEDBACK, SMOOTH, SPLIT, MORPH, LOW_CUT, MIX];
const KNOB_NAMES: [&str; 8] = ["DRY", "TIME", "FEEDBACK", "SMOOTH", "SPLIT", "MORPH", "LOW CUT", "WET"];

/// 八个旋钮 + 两条档位，正好一个参数一个控件（10 个）。
const CONTROLS: [Control; 10] = [
    Control::Knob { id: "dry", cx: KNOB_X[0], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "time", cx: KNOB_X[1], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "feedback", cx: KNOB_X[2], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "smooth", cx: KNOB_X[3], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "split", cx: KNOB_X[4], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "morph", cx: KNOB_X[5], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "low_cut", cx: KNOB_X[6], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "mix", cx: KNOB_X[7], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Segments { id: "band", x0: 40.0, x1: 184.0, y: SEG_Y, names: &BAND_NAMES },
    Control::Segments { id: "shape", x0: 230.0, x1: 408.0, y: SEG_Y, names: &SHAPE_NAMES },
];

// ---------------------------------------------------------------------------------------------------------------
// 配色：参考图里的炭灰面板 + 暖黄强调色

/// 面板底色：几乎中性的深炭灰，带一点点蓝。
const PANEL_TOP: Color = Color::rgb(0x26282D);
const PANEL_BOTTOM: Color = Color::rgb(0x202125);
/// 标题带：比面板亮一档，下缘一条细线收边。
const HEAD: Color = Color::rgb(0x2C2E34);
const HEAD_LINE: Color = Color::rgb(0x3A3D44);
/// 频段井的底、边与网格。
const WELL_BG: Color = Color::rgb(0x1D1F23);
const WELL_LINE: Color = Color::rgb(0x3A3D44);
const GRID: Color = Color::rgb(0x2D3036);
/// 档位按钮：未选、选中与两种边线。
const CHIP: Color = Color::rgb(0x333640);
const CHIP_ON: Color = Color::rgb(0x3E424D);
const CHIP_LINE: Color = Color::rgb(0x444853);
const CHIP_ON_LINE: Color = Color::rgb(0x5A5F6B);
/// 强调色：参考图标题的暖黄。
const ACCENT: Color = Color::rgb(0xD8D67C);
/// 低段 / 高段：暖黄与钢蓝，选中时亮、没选中时暗。
const LOW_BAND: Color = Color::rgb(0xD8D67C);
const HIGH_BAND: Color = Color::rgb(0x8FB7C9);
/// 面板上的亮字 / 淡字 / 更淡的小字。
const INK: Color = Color::rgb(0xE2E5EA);
const DIM: Color = Color::rgb(0xA7ACB4);
const FAINT: Color = Color::rgb(0x737982);

const F_TITLE: Font = Font::new(14).bold();
const F_SUB: Font = Font::new(6).bold();
const F_SECTION: Font = Font::new(6).bold();
const F_CAPTION: Font = Font::new(6);
const F_READ: Font = Font::new(6).bold();
const F_CHIP: Font = Font::new(7).bold();
const F_KNOB: Font = Font::new(6).bold();
const F_VALUE: Font = Font::new(7).bold();
const F_MICRO: Font = Font::new(5);
const F_TINY: Font = Font::new(6);

pub const SPEC: &Spec = &Spec {
    name: "DS Band Delay",
    word: "BAND DELAY",
    about: "DS Studio's split-band delay",
    settings: &SETTINGS,
    version: None,
    any_version: false,
    fields: &[],
    tail: &[],
    blank: None,
    locate: None,
    size: SIZE,
    // 整块面板自绘：没有卡片，也没有框架的预设按钮。
    cards: &[],
    controls: &CONTROLS,
    display: None,
    mark: Mark { x: 412.0, y: 250.0, anchor: 1.0, stacked: false },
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
    rings: true,
};

/// 存进去的整数和给人看的文字的换算。
fn text(setting: usize, v: i32) -> String {
    match setting {
        TIME => format!("{v}ms"),
        FEEDBACK | MIX | DRY | SMOOTH | MORPH => format!("{v}%"),
        SPLIT | LOW_CUT => {
            if v >= 1000 {
                format!("{:.1}kHz", v as f32 / 1000.0)
            } else {
                format!("{v}Hz")
            }
        }
        BAND => {
            let i = v.clamp(0, BAND_NAMES.len() as i32 - 1) as usize;
            BAND_NAMES.get(i).copied().unwrap_or("LOW").to_owned()
        }
        SHAPE => {
            let i = v.clamp(0, SHAPE_NAMES.len() as i32 - 1) as usize;
            SHAPE_NAMES.get(i).copied().unwrap_or("RISE").to_owned()
        }
        _ => format!("{v}"),
    }
}

/// `text` 的逆：Band / Shape 认名字（大小写都认），其余认 ms / Hz / kHz / % 后缀，
/// 也认不带后缀的纯数字，最后夹回范围。
fn parse(setting: usize, s: &str) -> Option<i32> {
    let t = s.trim();
    if setting == BAND {
        if let Some(i) = BAND_NAMES.iter().position(|n| n.eq_ignore_ascii_case(t)) {
            return Some(i as i32);
        }
    }
    if setting == SHAPE {
        if let Some(i) = SHAPE_NAMES.iter().position(|n| n.eq_ignore_ascii_case(t)) {
            return Some(i as i32);
        }
    }
    let lower = t.to_ascii_lowercase();
    let (number, scale) = if let Some(head) = lower.strip_suffix("khz") {
        (head.trim(), 1000.0)
    } else if let Some(head) = lower.strip_suffix("hz") {
        (head.trim(), 1.0)
    } else {
        (lower.as_str(), 1.0)
    };
    let number = number.trim_end_matches(|c: char| c.is_ascii_alphabetic() || c == '%').trim();
    let f: f64 = number.parse().ok()?;
    if !f.is_finite() {
        return None;
    }
    let scaled = f * scale;
    if !scaled.is_finite() {
        return None;
    }
    let (lo, hi) = SETTINGS.get(setting)?.range;
    Some((scaled.round() as i32).clamp(lo, hi))
}

struct BandDelaySound {
    dsp: dsp::BandDelay,
    v: [i32; 10],
    /// 编辑器右上角 IN / OUT 电平表读的那一份；`initialize` 时由框架交进来。
    meters: Option<Arc<Meters>>,
}

impl Sound for BandDelaySound {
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
        let input_db = peak_db(left, right);
        self.dsp.process(
            left,
            right,
            v[TIME] as f64,     // 毫秒
            v[FEEDBACK] as f64, // % 由 DSP 换成 0..0.9
            v[SPLIT] as f64,    // Hz
            v[BAND],            // 0 = Low、1 = High、2 = Both
            v[MIX] as f64,      // 湿声比例（%）
            v[DRY] as f64,      // 干声增益（%）
            v[SMOOTH] as f64,   // 延迟时间平滑（%）
            v[MORPH] as f64,    // 高段延迟比例 + 声像宽度（%）
            v[LOW_CUT] as f64,  // 反馈高通（Hz）
            v[SHAPE],           // 0..4：Flat / Rise / Fall / Wave / Rnd
        );
        if let Some(meters) = &self.meters {
            // 电平表每块只写一次；-90 dB 以下按静音算，免得 -inf。
            meters.set(0.0, input_db, peak_db(left, right));
        }
    }
}

/// 一块立体声的峰值（dBFS），静音按 -90 dB 兜底。
fn peak_db(left: &[f32], right: &[f32]) -> f32 {
    let n = left.len().min(right.len());
    let mut peak = 0.0f32;
    for i in 0..n {
        peak = peak.max(left[i].abs()).max(right[i].abs());
    }
    if peak > 1e-9 {
        (20.0 * peak.log10()).clamp(-90.0, 0.0)
    } else {
        -90.0
    }
}

fn sound(rate: u32, v: &[i32]) -> Box<dyn Sound> {
    let mut s = BandDelaySound { dsp: dsp::BandDelay::new(rate as f64), v: [0; 10], meters: None };
    s.set_sample_rate(rate);
    s.v = std::array::from_fn(|i| SETTINGS.get(i).map_or(0, |setting| setting.start));
    s.set(v);
    Box::new(s)
}

// ---------------------------------------------------------------------------------------------------------------
// 绘制

/// 取参数值，缺项时用兜底值（`paint` 拿到的是完整的一份，这里只是不 panic）。
fn value(v: &[i32], k: usize, fallback: i32) -> i32 {
    v.get(k).copied().unwrap_or(fallback)
}

/// `Spec::backdrop`：先铺一层面板底色；完整的界面在 [`paint`] 里画，正好压住框架画的控件。
fn backdrop(c: &mut Canvas, panel: Rect) {
    c.fill_rect_gradient(panel, PANEL_TOP, PANEL_BOTTOM, 0.0);
}

/// `Spec::paint`：整块面板重画一遍——标题带、频段井、BAND / SHAPE 档位条、八个深色旋钮与页脚。
fn paint(c: &mut Canvas, _area: Rect, v: &[i32], levels: Levels) {
    let panel = Rect::new(0.0, 0.0, SIZE.0 as f32, SIZE.1 as f32);
    c.fill_rect_gradient(panel, PANEL_TOP, PANEL_BOTTOM, 0.0);

    let time = value(v, TIME, 300).clamp(1, 1500);
    let feedback = value(v, FEEDBACK, 35).clamp(0, 90);
    let split = value(v, SPLIT, 800).clamp(100, 8000);
    let band = value(v, BAND, 0).clamp(0, 2);
    let morph = value(v, MORPH, 65).clamp(0, 100);
    let shape = value(v, SHAPE, 1).clamp(0, 4);
    let split_text = text(SPLIT, split);

    // 标题带：亮一档的横条、红色电源点、暖黄标题、灰色小字。
    c.fill_rect(Rect::new(0.0, 0.0, panel.w, HEAD_H), HEAD);
    c.fill_rect(Rect::new(0.0, HEAD_H - 1.0, panel.w, 1.0), HEAD_LINE);
    c.fill_circle(9.0, 14.0, 3.2, Color::rgb(0xC45A5A));
    c.text(F_TITLE, 17.0, 3.0, ACCENT, "Band Delay");
    c.text(F_SUB, 17.0, 22.0, DIM, "Gridline port · GPL-3.0");

    // 右上角：预设名 + IN / OUT 两条细电平表（真的读音频线程写进来的电平）。
    c.text_right(F_SECTION, 384.0, 8.0, DIM, "DEFAULT");
    c.fill_rect(Rect::new(388.0, 7.0, 1.0, 22.0), HEAD_LINE);
    meter(c, 394.0, 8.0, 4.0, 21.0, levels.input, HIGH_BAND);
    meter(c, 404.0, 8.0, 4.0, 21.0, levels.output, ACCENT);
    c.text_center(F_MICRO, Rect::new(390.0, 0.0, 11.0, 7.0), FAINT, "IN");
    c.text_center(F_MICRO, Rect::new(400.0, 0.0, 11.0, 7.0), FAINT, "OUT");

    // 井上沿的一行小标：照参考图的 `TIME · BANK A · MORPH`，右边补上分频读数。
    c.text(F_SECTION, 12.0, 37.0, DIM, "TIME · BANK A · MORPH");
    c.text_right(F_SECTION, 408.0, 37.0, FAINT, &format!("SPLIT {split_text} · LR4"));

    // 频段井。
    c.fill_rrect(WELL, 5.0, WELL_BG);
    c.stroke_rrect(WELL.inset(0.5), 5.0, 1.0, WELL_LINE);
    let plot = Rect::new(WELL.x + 8.0, WELL.y + 16.0, WELL.w - 16.0, WELL.h - 28.0);
    draw_grid(c, plot);
    c.text(F_CAPTION, WELL.x + 8.0, WELL.y + 4.0, FAINT, &format!(
        "BAND DELAY · TIME · MORPH {morph}% (built-in curves, split response)"
    ));

    // 分频后的低 / 高两段幅度响应：低段暖黄、高段钢蓝；选中的那一段更亮。
    let low_on = band == 0 || band == 2;
    let high_on = band == 1 || band == 2;
    response(c, plot, split as f32, 0, low_on, LOW_BAND);
    response(c, plot, split as f32, 1, high_on, HIGH_BAND);

    // 分频点：一道虚线加频率小字。
    split_mark(c, plot, split as f32);

    // MORPH 曲线：Rise 是从左下到右上的斜线（参考图那条），Flat / Fall / Wave / Rnd 换斜率或波形。
    morph_curve(c, plot, morph as f32, shape as i32);

    // 井底：左边低 / 高段图例，右边一行读数。
    legend(c, WELL);
    let read = format!("{} · {}ms · FB {}%", BAND_NAMES.get(band as usize).copied().unwrap_or("LOW"), time, feedback);
    c.text_right(F_READ, WELL.right() - 8.0, WELL.bottom() - 12.0, INK, &read);

    // BAND / SHAPE 档位条：底下的命中区就是 `Control::Segments` 的两条。
    c.text_mid(F_SECTION, 12.0, SEG_Y + SEG_H / 2.0, FAINT, "BAND");
    for i in 0..3 {
        let r = Rect::new(40.0 + i as f32 * 48.0, SEG_Y, 48.0, SEG_H);
        chip(c, r, BAND_NAMES[i], band == i as i32);
    }
    c.text_mid(F_SECTION, 194.0, SEG_Y + SEG_H / 2.0, FAINT, "SHAPE");
    let w: f32 = 178.0 / 5.0;
    for i in 0..5 {
        let r = Rect::new(230.0 + i as f32 * w, SEG_Y, w, SEG_H);
        chip(c, r, SHAPE_NAMES[i], shape == i as i32);
    }

    // 八个旋钮：DRY / TIME / FEEDBACK / SMOOTH / SPLIT / MORPH / LOW CUT / WET。
    for i in 0..KNOB_KEYS.len() {
        let key = KNOB_KEYS[i];
        let range = SETTINGS[key].range;
        let start = SETTINGS[key].start;
        let val = value(v, key, start).clamp(range.0, range.1);
        let norm = if range.1 > range.0 {
            (val - range.0) as f32 / (range.1 - range.0) as f32
        } else {
            0.0
        };
        knob(c, KNOB_X[i], norm.clamp(0.0, 1.0), KNOB_NAMES[i], &text(key, val));
    }

    // 页脚：参数数与分频方式。
    c.text(F_TINY, 12.0, 243.0, FAINT, "10 PARAMETERS · LR4 SPLIT");
    c.text_right(F_TINY, 408.0, 243.0, FAINT, "DS STUDIO · BAND DELAY");
}

/// 井里的网格：三条竖线、两条横线（参考图的井是稀疏的细网格）。
fn draw_grid(c: &mut Canvas, plot: Rect) {
    for i in 1..4 {
        let x = (plot.x + plot.w * i as f32 / 4.0).round();
        c.fill_rect(Rect::new(x, plot.y, 1.0, plot.h), GRID);
    }
    for i in 1..3 {
        let y = (plot.y + plot.h * i as f32 / 3.0).round();
        c.fill_rect(Rect::new(plot.x, y, plot.w, 1.0), GRID);
    }
}

/// 井里的一段幅度响应：低通 = 1/(1+(f/fc)^4)，高通是它的补集；`low` 决定画哪一段。
/// 选中的频段用亮线 + 淡填充，没选中的用暗线。
fn response(c: &mut Canvas, plot: Rect, split: f32, low: usize, on: bool, color: Color) {
    if plot.w < 8.0 || plot.h < 8.0 {
        return;
    }
    let split = split.clamp(F_LOW, F_HIGH);
    let ln = (F_HIGH / F_LOW).ln();
    let x_at = |f: f32| plot.x + (f.clamp(F_LOW, F_HIGH) / F_LOW).ln() / ln * plot.w;
    let steps: usize = 56;
    let mut pts = Vec::with_capacity(steps + 1);
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let f = F_LOW * (F_HIGH / F_LOW).powf(t);
        let (g_low, g_high) = band_gains(f, split);
        let amp = if low == 0 { g_low } else { g_high };
        let y = plot.bottom() - amp.clamp(0.0, 1.0) * plot.h;
        pts.push((x_at(f), y));
    }
    let (fill, line, width) = if on {
        (color.with_alpha(18), color.with_alpha(205), 1.5)
    } else {
        (color.with_alpha(6), color.with_alpha(70), 1.0)
    };
    let mut poly = Vec::with_capacity(steps + 3);
    poly.extend_from_slice(&pts);
    poly.push((plot.right(), plot.bottom()));
    poly.push((plot.x, plot.bottom()));
    c.fill_polygon(&poly, fill);
    c.polyline(&pts, width, line);
}

/// 分频点上的虚线（每 4 px 画 2 px）与频率小字；靠右边时改成左对齐，免得写出井外。
fn split_mark(c: &mut Canvas, plot: Rect, split: f32) {
    let ln = (F_HIGH / F_LOW).ln();
    let split = split.clamp(F_LOW, F_HIGH);
    let x = (plot.x + (split / F_LOW).ln() / ln * plot.w).round();
    let mut y = plot.y as i32;
    while y < plot.bottom() as i32 {
        c.fill_rect(Rect::new(x, y as f32, 1.0, 2.0), ACCENT.with_alpha(120));
        y += 4;
    }
    let label = format!("{split:.0} Hz");
    let w = c.text_width(F_TINY, &label);
    let tx = if x + 4.0 + w <= plot.right() { x + 4.0 } else { (x - 4.0 - w).max(plot.x) };
    c.text(F_TINY, tx, plot.y + 2.0, ACCENT.with_alpha(200), &label);
}

/// MORPH 曲线：参考图里最显眼的那条斜线。`Rise` 是左下→右上；`Flat` 放平；`Fall` 反过来；
/// `Wave` 是一条起伏的线；`Rnd` 是固定台阶。幅度随 MORPH 增大。
fn morph_curve(c: &mut Canvas, plot: Rect, morph: f32, shape: i32) {
    let m = (morph / 100.0).clamp(0.0, 1.0);
    let amp = plot.h * 0.40 * m;
    let base = plot.cy();
    let n: usize = 64;
    let mut pts = Vec::with_capacity(n + 1);
    for i in 0..=n {
        let t = i as f32 / n as f32;
        let v = match shape {
            0 => 0.0,
            1 => (t - 0.5) * 2.0,
            2 => (0.5 - t) * 2.0,
            3 => (t - 0.5) * 0.7 + (t * TAU * 1.5).sin() * 0.8,
            _ => {
                const STEPS: [f32; 8] = [-0.7, 0.8, -0.3, 0.5, -0.9, 0.2, -0.5, 0.65];
                let k = ((t * 8.0) as usize).min(STEPS.len() - 1);
                STEPS.get(k).copied().unwrap_or(0.0)
            }
        };
        let y = (base - v.clamp(-1.0, 1.0) * amp).clamp(plot.y + 1.0, plot.bottom() - 1.0);
        pts.push((plot.x + t * plot.w, y));
    }
    // 先画一层很淡的粗线当辉光，再压一条细亮线。
    c.polyline(&pts, 5.0, Color::rgb(0xE4E7EB).with_alpha(22));
    c.polyline(&pts, 1.8, Color::rgb(0xF2F4F7));
}

/// 井底左边的低 / 高段图例：两个小色点加名字。
fn legend(c: &mut Canvas, well: Rect) {
    let y = well.bottom() - 8.0;
    c.fill_circle(well.x + 12.0, y, 2.0, LOW_BAND);
    c.text(F_TINY, well.x + 17.0, well.bottom() - 12.0, FAINT, "LOW");
    c.fill_circle(well.x + 45.0, y, 2.0, HIGH_BAND);
    c.text(F_TINY, well.x + 50.0, well.bottom() - 12.0, FAINT, "HIGH");
}

/// 一条细电平表：底槽 + 从下往上的填充，输入 dBFS 映射到 0..1（-60 dB 以下为空）。
fn meter(c: &mut Canvas, x: f32, y: f32, w: f32, h: f32, db: f32, color: Color) {
    let r = Rect::new(x, y, w, h);
    c.fill_rect(r, Color::rgb(0x1B1C20));
    let f = ((db + 60.0) / 60.0).clamp(0.0, 1.0);
    if f > 0.0 {
        let fh = (h * f).max(1.0);
        c.fill_rect(Rect::new(x, y + h - fh, w, fh), color);
    }
    c.stroke_rrect(r.inset(-0.5), 1.0, 1.0, HEAD_LINE);
}

/// 一块分段按钮：参考图的方角深灰小块，选中的那格亮一档并在底部压一道暖黄。
fn chip(c: &mut Canvas, r: Rect, name: &str, on: bool) {
    c.fill_rrect(r, 3.0, if on { CHIP_ON } else { CHIP });
    c.stroke_rrect(r.inset(0.5), 3.0, 1.0, if on { CHIP_ON_LINE } else { CHIP_LINE });
    if on {
        c.fill_rect(Rect::new(r.x + 5.0, r.bottom() - 2.0, r.w - 10.0, 2.0), ACCENT);
    }
    c.text_center(F_CHIP, r, if on { INK } else { DIM }, name);
}

/// 一个深色旋钮：外圈暗轨道 + 亮弧、径向渐变的盘面、白色指针；名字与数值画在旋钮下面。
fn knob(c: &mut Canvas, cx: f32, norm: f32, name: &str, value: &str) {
    let cy = KNOB_Y;
    let r = KNOB_R;
    let start = 0.75 * PI;
    let sweep = 1.5 * PI;
    let a = start + sweep * norm.clamp(0.0, 1.0);

    c.arc(cx, cy, r - 1.5, start, sweep, 2.0, Color::rgb(0x43464D));
    if norm > 0.002 {
        c.arc(cx, cy, r - 1.5, start, sweep * norm.clamp(0.0, 1.0), 2.0, Color::rgb(0xD6DAE0));
    }
    let disc = r - 3.0;
    c.fill_radial(
        Rect::new(cx - disc, cy - disc, 2.0 * disc, 2.0 * disc),
        Color::rgb(0x3A3C42),
        Color::rgb(0x1A1B1F),
    );
    c.stroke_circle(cx, cy, disc, 1.0, Color::rgb(0x45484F));
    c.fill_circle(cx, cy, 2.0, Color::rgb(0x111216));
    let p0 = disc * 0.35;
    let p1 = disc * 0.92;
    c.line(cx + p0 * a.cos(), cy + p0 * a.sin(), cx + p1 * a.cos(), cy + p1 * a.sin(), 1.6, Color::rgb(0xF0F2F5));

    c.text_center(F_KNOB, Rect::new(cx - 32.0, KNOB_Y + 19.0, 64.0, 8.0), DIM, name);
    c.text_center(F_VALUE, Rect::new(cx - 32.0, KNOB_Y + 29.0, 64.0, 8.0), INK, value);
}

/// 分频点上 LR4 的两段幅度：低通 = 1/(1+(f/fc)^4)，高通是它的补集（两段平方和恒为 1）。
fn band_gains(f: f32, split: f32) -> (f32, f32) {
    let r = (f / split) as f64;
    let r4 = r * r * r * r;
    let low = 1.0 / (1.0 + r4);
    (low as f32, (1.0 - low) as f32)
}

// ---------------------------------------------------------------------------------------------------------------
// 外壳

pub struct DsBandDelayKind;

impl Kind for DsBandDelayKind {
    const SPEC: &'static Spec = SPEC;
    const CLAP_ID: &'static str = "org.openstudio.ds-band-delay";
    const CLAP_DESCRIPTION: &'static str = "DS Studio's split-band delay";
    const CLAP_FEATURES: &'static [ClapFeature] =
        &[ClapFeature::AudioEffect, ClapFeature::Delay, ClapFeature::Filter];
    const VST3_CLASS_ID: [u8; 16] = *b"DSStudioBandDel0";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] =
        &[Vst3SubCategory::Fx, Vst3SubCategory::Delay];
}

pub type DsBandDelay = SmallFx<DsBandDelayKind>;

#[cfg(not(feature = "linked"))]
nih_export_clap!(DsBandDelay);
#[cfg(not(feature = "linked"))]
nih_export_vst3!(DsBandDelay);
os_plugkit::linked_clap_entry!(DsBandDelay);

#[cfg(test)]
mod tests {
    use super::*;

    /// 十个参数、十个控件，全在 420×256 面板的可画区（8..412 × 28..244）里，每个参数正好一个控件；
    /// 两条档位条与下面的旋钮不重叠。
    #[test]
    fn one_control_per_setting_and_all_inside_the_panel() {
        assert_eq!(SPEC.size, (420, 256));
        assert_eq!(SETTINGS.len(), 10);
        assert_eq!(SPEC.controls.len(), SETTINGS.len(), "控件数必须等于参数数");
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
                    let names: &[&str] = names;
                    assert_eq!(names.len() as i32, hi - lo + 1, "{id} 的档数与参数的 {lo}..{hi} 对不上");
                    assert!(*x0 >= 8.0 && *x1 <= 412.0, "{id} 的按钮条左右出了面板");
                    assert!(*y >= 31.0 && *y + SEG_H <= 244.0, "{id} 的按钮条上下出了面板");
                    // 按钮条在频响井下面，不压到井里。
                    assert!(*y >= WELL.bottom(), "{id} 的按钮条压到了频响井");
                }
                _ => panic!("Band Delay 只应有八个旋钮和两条分段按钮"),
            }
        }

        // 反过来：每个参数也都能找到一个控件。
        for setting in SPEC.settings.iter() {
            assert!(SPEC.controls.iter().any(|c| c.id() == setting.id), "{} 没有对应控件", setting.id);
        }

        // 旋钮在档位条下面，名字和值也在面板里。
        let knob_top = KNOB_Y - KNOB_R - 3.0;
        assert!(knob_top > SEG_Y + SEG_H, "旋钮压到了档位条");
        assert!(KNOB_Y + 29.0 + 8.0 <= 244.0, "旋钮数值出了面板");
    }

    /// 低 / 高段的响应用同一组分频点，两个频段在分频点上各 0.5，合起来始终是 1。
    #[test]
    fn the_two_bands_are_complementary_at_the_split() {
        for split in [100.0, 800.0, 8000.0] {
            let (low, high) = band_gains(split, split);
            assert!((low - 0.5).abs() < 1e-6, "分频点上低段不是 -6 dB：{low}");
            assert!((high - 0.5).abs() < 1e-6, "分频点上高段不是 -6 dB：{high}");
            for f in [64.0, 200.0, 2000.0, 16_000.0] {
                let (l, h) = band_gains(f, split);
                assert!((l + h - 1.0).abs() < 1e-5, "两段幅度不互补：{f} Hz");
            }
        }
    }
}
