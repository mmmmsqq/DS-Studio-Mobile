//! DS Tape Echo：DS Studio Mobile 的磁带式回声。DSP 在 [`dsp`]，不碰 `ds-dsp`。
//!
//! 界面照 EPM HNL Tape Echo 的版式重做：深炭灰面板 + 薄荷绿强调色；顶上一条型号 / 状态带
//! （DS TAPE ECHO + 当前磁头与毫秒数），左边一大块 TAPE LOOP 井（四只磁头的分段按钮、每只头的
//! 毫秒读数、按 Time / Feedback 画出的回声串、真实的输出电平条），右边 OUTPUT 井（L / R 电平条、
//! -48..+6 dB 刻度、PEAK 与当前磁头）；中间一条 ECHO TIME / HEAD / DRY SIGNAL 横条；底下一排
//! 十个小旋钮，按原版分成 INPUT · TIME · INTENS · | ECHO · SAT. | BASS · TREBLE | WOBBLE · TONE ·
//! WIDTH 四组，组间有细竖线。DSP 的走带结构见 [`dsp::TapeEcho`]，参数见 [`SETTINGS`]。
//!
//! 原版顶部还有预设下拉框，`ds-kit` 的预设只能画在卡片里，这里为版式让位，没有放预设按钮。

mod dsp;

use std::sync::Arc;

use ds_kit::{Control, Kind, Levels, Mark, Meters, Setting, SmallFx, Sound, Spec, SILENT};
use nih_plug::prelude::*;
use os_ui::{Canvas, Color, Font, Rect};

/// 参数下标：顺序固定（保存状态按顺序读），也和原版面板从左到右的旋钮顺序一致。
const INPUT: usize = 0;
const TIME: usize = 1;
const FEEDBACK: usize = 2;
const MIX: usize = 3;
const SATURATE: usize = 4;
const BASS: usize = 5;
const TREBLE: usize = 6;
const WOW: usize = 7;
const TONE: usize = 8;
const WIDTH: usize = 9;
const HEAD: usize = 10;
const DRY: usize = 11;

/// 参数总数（旋钮 10 + 磁头 / 干声两条分段按钮 2）。
const N: usize = 12;

/// 十二个设置：顺序同 [`INPUT`]..[`DRY`]。
///
/// 前六个是原来的 time / feedback / wow / saturate / tone / mix，id 原样保留；显示名按原版改成
/// TIME / INTENS / WOBBLE / SAT. / TONE / ECHO。后面补上原版最显眼的 INPUT、BASS、TREBLE、
/// WIDTH，以及磁头选择与 DRY SIGNAL 开关。
const SETTINGS: [Setting; N] = [
    Setting { id: "input", name: "Input", range: (-12, 12), start: 0, magnet: Some(0) },
    Setting { id: "time", name: "Time", range: (50, 800), start: 125, magnet: None },
    Setting { id: "feedback", name: "Intensity", range: (0, 90), start: 35, magnet: Some(0) },
    Setting { id: "mix", name: "Echo", range: (0, 100), start: 60, magnet: Some(0) },
    Setting { id: "saturate", name: "Saturate", range: (0, 100), start: 30, magnet: Some(0) },
    Setting { id: "bass", name: "Bass", range: (-12, 12), start: 0, magnet: Some(0) },
    Setting { id: "treble", name: "Treble", range: (-12, 12), start: 0, magnet: Some(0) },
    Setting { id: "wow", name: "Wobble", range: (0, 100), start: 25, magnet: Some(0) },
    Setting { id: "tone", name: "Tone", range: (0, 100), start: 55, magnet: Some(0) },
    Setting { id: "width", name: "Width", range: (0, 100), start: 50, magnet: Some(50) },
    Setting { id: "head", name: "Head", range: (0, 3), start: 2, magnet: None },
    Setting { id: "dry", name: "Dry Signal", range: (0, 1), start: 1, magnet: None },
];

/// 面板 420×256。
const SIZE: (u32, u32) = (420, 256);

/// 标题带的高度。
const HEAD_H: f32 = 26.0;

/// 四块区域：左边 TAPE LOOP、右边 OUTPUT、中间横条、底下一排旋钮。
const TAPE_CARD: Rect = Rect::new(8.0, 30.0, 248.0, 86.0);
const OUT_CARD: Rect = Rect::new(262.0, 30.0, 150.0, 86.0);
const STRIP_CARD: Rect = Rect::new(8.0, 120.0, 404.0, 32.0);
const KNOB_CARD: Rect = Rect::new(8.0, 156.0, 404.0, 84.0);

