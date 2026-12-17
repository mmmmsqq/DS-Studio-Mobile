//! DS Reverb 2：DS Studio 的立体声算法混响（Freeverb 结构 + 可调房间尺寸 / 衰减 / 阻尼 /
//! 预延迟 / 低切 / 高切 / 早期反射 / 三路输出 / M/S 模式）。
//!
//! DSP 在 [`dsp`] 里，不碰 `ds-dsp`：每声道 8 个带阻尼的梳状并联、4 个全通串联，右声道的梳状再各多
//! 23 个样点做立体声；输入先合成单声道、过一只一阶高通（Low Cut），再经预延迟环形线（最长 200 ms）；
//! 早期反射是同一根环形线上的六个抽头，尾巴是梳状 / 全通的扩散声，两条湿声总线加上干声一共三路，
//! 各自由面板底下的 DRY / EARLY / WET 三根推子调电平，最后按 Mix 交叉、过高切、M/S 宽度与模式。
//! Room Size 改梳状 / 全通的延迟长度，Decay 改反馈量，Damping 改回路低通的系数，三者各管一件事。
//!
//! 外观照 EPSM「ECHO」分类里的 *Choongtai Fruity Reverb 2* 页面（截图
//! `Screenshot_2026-12-12-12-16-45-334_com.choongtai.EPM.jpg`）：暖炭灰面板、铜橙强调色。整块按原图
//! 2 倍重排成 840×520 的高密度画布。卡片里会缩到约 0.47 倍，所以线宽和字号也按 2 倍图给（细线 2 px、
//! 字号 24–32 px）：1 px 的线、12 px 的字缩下去只剩半像素，会碎成锯齿。
//!
//! * 标题带 0..34：红点 + `DS REVERB 2` + 右边一行小字；
//! * 旋钮排 34..140：顶上一排 8 颗半径 26 的旋钮（SIZE / DECAY / DAMP / PRE-DELAY / LOW CUT / HIGH CUT /
//!   WIDTH / MIX），名字由 `paint` 画在 38、数值由框架画在旋钮下面；
//! * 主井 144..364 里那块 800×220 的近黑井：左边线框「房间 / 衰减篮」，右边频谱里的频响曲线，
//!   井底一行读数（六个旋钮加三根推子的当前值；低切 / 高切标在频响下面，不重复）；
//! * 底部 366..518：左边 OUTPUT 卡里是原图那三根竖直推子 DRY / EARLY / WET（行程 116，约 120），右边是
//!   PRESET 条与 STEREO / MID/SIDE / MONO 模式条。
//!
//! 参数 id / 顺序：room、damp、predelay、width、lowcut、mix 保持原来的前六个（保存状态按顺序读），
//! 新增的 decay、hicut、mode 跟在后面，三根推子的 dry、early、wet 追加在最后。`DECAY` 不再是 Room 的
//! 别名，`HIGH CUT` / `MODE` / `DRY` / `EARLY` / `WET` 也都是真的 DSP 参数。十二个参数、十二个控件，
//! 一个参数正好一个控件。

mod dsp;

use ds_kit::{Card, Control, Kind, Levels, Mark, Setting, SmallFx, Sound, Spec};
use nih_plug::prelude::*;
use os_ui::{Canvas, Color, Font, Rect};

/// 参数下标：顺序固定（保存状态按顺序读）。前六个是旧版顺序，随后是 decay / hicut / mode，
/// 最后是三路输出的推子。
const ROOM: usize = 0;
const DAMP: usize = 1;
const PREDELAY: usize = 2;
const WIDTH: usize = 3;
const LOWCUT: usize = 4;
const MIX: usize = 5;
const DECAY: usize = 6;
const HICUT: usize = 7;
const MODE: usize = 8;
const DRY: usize = 9;
const EARLY: usize = 10;
const WET: usize = 11;

/// 十二种设置：房间尺寸（%）、阻尼（%）、预延迟（毫秒）、宽度（%）、低切（Hz）、干湿比（%）、衰减（%）、
/// 高切（Hz）、模式（0 = STEREO、1 = MID/SIDE、2 = MONO），以及三根推子：干声 / 早期反射 / 尾巴（%）。
const SETTINGS: [Setting; 12] = [
    Setting { id: "room", name: "Room Size", range: (0, 100), start: 55, magnet: None },
    Setting { id: "damp", name: "Damping", range: (0, 100), start: 45, magnet: None },
    Setting { id: "predelay", name: "Pre-Delay", range: (0, 200), start: 20, magnet: Some(0) },
    Setting { id: "width", name: "Width", range: (0, 100), start: 90, magnet: None },
    Setting { id: "lowcut", name: "Low Cut", range: (20, 1000), start: 120, magnet: None },
    Setting { id: "mix", name: "Mix", range: (0, 100), start: 30, magnet: Some(0) },
    Setting { id: "decay", name: "Decay", range: (0, 100), start: 55, magnet: None },
    Setting { id: "hicut", name: "High Cut", range: (1000, 20_000), start: 12_000, magnet: None },
    Setting { id: "mode", name: "Mode", range: (0, 2), start: 0, magnet: None },
    Setting { id: "dry", name: "Dry", range: (0, 100), start: 100, magnet: Some(100) },
    Setting { id: "early", name: "Early", range: (0, 100), start: 30, magnet: None },
    Setting { id: "wet", name: "Wet", range: (0, 100), start: 100, magnet: Some(100) },
];

/// 面板 840×520（原来 420×256 的两倍重排）：标题带 0..34、旋钮排 34..140、衰减 / 频响井 144..364，
/// 底部 366..518 是三根推子、预设条与模式条。
const SIZE: (u32, u32) = (840, 520);

/// 标题带高度（32 px 的标题 + 下缘那条 2 px 引线）。
const TITLE_H: f32 = 34.0;

/// 顶部 8 颗旋钮：cy = 88、r = 26，名字画在 38，数值由框架画在 120。
const KNOB_Y: f32 = 88.0;
const KNOB_R: f32 = 26.0;
const KNOB_X: [f32; 8] = [56.0, 160.0, 264.0, 368.0, 472.0, 576.0, 680.0, 784.0];
const KNOB_LABEL_Y: f32 = 38.0;
/// 旋钮排的底边（再往下就是主井）。
const KNOB_STRIP_BOT: f32 = 140.0;

/// 主井：整个面板宽去掉 20 px 的边，800×220。
const WELL: Rect = Rect::new(20.0, 144.0, 800.0, 220.0);

/// 井里左右两块：左边线框衰减篮，右边频响曲线。
const BASKET: Rect = Rect::new(34.0, 168.0, 280.0, 158.0);
const SPECTRUM: Rect = Rect::new(372.0, 176.0, 420.0, 140.0);

/// 井头的说明文字与井底的读数行（读数行压到 340，给 24 px 的频响小字让出位置）。
const WELL_HEAD_Y: f32 = 150.0;
const READ_Y: f32 = 340.0;

/// 底部三根竖直推子：行程 394..510（116 px），名字画在 370，数值写在井底读数里。
const FADER_TOP: f32 = 394.0;
const FADER_BOT: f32 = 510.0;
const FADER_X: [f32; 3] = [90.0, 170.0, 250.0];
const FADER_LABEL_Y: f32 = 370.0;
/// 推子不画刻度（名字和数值另有位置）。
const FADER_MARKS: &[f32] = &[0.25, 0.5, 0.75];

/// 底部三张卡：预设条（必须是第一张，框架在它顶部画预设按钮）、三根推子的 OUTPUT 卡、模式条。
const PRESET_CARD: Card = Card { x0: 336.0, x1: 820.0, y0: 366.0, y1: 414.0, heading: "" };
const FADER_CARD: Card = Card { x0: 20.0, x1: 320.0, y0: 366.0, y1: 518.0, heading: "" };
const MODE_CARD: Card = Card { x0: 336.0, x1: 820.0, y0: 420.0, y1: 490.0, heading: "" };
const CARDS: [Card; 3] = [PRESET_CARD, FADER_CARD, MODE_CARD];

/// 模式分段按钮：卡片里留出左边 `MODE` 标签的位置。
const MODE_X0: f32 = 408.0;
const MODE_X1: f32 = 808.0;
const MODE_Y: f32 = 451.0;

/// 底部那行小字：和原图页脚的提示一个位置（模式条压到 490，给它让出整行）。
const FOOT_Y: f32 = 494.0;

/// 十二个控件：上排八颗旋钮（按图里的名字排列）+ 底部 DRY / EARLY / WET 三根推子 + 模式分段按钮。
const CONTROLS: [Control; 12] = [
    Control::Knob { id: "room", cx: KNOB_X[0], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "decay", cx: KNOB_X[1], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "damp", cx: KNOB_X[2], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "predelay", cx: KNOB_X[3], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "lowcut", cx: KNOB_X[4], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "hicut", cx: KNOB_X[5], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "width", cx: KNOB_X[6], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "mix", cx: KNOB_X[7], cy: KNOB_Y, r: KNOB_R, caption: "", bipolar: false },
    Control::Fader {
        id: "dry",
        x: FADER_X[0],
        top: FADER_TOP,
        bot: FADER_BOT,
        label: "",
        col: FADER_DRY,
        bipolar: false,
        marks: FADER_MARKS,
    },
    Control::Fader {
        id: "early",
        x: FADER_X[1],
        top: FADER_TOP,
        bot: FADER_BOT,
        label: "",
        col: FADER_ER,
        bipolar: false,
        marks: FADER_MARKS,
    },
    Control::Fader {
        id: "wet",
        x: FADER_X[2],
        top: FADER_TOP,
        bot: FADER_BOT,
        label: "",
        col: FADER_WET,
        bipolar: false,
        marks: FADER_MARKS,
    },
    Control::Segments { id: "mode", x0: MODE_X0, x1: MODE_X1, y: MODE_Y, names: &MODE_NAMES },
];

/// 旋钮名字（caption 留空，好让框架把实时数值画在旋钮下面；名字由 `paint` 用 24 px 画在旋钮上方）。
const KNOB_LABELS: [(f32, f32, &str); 8] = [
    (KNOB_X[0], KNOB_LABEL_Y, "SIZE"),
    (KNOB_X[1], KNOB_LABEL_Y, "DECAY"),
    (KNOB_X[2], KNOB_LABEL_Y, "DAMP"),
    (KNOB_X[3], KNOB_LABEL_Y, "PRE-DELAY"),
    (KNOB_X[4], KNOB_LABEL_Y, "LOW CUT"),
    (KNOB_X[5], KNOB_LABEL_Y, "HIGH CUT"),
    (KNOB_X[6], KNOB_LABEL_Y, "WIDTH"),
    (KNOB_X[7], KNOB_LABEL_Y, "MIX"),
];

/// 三根推子的名字，顺序同 [`FADER_X`]。
const FADER_NAMES: [&str; 3] = ["DRY", "EARLY", "WET"];

/// 模式的三个名字，顺序就是参数值 0..2。
const MODE_NAMES: [&str; 3] = ["STEREO", "MID/SIDE", "MONO"];

// ---------------------------------------------------------------------------------------------------------------
// 配色：暖炭灰面板 + 铜橙强调（照 Fruity Reverb 2 的暗色页面）