/// 磁头分段按钮：TAPE LOOP 井里一条，四个等宽的格子。
const HEAD_X0: f32 = 16.0;
const HEAD_X1: f32 = 248.0;
const HEAD_Y: f32 = 44.0;

/// 干声分段按钮：中间横条右侧。
const DRY_X0: f32 = 316.0;
const DRY_X1: f32 = 404.0;
const DRY_Y: f32 = 131.0;

/// 磁头格子的名字（0..3）。
const HEAD_NAMES: &[&str] = &["FREE", "HEAD 1", "HEAD 2", "HEAD 3"];

/// 干声开关的两个名字。
const DRY_NAMES: &[&str] = &["OFF", "ON"];

/// 一排十个小旋钮：cy = 191、r = 16，列距 40。
const KNOB_Y: f32 = 191.0;
const KNOB_R: f32 = 16.0;
const KNOB_X: [f32; 10] = [28.0, 68.0, 108.0, 148.0, 188.0, 228.0, 268.0, 308.0, 348.0, 388.0];

/// 十只旋钮：caption 留一个空格，好让框架不画数值，由 [`paint`] 自己用浅灰小字画在下面。
const CONTROLS: [Control; N] = [
    Control::Knob { id: "input", cx: KNOB_X[0], cy: KNOB_Y, r: KNOB_R, caption: " ", bipolar: true },
    Control::Knob { id: "time", cx: KNOB_X[1], cy: KNOB_Y, r: KNOB_R, caption: " ", bipolar: false },
    Control::Knob { id: "feedback", cx: KNOB_X[2], cy: KNOB_Y, r: KNOB_R, caption: " ", bipolar: false },
    Control::Knob { id: "mix", cx: KNOB_X[3], cy: KNOB_Y, r: KNOB_R, caption: " ", bipolar: false },
    Control::Knob { id: "saturate", cx: KNOB_X[4], cy: KNOB_Y, r: KNOB_R, caption: " ", bipolar: false },
    Control::Knob { id: "bass", cx: KNOB_X[5], cy: KNOB_Y, r: KNOB_R, caption: " ", bipolar: true },
    Control::Knob { id: "treble", cx: KNOB_X[6], cy: KNOB_Y, r: KNOB_R, caption: " ", bipolar: true },
    Control::Knob { id: "wow", cx: KNOB_X[7], cy: KNOB_Y, r: KNOB_R, caption: " ", bipolar: false },
    Control::Knob { id: "tone", cx: KNOB_X[8], cy: KNOB_Y, r: KNOB_R, caption: " ", bipolar: false },
    Control::Knob { id: "width", cx: KNOB_X[9], cy: KNOB_Y, r: KNOB_R, caption: " ", bipolar: false },
    Control::Segments { id: "head", x0: HEAD_X0, x1: HEAD_X1, y: HEAD_Y, names: HEAD_NAMES },
    Control::Segments { id: "dry", x0: DRY_X0, x1: DRY_X1, y: DRY_Y, names: DRY_NAMES },
];

/// 旋钮名字（caption 留空时框架会画数值，所以控件上的 caption 是一个空格）。名字比原版缩写
/// 一档，40 px 一列才放得下。
const LABELS: [(f32, f32, &'static str); 10] = [
    (KNOB_X[0], 161.0, "INPUT"),
    (KNOB_X[1], 161.0, "TIME"),
    (KNOB_X[2], 161.0, "INTENS"),
    (KNOB_X[3], 161.0, "ECHO"),
    (KNOB_X[4], 161.0, "SAT."),
    (KNOB_X[5], 161.0, "BASS"),
    (KNOB_X[6], 161.0, "TREBLE"),
    (KNOB_X[7], 161.0, "WOBBLE"),
    (KNOB_X[8], 161.0, "TONE"),
    (KNOB_X[9], 161.0, "WIDTH"),
];

/// 井里回声串最多画几拍。
const PULSES: usize = 24;

/// 回声串横向抖动（-1..1）：写死的，每帧一样，不闪。
const JITTER: [f32; 8] = [-0.55, 0.9, -0.25, 0.7, -0.9, 0.35, 0.6, -0.4];

// ---------------------------------------------------------------------------------------------------------------
// 配色：深炭灰面板 + 薄荷绿强调色（照原版 HNL Tape Echo）

/// 面板底色：深炭灰的竖向渐变。
const PANEL_TOP: Color = Color::rgb(0x262C2E);
const PANEL_BOTTOM: Color = Color::rgb(0x15191A);
/// 顶部型号带：比面板亮一档。
const HEAD_BG: Color = Color::rgb(0x2E3537);
/// 卡片与它的描边。
const CARD_BG: Color = Color::rgb(0x1B2022);
const CARD_LINE: Color = Color::rgb(0x333D3F);
/// 井里凹槽的底与网格。
const WELL_BG: Color = Color::rgb(0x121617);
const GRID: Color = Color::rgb(0x2A3335);
/// 强调色：薄荷绿（旋钮弧线、选中的磁头、回声串、电平条）。
const ACCENT: Color = Color::rgb(0x9FE7C9);
/// 面板上的亮字 / 淡字 / 警示色（电平条的 +6、+12 刻度）。
const INK: Color = Color::rgb(0xDCE5E2);
const DIM: Color = Color::rgb(0x8B9A9C);
const WARM: Color = Color::rgb(0xE0A08C);

const TITLE: Font = Font::new(11).bold();
const SMALL: Font = Font::new(9).bold();
const TINY: Font = Font::new(6);
const VALUE: Font = Font::new(8).bold();
const FOOT: Font = Font::new(7).bold();

/// 没有工厂预设：原版顶部的预设下拉框不在 `ds-kit` 的卡片模型里，这里为版式让位。
const PRESETS: &[(&str, &[i32])] = &[];

pub const SPEC: &Spec = &Spec {
    name: "DS Tape Echo",
    word: "TAPE ECHO",
    about: "DS Studio's tape echo",
    settings: &SETTINGS,
    version: None,
    any_version: false,
    fields: &[],
    tail: &[],
    blank: None,
    locate: None,
    size: SIZE,
    // 卡片全部由 `backdrop` 自绘（原版的描边圆角卡片带炭灰底，`plug_panel` 的 #333 太亮），
    // 所以这里不登记卡片；顶部也没有预设按钮。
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
    presets: PRESETS,
    // 磁带回声有拖尾：输入停了之后宿主还要继续跑块，回声才收得干净。
    rings: true,
};

/// 存进去的整数和给人看的文字换算：Time 是 ms，Input / Bass / Treble 是 dB，Head / Dry 是名字，
/// 其余都是 %。
fn text(setting: usize, v: i32) -> String {
    match setting {
        INPUT | BASS | TREBLE => format!("{v:+} dB"),
        TIME => format!("{v}ms"),
        HEAD => head_name(v).to_string(),
        DRY => if v == 0 { "OFF".to_string() } else { "ON".to_string() },
        _ => format!("{v}%"),
    }
}

/// 磁头的显示名（0..3 → FREE / HEAD 1..3）；范围外的值当成 3 号头，不 panic。
fn head_name(head: i32) -> &'static str {
    match head {
        0 => "FREE",
        1 => "HEAD 1",
        2 => "HEAD 2",
        _ => "HEAD 3",
    }
}

/// `text` 的逆：认 dB / ms / % 后缀（大小写都认），也认不带后缀的纯数字；Head / Dry 认名字。
/// 最后夹回范围。
fn parse(setting: usize, s: &str) -> Option<i32> {
    let t = s.trim();
    if setting == HEAD {
        return match t.to_ascii_uppercase().as_str() {
            "FREE" | "REC" => Some(0),
            "HEAD 1" | "1" => Some(1),
            "HEAD 2" | "2" => Some(2),
            "HEAD 3" | "3" => Some(3),
            _ => None,
        };
    }
    if setting == DRY {
        return match t.to_ascii_uppercase().as_str() {
            "OFF" | "0" => Some(0),
            "ON" | "1" => Some(1),
            _ => None,
        };
    }
    // 把尾巴上的单位字母和百分号一起去掉，剩下的当数字。
    let t = t.trim_end_matches(|c: char| c.is_ascii_alphabetic() || c == '%').trim();
    let f: f32 = t.parse().ok()?;
    if !f.is_finite() {
        return None;
    }
    let (lo, hi) = SETTINGS.get(setting)?.range;
    Some((f.round() as i32).clamp(lo, hi))
}