/// 面板底色：暖炭灰的竖向渐变。
const PANEL_TOP: Color = Color::rgb(0x2C2926);
const PANEL_BOTTOM: Color = Color::rgb(0x171615);
/// 标题带和顶上一排旋钮的底：比面板亮 / 暗一档。
const HEAD: Color = Color::rgb(0x35312D);
const KNOB_STRIP: Color = Color::rgb(0x201E1C);
const HEAD_LINE: Color = Color::rgb(0x4B4339);
/// 主井的底、边与网格。
const WELL_TOP: Color = Color::rgb(0x171412);
const WELL_BOTTOM: Color = Color::rgb(0x0D0C0B);
const WELL_LINE: Color = Color::rgb(0x3B342D);
const GRID: Color = Color::rgb(0x2A2520);
/// 竖分隔线。
const STRIP_LINE: Color = Color::rgb(0x312C27);
/// 强调色：铜橙（标题、旋钮弧线、数值、衰减篮、频响曲线）。
const ACCENT: Color = Color::rgb(0xD6A05E);
/// 三根推子的颜色：干声压暗一点，早期反射中间调，尾巴最亮（强调色）。
const FADER_DRY: Color = Color::rgb(0x9C8B74);
const FADER_ER: Color = Color::rgb(0xC08F55);
const FADER_WET: Color = Color::rgb(0xE8B877);
/// 面板上的亮字 / 淡字 / 更淡的小字。
const INK: Color = Color::rgb(0xE7DFD3);
const DIM: Color = Color::rgb(0x998D7E);
const FAINT: Color = Color::rgb(0x665D53);
/// 左上角的小指示灯：截图里那颗暗红点。
const LED: Color = Color::rgb(0xC05A54);

/// 标题、副标题、控件名字、井里的读数：这块画布是 2 倍大，字也按 2 倍图给（24–32 px）。
const TITLE: Font = Font::new(32).bold();
const SUB: Font = Font::new(24).bold();
const LABEL: Font = Font::new(24).bold();
const READ: Font = Font::new(24);

/// 四个工厂预设：名字 + 十二个整数，顺序同 [`SETTINGS`]
/// （room, damp, predelay, width, lowcut, mix, decay, hicut, mode, dry, early, wet）。
const PRESETS: &[(&str, &[i32])] = &[
    ("Vocal Plate", &[45, 50, 20, 70, 150, 30, 52, 9000, 0, 100, 35, 100]),
    ("Big Hall", &[85, 40, 40, 100, 80, 35, 82, 12000, 0, 100, 45, 100]),
    ("Tight Room", &[22, 65, 5, 45, 200, 25, 30, 7000, 0, 100, 55, 100]),
    ("Dark Plate", &[55, 70, 30, 80, 120, 40, 65, 4500, 1, 100, 30, 85]),
];

pub const SPEC: &Spec = &Spec {
    name: "DS Fruity Reverb 2",
    word: "REVERB",
    about: "DS Studio's reverb",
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
    mark: Mark { x: 812.0, y: 508.0, anchor: 1.0, stacked: false },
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
    // 混响拖尾：输入停了之后宿主还要继续跑块，尾巴才收得干净。
    rings: true,
};

/// 存进去的整数和给人看的文字换算：Room / Damp / Decay / Width / Mix / Dry / Early / Wet 是 %，
/// Pre-Delay 是 ms，Low Cut / High Cut 整百用 kHz（保留一位），其余用 Hz，Mode 是名字。
fn text(setting: usize, v: i32) -> String {
    match setting {
        ROOM | DAMP | DECAY | WIDTH | MIX | DRY | EARLY | WET => format!("{v}%"),
        PREDELAY => format!("{v}ms"),
        LOWCUT | HICUT => hz_text(v),
        MODE => match v {
            0 => MODE_NAMES[0].to_owned(),
            1 => MODE_NAMES[1].to_owned(),
            _ => MODE_NAMES[2].to_owned(),
        },
        _ => format!("{v}"),
    }
}

/// Hz 的短写法：`120Hz` / `1.2kHz` / `12.0kHz`（整百才用 kHz，和原来的 `text` 一致）。
fn hz_text(v: i32) -> String {
    if v >= 1000 && v % 1000 == 0 { format!("{:.1}kHz", v as f32 / 1000.0) } else { format!("{v}Hz") }
}

/// `text` 的逆：Mode 认名字，其余认 kHz / Hz / ms / % 后缀（大小写都认），也认不带后缀的纯数字，
/// 最后夹回范围。
fn parse(setting: usize, s: &str) -> Option<i32> {
    let t = s.trim();
    if setting == MODE {
        let low = t.to_ascii_lowercase();
        return match low.as_str() {
            "stereo" | "st" => Some(0),
            "mid/side" | "mid-side" | "midside" | "m/s" | "ms" => Some(1),
            "mono" | "m" => Some(2),
            _ => {
                let f: f64 = low.parse().ok()?;
                if !f.is_finite() {
                    return None;
                }
                Some((f.round() as i32).clamp(0, 2))
            }
        };
    }

    let lower = t.to_ascii_lowercase();
    let (num, scale) = if let Some(x) = lower.strip_suffix("khz") {
        (x, 1000.0)
    } else {
        (lower.as_str(), 1.0)
    };
    // 其余单位（hz / ms / %）一并去掉，只留数字。
    let num = num.trim().trim_end_matches(|c: char| c.is_ascii_alphabetic() || c == '%').trim();
    let f: f64 = num.parse().ok()?;
    if !f.is_finite() {
        return None;
    }
    let (lo, hi) = SETTINGS.get(setting)?.range;
    Some((f * scale).round().clamp(lo as f64, hi as f64) as i32)
}

struct Reverb2Sound {
    dsp: dsp::Reverb2,
    v: [i32; 12],
}