struct TapeSound {
    dsp: dsp::TapeEcho,
    v: [i32; N],
    /// 音频线程写、编辑器读的电平（INPUT / OUTPUT 表的来源）。
    meters: Option<Arc<Meters>>,
}

impl Sound for TapeSound {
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
        // 输入峰取自 DSP 处理之前；输出峰在处理之后。两个循环都是顺序读，不分配。
        let mut peak_in = 0.0f32;
        for i in 0..left.len().min(right.len()) {
            peak_in = peak_in.max(left[i].abs()).max(right[i].abs());
        }
        let s = dsp::Settings {
            input_db: v[INPUT] as f64,
            time_ms: v[TIME] as f64,
            feedback: v[FEEDBACK] as f64,
            mix: v[MIX] as f64,
            saturate: v[SATURATE] as f64,
            bass_db: v[BASS] as f64,
            treble_db: v[TREBLE] as f64,
            wow: v[WOW] as f64,
            tone: v[TONE] as f64,
            width: v[WIDTH] as f64,
            head: v[HEAD],
            dry: v[DRY] != 0,
        };
        self.dsp.process(left, right, &s);
        let mut peak_out = 0.0f32;
        for i in 0..left.len().min(right.len()) {
            peak_out = peak_out.max(left[i].abs()).max(right[i].abs());
        }
        if let Some(m) = &self.meters {
            m.set(0.0, peak_db(peak_in), peak_db(peak_out));
        }
    }
}

/// 样点峰值换成 dBFS：低于 -90 dB 的一律记作 -90，免得算出 -inf。
fn peak_db(peak: f32) -> f32 {
    if peak <= 3.162_277_6e-5 {
        SILENT
    } else {
        (20.0 * peak.log10()).clamp(SILENT, 12.0)
    }
}

fn sound(rate: u32, v: &[i32]) -> Box<dyn Sound> {
    let mut s = TapeSound { dsp: dsp::TapeEcho::new(rate as f64), v: [0; N], meters: None };
    s.v = std::array::from_fn(|i| SETTINGS[i].start);
    s.set(v);
    Box::new(s)
}

/// 一张原版那样的卡片：炭灰底、1 px 稍亮的描边、半径 6。
fn card(c: &mut Canvas, r: Rect) {
    c.fill_rrect(r, 6.0, CARD_BG);
    c.stroke_rrect(r.inset(0.5), 6.0, 1.0, CARD_LINE);
}

/// `Spec::backdrop`：面板渐变、顶部型号带、四张卡片、旋钮组的细竖线、页脚横线。
///
/// 卡片不交给 `plug_panel`：原版的卡片是带绿灰调的炭灰（#1B2022），`plug_panel` 的 #333 会亮一档。
fn backdrop(c: &mut Canvas, panel: Rect) {
    c.fill_rect_gradient(panel, PANEL_TOP, PANEL_BOTTOM, 0.0);
    // 顶部型号带：亮一档的横条，下缘一条薄荷细线收边。
    c.fill_rect(Rect::new(0.0, 0.0, panel.w, HEAD_H), HEAD_BG);
    c.fill_rect(Rect::new(0.0, HEAD_H - 1.0, panel.w, 1.0), ACCENT.with_alpha(70));
    // 插件名前面一道薄荷竖条。
    c.fill_rrect(Rect::new(10.0, 7.0, 3.0, 12.0), 1.5, ACCENT);

    card(c, TAPE_CARD);
    card(c, OUT_CARD);
    card(c, STRIP_CARD);
    card(c, KNOB_CARD);

    // 旋钮之间的分组竖线：INTENS.|ECHO、SAT.|BASS、TREBLE|WOBBLE 三处，和原版一样。
    for x in [168.0, 248.0, 328.0] {
        c.fill_rect(Rect::new(x, 171.0, 1.0, 62.0), CARD_LINE);
    }

    // 页脚：一条细线把面板底边和旋钮卡片隔开。
    c.fill_rect(Rect::new(8.0, 243.0, 404.0, 1.0), CARD_LINE);
}

/// 取参数值，缺项时用默认值（`paint` 拿到的是完整一份，这里只是不 panic）。
fn value(v: &[i32], k: usize) -> i32 {
    v.get(k).copied().or_else(|| SETTINGS.get(k).map(|s| s.start)).unwrap_or(0)
}

/// 旋钮下面的小字：dB 带正负号、Time 带 ms、其余带 %。比 `text` 紧凑一档，40 px 一列放得下。
fn knob_text(k: usize, v: i32) -> String {
    match k {
        INPUT | BASS | TREBLE => format!("{v:+}dB"),
        TIME => format!("{v}ms"),
        _ => format!("{v}%"),
    }
}

/// TAPE LOOP 井里的回声串：第 k 拍高度按 `feedback^k` 衰减，横向间距跟磁头实际延迟走，
/// Wow 拧大时整串会轻轻晃。
fn pulse_train(c: &mut Canvas, delay: i32, feedback: i32, wow: i32) {
    let cy = 82.0;
    c.fill_rect(Rect::new(16.0, cy, (HEAD_X1 - HEAD_X0).round(), 1.0), GRID);

    let fb = (feedback.clamp(0, 90) as f32 / 100.0).clamp(0.0, 0.9);
    let delay = delay.clamp(50, 2400) as f32;
    // 间距 14..52 px：Time 越长，回声串排得越开。
    let gap = 14.0 + 38.0 * ((delay - 50.0) / 2350.0).clamp(0.0, 1.0);
    let wobble = (wow.clamp(0, 100) as f32 / 100.0) * 2.5;

    // 先数这一串有几拍：反馈小就只有一两拍，然后把整串居中摆在井里，不挤在左边。
    let mut count = 1;
    while count < PULSES && fb.powi(count as i32) >= 0.01 {
        count += 1;
    }
    let span = gap * (count - 1) as f32;
    let left = HEAD_X0 + ((HEAD_X1 - HEAD_X0 - span) * 0.5).max(0.0);
    for k in 0..count {
        let amp = if k == 0 { 1.0 } else { fb.powi(k as i32) };
        let px = left + gap * k as f32 + JITTER[k % JITTER.len()] * wobble;
        // 反馈很大、拍数很多时不必把整串都塞进井里。
        if px > HEAD_X1 - 2.0 {
            break;
        }
        let h = 2.0 + 7.0 * amp;
        // 光晕 + 实线 + 拍点：越往后越矮、越淡。
        c.fill_rect(Rect::new(px - 1.5, cy - h, 3.0, 2.0 * h), ACCENT.with_alpha(36));
        c.fill_rect(Rect::new(px - 0.5, cy - h, 1.0, 2.0 * h), ACCENT.with_alpha(190));
        if amp > 0.35 {
            c.fill_circle(px, cy, 1.6, ACCENT.with_alpha(220));
        }
    }
}

/// 一条电平槽：凹底、描边、按 `frac`（0..1）从左填薄荷绿。
fn meter_bar(c: &mut Canvas, r: Rect, frac: f32) {
    c.fill_rrect(r, 3.0, WELL_BG);
    c.stroke_rrect(r.inset(0.5), 3.0, 1.0, GRID);
    let w = (r.w - 2.0) * frac.clamp(0.0, 1.0);
    if w > 1.0 {
        c.fill_rrect(Rect::new(r.x + 1.0, r.y + 1.0, w, r.h - 2.0), 2.0, ACCENT.with_alpha(200));
    }
}

/// 刻度数字：0 写成 `0`，正数带 `+`。
fn db_tick(db: i32) -> String {
    if db > 0 { format!("+{db}") } else { format!("{db}") }
}