impl Sound for Reverb2Sound {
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
            dsp::Params {
                room: v[ROOM] as f64,
                damp: v[DAMP] as f64,
                predelay_ms: v[PREDELAY] as f64,
                width: v[WIDTH] as f64,
                lowcut_hz: v[LOWCUT] as f64,
                mix: v[MIX] as f64,
                decay: v[DECAY] as f64,
                highcut_hz: v[HICUT] as f64,
                mode: v[MODE].clamp(0, 2) as u8,
                dry: v[DRY] as f64,
                early: v[EARLY] as f64,
                wet: v[WET] as f64,
            },
        );
    }
}

fn sound(rate: u32, v: &[i32]) -> Box<dyn Sound> {
    let mut s = Reverb2Sound { dsp: dsp::Reverb2::new(rate as f64), v: [0; 12] };
    s.v = std::array::from_fn(|i| SETTINGS[i].start);
    s.set(v);
    Box::new(s)
}

/// 给人看的衰减时间（秒）：只用于井头的读数，实际尾巴由梳状反馈决定。Decay 越大越慢，Room Size
/// 大一点也会让声音在房间里多走一会儿。
fn tail_seconds(room: i32, decay: i32) -> f32 {
    let d = decay.clamp(0, 100) as f32 / 100.0;
    let r = room.clamp(0, 100) as f32 / 100.0;
    0.3 + 6.0 * d.powf(1.6) * (0.8 + 0.4 * r)
}

/// 取最近的偶数坐标：2 px 的竖线 / 横线落在偶数上，整数倍缩放下才不会糊成两像素。
fn even(x: f32) -> f32 {
    (x / 2.0).round() * 2.0
}

/// `Spec::backdrop`：竖向渐变、标题带、顶上一排旋钮的暗条与分隔线、主井的底与网格。
fn backdrop(c: &mut Canvas, panel: Rect) {
    c.fill_rect_gradient(panel, PANEL_TOP, PANEL_BOTTOM, 0.0);
    // 标题带：亮一档，下缘一条暖色细线（2 px）。
    c.fill_rect(Rect::new(0.0, 0.0, panel.w, TITLE_H), HEAD);
    c.fill_rect(Rect::new(0.0, TITLE_H - 2.0, panel.w, 2.0), HEAD_LINE);
    // 旋钮排的底：比面板暗一点，按两颗旋钮的中线画竖分隔线，照图里的格子感。
    c.fill_rect(Rect::new(0.0, TITLE_H, panel.w, KNOB_STRIP_BOT - TITLE_H), KNOB_STRIP);
    for i in 0..(KNOB_X.len() - 1) {
        let x = even((KNOB_X[i] + KNOB_X[i + 1]) / 2.0);
        // 从名字底下才开始，24 px 的名字旁边不再穿一条竖线。
        c.fill_rect(Rect::new(x, 60.0, 2.0, KNOB_STRIP_BOT - 60.0), STRIP_LINE);
    }
    c.fill_rect(Rect::new(0.0, KNOB_STRIP_BOT, panel.w, 4.0), PANEL_TOP.shade(-0.04));

    // 主井：近黑圆角底、3 px 暖灰边、低对比网格（2 px）。
    c.fill_rect_gradient(WELL, WELL_TOP, WELL_BOTTOM, 8.0);
    c.stroke_rrect(WELL.inset(1.5), 8.0, 3.0, WELL_LINE);
    for i in 1..8 {
        let x = even(WELL.x + WELL.w * i as f32 / 8.0);
        // 网格停在频响底边，别穿进井头 / 井底那两行 24 px 的字。
        c.fill_rect(Rect::new(x, WELL.y + 26.0, 2.0, SPECTRUM.bottom() - (WELL.y + 26.0)), GRID);
    }
    for i in 1..4 {
        let y = even(WELL.y + WELL.h * i as f32 / 5.0);
        c.fill_rect(Rect::new(WELL.x + 4.0, y, WELL.w - 8.0, 2.0), GRID);
    }
    // 井里两块之间的细分隔线，以及读数行上面那条。
    c.fill_rect(Rect::new(344.0, WELL.y + 22.0, 2.0, 160.0), WELL_LINE.with_alpha(90));
    c.fill_rect(Rect::new(WELL.x + 8.0, READ_Y - 4.0, WELL.w - 16.0, 2.0), WELL_LINE.with_alpha(70));
}

/// 一条闭合椭圆，`segments` 个点。用于线框篮的环。
fn ellipse(c: &mut Canvas, cx: f32, cy: f32, rx: f32, ry: f32, color: Color) {
    let mut pts = [(0.0f32, 0.0f32); 49];
    for (i, p) in pts.iter_mut().enumerate() {
        let a = i as f32 / 48.0 * std::f32::consts::TAU;
        *p = (cx + rx * a.cos(), cy + ry * a.sin());
    }
    c.polyline(&pts, 2.0, color);
}

/// 线框「衰减篮」：三层椭圆环 + 一圈竖向筋，照截图里那只近景线框桶。顶环最宽，往下收窄；
/// 前面的环和筋亮一点，后面的压暗，看起来有纵深。Room Size 把桶口撑大，Decay 把桶底压低，
/// 所以旋钮动的时候井里也跟着变。
fn basket(c: &mut Canvas, r: Rect, room: i32, decay: i32) {
    if r.w < 8.0 || r.h < 8.0 {
        return;
    }
    let room = room.clamp(0, 100) as f32 / 100.0;
    let decay = decay.clamp(0, 100) as f32 / 100.0;
    let cx = r.cx();
    // 位置按篮子的高度取比例，换多大的井都不会跑出去：顶环在 0.16、低环落到 0.8 左右，
    // 篮子里外都留一指的余地。
    let top_y = r.y + r.h * 0.16;
    let mid_y = top_y + r.h * (0.20 + 0.08 * decay);
    let low_y = mid_y + r.h * (0.24 + 0.10 * decay);
    let top = (r.w * (0.30 + 0.10 * room), r.h * (0.095 + 0.03 * room));
    let mid = (top.0 * 0.84, top.1 * 0.86);
    let low = (top.0 * 0.58, top.1 * 0.62);

    // 桶底的软光，让线框不是浮在纯黑上。
    c.fill_radial(
        Rect::new(cx - r.w * 0.34, low_y - 4.0, r.w * 0.68, 22.0),
        ACCENT.with_alpha(20),
        ACCENT.with_alpha(0),
    );

    // 环：中间一圈略暗，顶环和底环用强调色，底部再补一圈更小的环。
    ellipse(c, cx, top_y, top.0, top.1, ACCENT.with_alpha(165));
    ellipse(c, cx, mid_y, mid.0, mid.1, ACCENT.with_alpha(92));
    ellipse(c, cx, low_y, low.0, low.1, ACCENT.with_alpha(120));
    ellipse(c, cx, low_y + 6.0, low.0 * 0.72, low.1 * 0.70, ACCENT.with_alpha(62));

    // 16 根筋：从顶环走到中环，再收到低环；后半个圆压暗。
    for i in 0..16 {
        let a = i as f32 / 16.0 * std::f32::consts::TAU;
        let (sin, cos) = a.sin_cos();
        let back = sin < 0.0;
        let col = if back { ACCENT.with_alpha(55) } else { ACCENT.with_alpha(118) };
        let p0 = (cx + top.0 * cos, top_y + top.1 * sin);
        let p1 = (cx + mid.0 * cos, mid_y + mid.1 * sin);
        let p2 = (cx + low.0 * cos, low_y + low.1 * sin);
        c.line(p0.0, p0.1, p1.0, p1.1, 2.0, col);
        c.line(p1.0, p1.1, p2.0, p2.1, 2.0, col);
    }

    // 顶环前方一小段高光，像截图里线框最上沿的反光。这里沿椭圆取点，不能用圆形 arc，
    // 否则半径按宽半轴算，弧会冲出线框篮。
    let mut rim = [(0.0f32, 0.0f32); 17];
    for (i, p) in rim.iter_mut().enumerate() {
        let a = 0.18 + (std::f32::consts::PI - 0.36) * i as f32 / 16.0;
        *p = (cx + top.0 * a.cos(), top_y + top.1 * a.sin());
    }
    c.polyline(&rim, 3.0, ACCENT.with_alpha(220));
}

/// 对数频率轴：20 Hz 在左端、20 kHz 在右端。
fn freq_x(r: Rect, hz: f32) -> f32 {
    let u = (hz.clamp(20.0, 20_000.0) / 20.0).log10() / 1000.0f32.log10();
    r.x + r.w * u
}

/// 湿声的频响：一阶低切（高通）乘一阶高切（低通），在对数轴上画出来。曲线下面垫一层淡铜色。
fn spectrum(c: &mut Canvas, r: Rect, lowcut: f32, highcut: f32) {
    if r.w < 8.0 || r.h < 8.0 {
        return;
    }
    let lc = lowcut.clamp(20.0, 1000.0);
    let hc = highcut.clamp(1000.0, 20_000.0);
    let steps = 160;
    let mut line: Vec<(f32, f32)> = Vec::with_capacity(steps + 1);
    for i in 0..=steps {
        let u = i as f32 / steps as f32;
        let hz = 20.0 * 1000.0f32.powf(u);
        let hp = hz / (hz * hz + lc * lc).sqrt();
        let lp = 1.0 / (1.0 + (hz / hc) * (hz / hc)).sqrt();
        let y = r.bottom() - r.h * (hp * lp).clamp(0.0, 1.0);
        line.push((r.x + r.w * u, y));
    }
    let mut fill = line.clone();
    fill.push((r.right(), r.bottom()));
    fill.push((r.x, r.bottom()));
    c.fill_polygon(&fill, ACCENT.with_alpha(18));
    c.polyline(&line, 4.0, ACCENT.with_alpha(205));

    // 低切 / 高切的竖标。
    for hz in [lc, hc] {
        let x = even(freq_x(r, hz));
        c.fill_rect(Rect::new(x, r.y, 2.0, r.h), ACCENT.with_alpha(110));
    }
    // 刻度：100 / 1k / 10k。
    for hz in [100.0f32, 1000.0, 10_000.0] {
        let x = even(freq_x(r, hz));
        c.fill_rect(Rect::new(x, r.bottom().round(), 2.0, 4.0), FAINT);
    }
}