/// `Spec::paint`：型号带、TAPE LOOP 井（磁头读数 / 回声串 / 电平条）、OUTPUT 表、中间横条读数、
/// 旋钮下面的数值、页脚字标。
fn paint(c: &mut Canvas, _area: Rect, v: &[i32], levels: Levels) {
    let time = value(v, TIME).clamp(50, 800);
    let feedback = value(v, FEEDBACK).clamp(0, 90);
    let wow = value(v, WOW).clamp(0, 100);
    let head = value(v, HEAD).clamp(0, 3);
    let mix = value(v, MIX).clamp(0, 100);
    let dry = value(v, DRY) != 0;
    // 磁头倍数和 DSP 一致：FREE / 1 号头 1×，2 号头 2×，3 号头 3×。
    let mult = dsp::head_mult(head) as i32;
    let delay = time * mult;

    // ---------------- 顶部型号带 ----------------
    c.text(TITLE, 18.0, 2.0, ACCENT, "DS");
    let dw = c.text_width(TITLE, "DS");
    c.text(TITLE, 18.0 + dw + 5.0, 2.0, INK, "TAPE ECHO");
    c.text(TINY, 18.0, 16.0, DIM, "HNL-STYLE · 3 HEADS");
    c.text_right(SMALL, 406.0, 2.0, ACCENT, head_name(head));
    c.text_right(TINY, 406.0, 16.0, DIM, &format!("{delay} ms"));

    // ---------------- TAPE LOOP 井 ----------------
    c.text(TINY, 16.0, 32.0, DIM, "TAPE LOOP");
    c.text_right(TINY, HEAD_X1, 33.0, DIM, "CLICK A HEAD TO SWITCH IT");

    // 磁头上面一条细走带线，选中的磁头再压一个小三角，和原版一样。
    c.fill_rect(Rect::new(HEAD_X0, 40.0, HEAD_X1 - HEAD_X0, 1.0), ACCENT.with_alpha(45));
    let cell = (HEAD_X1 - HEAD_X0) / 4.0;
    let hx = HEAD_X0 + cell * (head as f32 + 0.5);
    c.fill_polygon(&[(hx - 2.5, 40.0), (hx + 2.5, 40.0), (hx, HEAD_Y)], ACCENT);

    // 每只头的毫秒读数：Time = 125 ms 时正好是 125 / 250 / 375，和原版一致。
    for i in 0..4 {
        let cx = HEAD_X0 + cell * (i as f32 + 0.5);
        let label = if i == 0 { "REC".to_string() } else { format!("{} ms", time * i) };
        let ink = if i as i32 == head { ACCENT } else { DIM };
        c.text_center(TINY, Rect::new(cx - cell * 0.5, 64.0, cell, 8.0), ink, &label);
    }

    pulse_train(c, delay, feedback, wow);

    // 输出电平：-30..+12 dB 铺满电平槽，+6 / +12 两格用暖色提醒。
    c.text(TINY, 16.0, 92.0, DIM, "LEVEL");
    let bar = Rect::new(50.0, 93.0, 198.0, 6.0);
    let lvl = levels.output.clamp(-30.0, 12.0);
    meter_bar(c, bar, (lvl + 30.0) / 42.0);
    for db in [-30, -20, -10, 0, 6, 12] {
        let x = bar.x + 6.0 + (db as f32 + 30.0) / 42.0 * (bar.w - 12.0);
        let ink = if db >= 6 { WARM } else { DIM };
        c.text_center(TINY, Rect::new(x - 14.0, 101.0, 28.0, 8.0), ink, &db_tick(db));
    }

    // ---------------- OUTPUT 井 ----------------
    c.text(TINY, 270.0, 32.0, DIM, "OUTPUT");
    let (bx, bw) = (292.0, 112.0);
    // 两条 L / R 都读同一个立体声峰值：`Meters` 只有一对 input / output，没有分声道电平。
    let out_frac = (levels.output.clamp(-48.0, 6.0) + 48.0) / 54.0;
    for (i, name) in ["L", "R"].iter().enumerate() {
        let y = 47.0 + i as f32 * 12.0;
        c.text(TINY, 270.0, y + 1.0, DIM, name);
        meter_bar(c, Rect::new(bx, y, bw, 7.0), out_frac);
    }
    for db in [-48, -36, -24, -12, -6, 0, 6] {
        let x = bx + (db as f32 + 48.0) / 54.0 * bw;
        c.text_center(TINY, Rect::new(x - 10.0, 74.0, 20.0, 8.0), DIM, &db_tick(db));
    }
    c.text(TINY, 270.0, 86.0, DIM, "PEAK");
    let (peak, ink) = if levels.output <= SILENT + 0.5 {
        ("--".to_string(), DIM)
    } else {
        (format!("{:.0} dBFS", levels.output), INK)
    };
    c.text_right(TINY, 404.0, 86.0, ink, &peak);
    c.text(SMALL, 270.0, 99.0, ACCENT, head_name(head));
    c.text_right(TINY, 404.0, 100.0, DIM, &format!("{delay} ms"));

    // ---------------- 中间横条：ECHO TIME / HEAD / DRY SIGNAL ----------------
    c.text(TINY, 16.0, 122.0, DIM, "ECHO TIME");
    c.text(SMALL, 16.0, 131.0, INK, &format!("{time} ms"));
    c.text(TINY, 150.0, 122.0, DIM, "HEAD");
    c.text(SMALL, 150.0, 131.0, ACCENT, &format!("{} · {delay} ms", head_name(head)));
    c.text(TINY, DRY_X0, 122.0, DIM, "DRY SIGNAL");

    // ---------------- 底部十个旋钮的名字 + 数值 ----------------
    // 名字由 `SPEC.labels` 画；数值在这里画，浅灰、比框架的强调色数值小一档。
    for (k, cx) in KNOB_X.iter().enumerate() {
        c.text_center(VALUE, Rect::new(cx - 20.0, 213.0, 40.0, 10.0), INK, &knob_text(k, value(v, k)));
    }

    // ---------------- 页脚 ----------------
    c.text(FOOT, 16.0, 245.0, ACCENT, "DS");
    let fw = c.text_width(FOOT, "DS");
    c.text(FOOT, 16.0 + fw + 4.0, 245.0, DIM, "STUDIO");
    let tail = if dry && mix > 0 {
        format!("TAPE ECHO · v0.5.6 · MIX {mix}%")
    } else {
        "TAPE ECHO · v0.5.6 · DRY".to_string()
    };
    c.text_right(TINY, 404.0, 247.0, DIM, &tail);
}