/// `Spec::paint`：标题、旋钮名字、井里的衰减篮 / 频响 / 读数、推子名字、MODE 标签与页脚。
fn paint(c: &mut Canvas, _area: Rect, v: &[i32], _levels: Levels) {
    let room = v.get(ROOM).copied().unwrap_or(55);
    let damp = v.get(DAMP).copied().unwrap_or(45);
    let predelay = v.get(PREDELAY).copied().unwrap_or(20);
    let width = v.get(WIDTH).copied().unwrap_or(90);
    let lowcut = v.get(LOWCUT).copied().unwrap_or(120);
    let mix = v.get(MIX).copied().unwrap_or(30);
    let decay = v.get(DECAY).copied().unwrap_or(55);
    let hicut = v.get(HICUT).copied().unwrap_or(12_000);
    let dry = v.get(DRY).copied().unwrap_or(100);
    let early = v.get(EARLY).copied().unwrap_or(30);
    let wet = v.get(WET).copied().unwrap_or(100);
    let lh = c.line_height(LABEL);

    // 标题带：红色小灯 + 名字，右边一行小字说明这是 Fruity Reverb 2 式页面（字号 2 倍，灯也按 2 倍给）。
    c.fill_circle(24.0, 17.0, 8.0, LED);
    c.fill_circle(24.0, 17.0, 3.6, LED.shade(0.35));
    c.text(TITLE, 38.0, 5.0, INK, "DS REVERB 2");
    c.text_right(SUB, 812.0, 9.0, DIM, "FRUITY REVERB 2 · ECHO");
    // 标题下的一小段铜色引线，和左上角竖条一个意思。
    c.fill_rect(Rect::new(38.0, 28.0, 52.0, 2.0), ACCENT.with_alpha(150));

    // 旋钮名字：24 px 压在每颗旋钮上方（数值由框架画在旋钮下面）。
    for &(cx, y, name) in &KNOB_LABELS {
        c.text_center(LABEL, Rect::new(cx - 40.0, y, 80.0, lh), DIM, name);
    }

    // 井头：左边说明这块是衰减篮，中间是频响，右边按 Decay / Room 算一个标称尾巴时长。
    c.text(READ, WELL.x + 10.0, WELL_HEAD_Y, DIM, "DECAY FIELD");
    c.text(READ, SPECTRUM.x, WELL_HEAD_Y, DIM, "SPECTRUM");
    let secs = format!("TAIL {:.1}s", tail_seconds(room, decay));
    c.text_right(READ, WELL.right() - 10.0, WELL_HEAD_Y, ACCENT, &secs);

    // 线框篮 + 右边的频响。
    basket(c, BASKET, room, decay);
    spectrum(c, SPECTRUM, lowcut as f32, hicut as f32);

    // 频响两端的小字：低切 / 高切的实际值（井底读数不再重复这两项）。
    c.text(READ, freq_x(SPECTRUM, lowcut.clamp(20, 1000) as f32) + 3.0, SPECTRUM.bottom() + 2.0, DIM, &hz_text(lowcut));
    c.text_right(READ, SPECTRUM.right(), SPECTRUM.bottom() + 2.0, DIM, &hz_text(hicut));

    // 井底读数：左边六个旋钮的摘要，右边三根推子的电平。字号 2 倍后这行只有 780 px，放不下十一个
    // 带名字的值：低切 / 高切在频响下面已经标了，这里只留剩下的六个旋钮，推子值没有别处显示，必须留。
    // 分隔点不另加空格（Cuprum 比 Barlow 宽一截），全拉满也塞得进 780 px。
    let read = format!("SIZE {room}·DAMP {damp}·DEC {decay}·PRE {predelay}ms·W {width}·MIX {mix}");
    c.text(READ, WELL.x + 10.0, READ_Y, INK, &read);
    c.text_right(READ, WELL.right() - 10.0, READ_Y, ACCENT, &format!("DRY {dry} ER {early} WET {wet}"));

    // 底部：三根推子的名字、MODE 标签，以及页脚那行提示。
    for (i, name) in FADER_NAMES.iter().enumerate() {
        c.text_center(LABEL, Rect::new(FADER_X[i] - 40.0, FADER_LABEL_Y, 80.0, lh), DIM, name);
    }
    c.text_mid(LABEL, 350.0, MODE_Y + 9.0, DIM, "MODE");
    c.text(READ, 336.0, FOOT_Y, FAINT, "12 CONTROLS · DRY / EARLY / WET ON THREE BUSES");
}

pub struct DsReverb2Kind;

impl Kind for DsReverb2Kind {
    const SPEC: &'static Spec = SPEC;
    const CLAP_ID: &'static str = "org.openstudio.ds-reverb-2";
    const CLAP_DESCRIPTION: &'static str = "DS Studio's reverb";
    const CLAP_FEATURES: &'static [ClapFeature] = &[ClapFeature::AudioEffect, ClapFeature::Reverb];
    const VST3_CLASS_ID: [u8; 16] = *b"DSStudioReverb20";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] = &[Vst3SubCategory::Fx, Vst3SubCategory::Reverb];
}

pub type DsReverb2 = SmallFx<DsReverb2Kind>;

#[cfg(not(feature = "linked"))]
nih_export_clap!(DsReverb2);
#[cfg(not(feature = "linked"))]
nih_export_vst3!(DsReverb2);
// 编进宿主里时用它（`linked`），和别的 ds 插件一样。
os_plugkit::linked_clap_entry!(DsReverb2);

#[cfg(test)]
mod tests {
    use super::*;

    /// 十二个参数、十二个控件，每个参数正好一个控件，id 对得上；八颗旋钮 + 三根推子 + 一个模式条。
    #[test]
    fn one_control_per_setting() {
        assert_eq!(SPEC.size, (840, 520), "面板要按 2 倍重排成 840×520");
        assert_eq!(DsReverb2Kind::CLAP_ID, "org.openstudio.ds-reverb-2", "CLAP id 不能改");
        assert_eq!(SPEC.settings.len(), 12);
        assert!(SPEC.settings.len() <= 20, "参数总数不能超过 20");
        assert_eq!(SPEC.controls.len(), SETTINGS.len(), "控件数必须等于参数数");
        assert!(SPEC.labels.is_empty(), "旋钮名字由 paint 画，不再用框架的 caption");

        let knobs = SPEC.controls.iter().filter(|c| matches!(c, Control::Knob { .. })).count();
        let faders = SPEC.controls.iter().filter(|c| matches!(c, Control::Fader { .. })).count();
        let segments = SPEC.controls.iter().filter(|c| matches!(c, Control::Segments { .. })).count();
        assert_eq!((knobs, faders, segments), (8, 3, 1));
        assert_eq!(KNOB_LABELS.len(), knobs, "每颗旋钮一个名字");
        assert_eq!(FADER_NAMES.len(), faders, "每根推子一个名字");

        for setting in SPEC.settings {
            let n = SPEC.controls.iter().filter(|c| c.id() == setting.id).count();
            assert_eq!(n, 1, "{} 应该正好一个控件", setting.id);
        }
        for control in SPEC.controls {
            assert!(SPEC.settings.iter().any(|s| s.id == control.id()), "{} 没有对应的参数", control.id());
        }
        // 三根推子各接一个 DSP 参数，不能是摆设。
        for (i, name) in FADER_NAMES.iter().enumerate() {
            let id = ["dry", "early", "wet"][i];
            assert!(SPEC.settings.iter().any(|s| s.id == id), "{name} 没有对应的参数");
            let Some(setting) = SPEC.settings.iter().find(|s| s.id == id) else {
                panic!("{name} 没有对应的参数");
            };
            assert_eq!(setting.range, (0, 100));
        }
    }

    /// 控件都在面板里、互不重叠：旋钮在旋钮排里，推子在 OUTPUT 卡里（行程 116），井 800×220，
    /// 模式条在模式卡里，预设条在第一张卡上。
    #[test]
    fn controls_sit_inside_the_panel() {
        let (pw, ph) = (SPEC.size.0 as f32, SPEC.size.1 as f32);
        let mut knob_xs: Vec<f32> = Vec::new();
        let mut fader_xs: Vec<f32> = Vec::new();
        for control in SPEC.controls {
            match control {
                Control::Knob { id, cx, cy, r, .. } => {
                    assert!(*r >= 24.0 && *r <= 32.0, "{id} 的半径 {r} 不在 24..32");
                    let (l, rr) = (*cx - *r - 3.0, *cx + *r + 3.0);
                    let (t, b) = (*cy - *r - 3.0, *cy + *r + 6.0 + 13.0);
                    assert!(l >= 8.0 && rr <= pw - 8.0, "{id} 的左右出了面板：{l}..{rr}");
                    assert!(t >= TITLE_H && b <= WELL.y, "{id} 的上下出了旋钮排：{t}..{b}");
                    knob_xs.push(*cx);
                }
                Control::Fader { id, x, top, bot, label, .. } => {
                    assert!(matches!(*id, "dry" | "early" | "wet"), "多余的推子 {id}");
                    assert_eq!(*label, "", "推子名字由 paint 画，不交给框架（字号太小）");
                    assert!(bot - top >= 110.0, "{id} 的行程只有 {} px，太短", bot - top);
                    // 命中区是 x ± 11、top - 8..bot + 8。
                    assert!(x - 11.0 >= FADER_CARD.x0 && x + 11.0 <= FADER_CARD.x1, "{id} 的左右出了卡片");
                    assert!(top - 8.0 >= FADER_CARD.y0 && bot + 8.0 <= FADER_CARD.y1, "{id} 的上下出了卡片");
                    // 名字画在 370、24 px 字号，大写字高约 17 px，不能压到推子轨道（top - 4）。
                    assert!(FADER_LABEL_Y + 17.0 <= top - 4.0, "{id} 的名字压到了推子");
                    fader_xs.push(*x);
                }
                Control::Segments { id, x0, x1, y, names } => {
                    assert_eq!(*id, "mode");
                    assert_eq!(names.len(), 3);
                    assert!(*x0 >= MODE_CARD.x0 && *x1 <= MODE_CARD.x1, "模式条出了卡片");
                    assert!(*y >= MODE_CARD.y0 && *y + 18.0 <= MODE_CARD.y1, "模式条出了卡片");
                }
                _ => panic!("DS Reverb 2 只有旋钮、推子和模式条"),
            }
        }
        // 八颗旋钮等距、互不挨着；三根推子也一样。
        knob_xs.sort_by(f32::total_cmp);
        for w in knob_xs.windows(2) {
            assert!(w[1] - w[0] >= 3.0 * KNOB_R, "旋钮挨太近：{} 与 {}", w[0], w[1]);
        }
        fader_xs.sort_by(f32::total_cmp);
        for w in fader_xs.windows(2) {
            assert!(w[1] - w[0] >= 50.0, "推子挨太近：{} 与 {}", w[0], w[1]);
        }
        // 每颗旋钮都有自己的名字，且名字在旋钮上方。
        for &(cx, y, name) in &KNOB_LABELS {
            let knob = SPEC
                .controls
                .iter()
                .filter_map(|c| match c {
                    Control::Knob { cx: kx, cy, r, .. } if *kx == cx && *cy > y => Some((*cy, *r)),
                    _ => None,
                })
                .min_by(|a, b| a.0.total_cmp(&b.0));
            let (cy, r) = knob.unwrap_or_else(|| panic!("{name} 没有对应的旋钮"));
            assert!(y + 17.0 <= cy - r, "{name} 的名字压到旋钮上了：{y} >= {cy} - {r}");
            assert!(cx - 40.0 >= 8.0 && cx + 40.0 <= pw - 8.0, "{name} 的名字太靠边：{cx}");
        }

        // 井：800×220，整块在面板里，线框篮 / 频响 / 读数都在井里。
        assert!(WELL.y >= KNOB_STRIP_BOT, "井压到了旋钮排");
        assert_eq!(WELL.w, 800.0);
        assert_eq!(WELL.h, 220.0);
        assert!(WELL.x >= 8.0 && WELL.right() <= pw - 8.0 && WELL.bottom() <= ph, "井出了面板");
        for (name, r) in [("线框篮", BASKET), ("频响", SPECTRUM)] {
            assert!(r.x >= WELL.x && r.right() <= WELL.right(), "{name} 出了井");
            assert!(r.y >= WELL.y && r.bottom() <= WELL.bottom(), "{name} 出了井");
            assert!(r.w >= 200.0 && r.h >= 120.0, "{name} 太小：{}×{}", r.w, r.h);
        }
        assert!(BASKET.right() + 16.0 <= SPECTRUM.x, "线框篮和频响挤在一起");
        assert!(SPECTRUM.bottom() + 14.0 <= READ_Y, "频响的刻度压到了读数");
        assert!(READ_Y + 22.0 <= WELL.bottom(), "读数不在井底");
        assert!(WELL_HEAD_Y >= WELL.y && WELL_HEAD_Y + 17.0 <= BASKET.y, "井头的字压到了篮子上");

        // 卡片：都在面板里，预设条在第一张卡上，三张卡不重叠。
        assert_eq!(CARDS[0].x0, PRESET_CARD.x0, "预设按钮画在第一张卡上");
        for card in SPEC.cards {
            assert!(card.x0 >= 8.0 && card.x1 <= pw - 8.0, "卡片左右出了面板");
            assert!(card.y0 >= WELL.bottom() + 2.0, "卡片压到了井");
            assert!(card.y1 <= ph - 2.0, "卡片下沿出了面板");
        }
        // 预设按钮：卡顶 + 8 起一行 17 px 高。
        assert!(PRESET_CARD.y1 - (PRESET_CARD.y0 + 8.0) >= 17.0, "预设卡放不下一行按钮");
        assert!(FADER_CARD.y1 >= FADER_BOT + 8.0, "先于推子的卡片下沿");
        assert!(MODE_CARD.y0 >= PRESET_CARD.y1 + 2.0, "预设条和模式条叠在一起");
        assert!(FOOT_Y + 14.0 <= ph, "页脚出了面板");
    }