pub struct DsTapeEchoKind;

impl Kind for DsTapeEchoKind {
    const SPEC: &'static Spec = SPEC;
    const CLAP_ID: &'static str = "org.openstudio.ds-tape-echo";
    const CLAP_DESCRIPTION: &'static str = "DS Studio's tape echo";
    const CLAP_FEATURES: &'static [ClapFeature] = &[ClapFeature::AudioEffect, ClapFeature::Delay];
    const VST3_CLASS_ID: [u8; 16] = *b"DSStudioTapeEch0";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] = &[Vst3SubCategory::Fx, Vst3SubCategory::Delay];
}

pub type DsTapeEcho = SmallFx<DsTapeEchoKind>;

#[cfg(not(feature = "linked"))]
nih_export_clap!(DsTapeEcho);
#[cfg(not(feature = "linked"))]
nih_export_vst3!(DsTapeEcho);
os_plugkit::linked_clap_entry!(DsTapeEcho);

#[cfg(test)]
mod tests {
    use super::*;

    /// 十二个参数、十二个控件，每个参数正好一个控件。
    #[test]
    fn one_control_per_setting() {
        assert_eq!(SPEC.size, (420, 256));
        assert_eq!(SPEC.settings.len(), N);
        assert_eq!(SPEC.controls.len(), N, "控件数必须等于参数数");
        assert_eq!(SPEC.labels.len(), 10, "十个旋钮各一个名字");
        for setting in &SETTINGS {
            assert!(SPEC.controls.iter().any(|c| c.id() == setting.id), "{} 没有对应控件", setting.id);
        }
        for control in &CONTROLS {
            assert!(SETTINGS.iter().any(|s| s.id == control.id()), "{} 没有对应参数", control.id());
        }
    }

    /// 所有控件都在 420×256 面板里；旋钮之间、两组分段按钮都不互相压。
    #[test]
    fn controls_stay_inside_the_panel_and_apart() {
        for control in &CONTROLS {
            match control {
                Control::Knob { id, cx, cy, r, .. } => {
                    let (l, rr) = (*cx - *r - 3.0, *cx + *r + 3.0);
                    let (t, b) = (*cy - *r - 3.0, *cy + *r + 3.0);
                    assert!(l >= 8.0 && rr <= 412.0, "{id} 的左右出了面板：{l}..{rr}");
                    assert!(t >= KNOB_CARD.y && b <= KNOB_CARD.bottom(), "{id} 的上下出了旋钮卡片：{t}..{b}");
                }
                Control::Segments { id, x0, x1, y, .. } => {
                    let (card, top, bot) = if *id == "head" {
                        (TAPE_CARD, *y, *y + 18.0)
                    } else {
                        (STRIP_CARD, *y, *y + 18.0)
                    };
                    assert!(*x0 >= card.x && *x1 <= card.right(), "{id} 的左右出了卡片");
                    assert!(top >= card.y && bot <= card.bottom(), "{id} 的上下出了卡片");
                    assert!(*x0 < *x1, "{id} 没有宽度");
                }
                _ => panic!("DS Tape Echo 只有旋钮和分段按钮"),
            }
        }
        // 旋钮的命中区宽 38，列距 40，正好留 2 px 缝。
        for w in KNOB_X.windows(2) {
            assert!(w[1] - w[0] >= 2.0 * KNOB_R + 6.0, "旋钮压在一起了");
        }
        // 井和卡片不压着彼此。
        assert!(TAPE_CARD.right() < OUT_CARD.x, "TAPE LOOP 与 OUTPUT 压在一起");
        assert!(TAPE_CARD.bottom() < STRIP_CARD.y, "TAPE LOOP 压到了横条");
        assert!(STRIP_CARD.bottom() < KNOB_CARD.y, "横条压到了旋钮");
        assert!(KNOB_CARD.bottom() <= 243.0, "旋钮卡片压到了页脚线");
        // 磁头读数在分段按钮下面、回声串上面。
        assert!(HEAD_Y + 18.0 <= 64.0, "磁头分段按钮压到了毫秒读数");
        assert!(LABELS.iter().all(|(_, y, _)| *y >= KNOB_CARD.y && *y + 12.0 <= KNOB_Y - KNOB_R));
    }

    /// 值文字和打字输入能来回对上；单位、正负号、大小写、名字都认，越界夹回范围。
    #[test]
    fn values_round_trip_through_text() {
        assert_eq!(text(TIME, 125), "125ms");
        assert_eq!(text(FEEDBACK, 35), "35%");
        assert_eq!(text(INPUT, 3), "+3 dB");
        assert_eq!(text(BASS, -2), "-2 dB");
        assert_eq!(text(HEAD, 2), "HEAD 2");
        assert_eq!(text(DRY, 0), "OFF");
        assert_eq!(text(DRY, 1), "ON");

        // 每个参数的默认值都必须原样往返。
        for (i, setting) in SETTINGS.iter().enumerate() {
            assert_eq!(parse(i, &text(i, setting.start)), Some(setting.start), "{}", setting.id);
        }
        assert_eq!(parse(TIME, " 125 MS "), Some(125));
        assert_eq!(parse(INPUT, "3db"), Some(3));
        assert_eq!(parse(INPUT, "+3.0 dB"), Some(3));
        assert_eq!(parse(BASS, "-2 dB"), Some(-2));
        assert_eq!(parse(HEAD, "head 3"), Some(3));
        assert_eq!(parse(HEAD, "FREE"), Some(0));
        assert_eq!(parse(DRY, "on"), Some(1));
        // 夹回范围。
        assert_eq!(parse(TIME, "9999"), Some(800));
        assert_eq!(parse(TIME, "0"), Some(50));
        assert_eq!(parse(FEEDBACK, "200"), Some(90));
        assert_eq!(parse(WOW, "-1"), Some(0));
        assert_eq!(parse(WIDTH, "50"), Some(50));
        // 认不出的输入不猜。
        assert_eq!(parse(TIME, ""), None);
        assert_eq!(parse(TIME, "abc"), None);
        assert_eq!(parse(HEAD, "HEAD 9"), None);
    }

    /// 磁头倍数和 DSP 一致，默认的 HEAD 2 读数就是原版的 250 ms。
    #[test]
    fn head_multipliers_match_the_panel_readout() {
        assert_eq!(dsp::head_mult(0), 1.0);
        assert_eq!(dsp::head_mult(1), 1.0);
        assert_eq!(dsp::head_mult(2), 2.0);
        assert_eq!(dsp::head_mult(3), 3.0);
        assert_eq!(SETTINGS[TIME].start, 125);
        assert_eq!(SETTINGS[HEAD].start, 2);
        assert_eq!(SETTINGS[TIME].start * dsp::head_mult(SETTINGS[HEAD].start) as i32, 250);
    }

    /// 电平的 dBFS 换算：静音兜底 -90，响的信号在 0 dBFS 附近。
    #[test]
    fn peak_db_is_clamped() {
        assert_eq!(peak_db(0.0), SILENT);
        assert_eq!(peak_db(1e-9), SILENT);
        assert!((peak_db(1.0) - 0.0).abs() < 1e-6);
        assert!((peak_db(0.5) + 6.0206).abs() < 0.01);
        assert_eq!(peak_db(4.0), 12.0);
    }
}