    /// 值文字和打字输入能来回对上；单位、空格、大小写都认，越界夹回范围。
    #[test]
    fn values_round_trip_through_text() {
        assert_eq!(text(ROOM, 55), "55%");
        assert_eq!(text(DECAY, 55), "55%");
        assert_eq!(text(PREDELAY, 20), "20ms");
        assert_eq!(text(LOWCUT, 120), "120Hz");
        assert_eq!(text(HICUT, 12_000), "12.0kHz");
        assert_eq!(text(DRY, 100), "100%");
        assert_eq!(text(EARLY, 30), "30%");
        assert_eq!(text(WET, 0), "0%");
        assert_eq!(text(MODE, 0), "STEREO");
        assert_eq!(text(MODE, 1), "MID/SIDE");
        assert_eq!(text(MODE, 2), "MONO");

        for (k, setting) in SETTINGS.iter().enumerate() {
            assert_eq!(parse(k, &text(k, setting.start)), Some(setting.start), "{} 默认值", setting.id);
            for v in setting.range.0..=setting.range.1 {
                let t = text(k, v);
                assert_eq!(parse(k, &t), Some(v), "{} {v} 往返成了 {:?}", setting.id, parse(k, &t));
            }
        }

        assert_eq!(parse(PREDELAY, " 20 MS "), Some(20));
        assert_eq!(parse(LOWCUT, "120 hz"), Some(120));
        assert_eq!(parse(HICUT, "12 khz"), Some(12_000));
        assert_eq!(parse(HICUT, "8000"), Some(8000));
        assert_eq!(parse(WIDTH, "80 %"), Some(80));
        assert_eq!(parse(DRY, "100%"), Some(100));
        assert_eq!(parse(EARLY, "-5"), Some(0));
        assert_eq!(parse(WET, "150"), Some(100));
        assert_eq!(parse(MODE, "mid-side"), Some(1));
        assert_eq!(parse(MODE, "Mono"), Some(2));
        assert_eq!(parse(PREDELAY, "999"), Some(200));
        assert_eq!(parse(PREDELAY, "-5"), Some(0));
        assert_eq!(parse(LOWCUT, "1"), Some(20));
        assert_eq!(parse(HICUT, "1"), Some(1000));
        assert_eq!(parse(MIX, "200"), Some(100));
        assert_eq!(parse(MODE, "9"), Some(2));
        assert_eq!(parse(MIX, ""), None);
        assert_eq!(parse(MIX, "abc"), None);
        assert_eq!(parse(MIX, "12x3"), None);
    }

    /// 四个预设都写全了十二个值，而且都在参数范围里。
    #[test]
    fn presets_are_complete_and_in_range() {
        assert_eq!(SPEC.presets.len(), 4);
        for (name, values) in SPEC.presets {
            assert_eq!(values.len(), SETTINGS.len(), "{name} 少写了参数");
            for (k, &v) in values.iter().enumerate() {
                let (lo, hi) = SETTINGS[k].range;
                assert!((lo..=hi).contains(&v), "{name} 的 {} 越界：{v}", SETTINGS[k].id);
            }
        }
    }

    /// 读数用的尾巴时间：Decay 和 Room 越大越长。
    #[test]
    fn tail_time_grows_with_decay_and_room() {
        let a = tail_seconds(20, 20);
        let b = tail_seconds(20, 80);
        let c = tail_seconds(90, 80);
        assert!(a > 0.0 && b > a && c > b);
        assert!(tail_seconds(100, 100) < 10.0);
    }

    /// Hz 的短写法和 `text` 用的是同一份规则。
    #[test]
    fn hertz_text_matches_the_old_rules() {
        assert_eq!(hz_text(120), "120Hz");
        assert_eq!(hz_text(1000), "1.0kHz");
        assert_eq!(hz_text(1200), "1200Hz");
        assert_eq!(hz_text(20_000), "20.0kHz");
    }
}
