//! DS Trim：把 Lemon Balance 的音量 / 平衡做成了 DS Studio 自己的外观。
//!
//! 声音还是 `os_engine::effects::balance`（FL 的 Fruity Balance 复刻）：两个旋钮组成 2×2 增益矩阵，
//! 往一边拧会把另一边衰减的量叠到被偏袒的一侧，所以拧到最左 / 最右时那一侧是两个输入的和。
//!
//! 外观照 EPSM「DS MISC」那一族工具页：近黑炭灰面板 + 琥珀强调色，标题带下面一整块电平井，
//! 井里画左右输出条（按 Balance / Volume 算出来的四个增益）和中置标记，底下一排两个旋钮
//! BALANCE / VOLUME。参数 id、范围、默认值、数值文字都跟旧版一致。

use ds_kit::{Card, Control, Kind, Levels, Mark, Setting, SmallFx, Sound, Spec};
use nih_plug::prelude::*;
use os_engine::effects::balance::{self as dsp, Balance, Settings};
use os_ui::{Canvas, Color, Font, Rect};

const BALANCE: usize = 0;
const VOLUME: usize = 1;

/// 两个参数，顺序与 `balance::RANGES` 一致：平衡 -128..128（0 = 居中），音量 0..320（256 = 0 dB）。
const SETTINGS: [Setting; 2] = [
    Setting { id: "balance", name: "Balance", range: (-128, 128), start: 0, magnet: Some(0) },
    Setting { id: "volume", name: "Volume", range: (0, 320), start: 256, magnet: Some(256) },
];

/// 面板 420×256。
const SIZE: (u32, u32) = (420, 256);

/// 顶部一条窄卡片：预设按钮，旋钮区不套卡片，让炭灰面板整片露出来。
const CARDS: [Card; 1] = [Card { x0: 8.0, x1: 412.0, y0: 34.0, y1: 62.0, heading: "" }];

/// 电平井：宽 392、高 104。
const WELL: Rect = Rect::new(14.0, 68.0, 392.0, 102.0);

/// 两个旋钮：BALANCE 在左、VOLUME 在右。
const CONTROLS: [Control; 2] = [
    Control::Knob { id: "balance", cx: 110.0, cy: 200.0, r: 26.0, caption: "", bipolar: true },
    Control::Knob { id: "volume", cx: 310.0, cy: 200.0, r: 26.0, caption: "", bipolar: false },
];

/// 旋钮名字（caption 留空，让框架把实时数值画在旋钮下面）。
const LABELS: [(f32, f32, &'static str); 2] = [(110.0, 160.0, "BALANCE"), (310.0, 160.0, "VOLUME")];

/// 四个工厂预设：名字 + 两个整数，顺序同 [`SETTINGS`]。
const PRESETS: &[(&str, &[i32])] = &[
    ("Centre", &[0, 256]),
    ("Left", &[-64, 256]),
    ("Right", &[64, 256]),
    ("Loud", &[0, 300]),
];

// ---------------------------------------------------------------------------------------------------------------
// 配色（近黑炭灰面板 + 琥珀强调色，跟 DS LEVEL 那一族一致）

const PANEL_TOP: Color = Color::rgb(0x262626);
const PANEL_BOTTOM: Color = Color::rgb(0x161616);
const HEADER: Color = Color::rgb(0x2E2E2E);
const HEAD_LINE: Color = Color::rgb(0x3A3A3A);
const WELL_FILL: Color = Color::rgb(0x111111);
const WELL_LINE: Color = Color::rgb(0x333333);
const GRID: Color = Color::rgb(0x242424);
const GRID_MID: Color = Color::rgb(0x3A3A3A);
const ACCENT: Color = Color::rgb(0xE0A030);
const ACCENT_DIM: Color = Color::rgb(0x9A6C1E);
const TRACK: Color = Color::rgb(0x1E1E1E);
const INK: Color = Color::rgb(0xD8D8D8);
const FAINT: Color = Color::rgb(0x7A7A7A);

const TITLE: Font = Font::condensed(18, 0).bold();
const SUB: Font = Font::new(8).bold();
const TINY: Font = Font::new(8);

pub const SPEC: &Spec = &Spec {
    name: "DS Trim",
    word: "TRIM",
    about: "DS Studio's trim",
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

/// 炭灰面板：顶部略亮的竖向渐变 + 标题带 + 一条琥珀分隔线。
fn backdrop(c: &mut Canvas, panel: Rect) {
    c.fill_rect_gradient(panel, PANEL_TOP, PANEL_BOTTOM, 0.0);
    c.fill_rect(Rect::new(0.0, 0.0, panel.w, 34.0), HEADER);
    c.fill_rect(Rect::new(0.0, 34.0, panel.w, 1.0), HEAD_LINE);
    c.fill_rrect(Rect::new(12.0, 9.0, 3.0, 12.0), 1.5, ACCENT);
}

/// 井的底：圆角深色底 + 1 px 边 + 四等分竖线与中置横线。
fn well(c: &mut Canvas, r: Rect) {
    c.fill_rrect(r, 6.0, WELL_FILL);
    c.stroke_rrect(r.inset(0.5), 6.0, 1.0, WELL_LINE);
    for q in 1..4 {
        let x = (r.x + r.w * q as f32 / 4.0).round();
        c.fill_rect(Rect::new(x, r.y + 6.0, 1.0, r.h - 12.0), GRID);
    }
    let y = r.cy().round();
    c.fill_rect(Rect::new(r.x + 6.0, y, r.w - 12.0, 1.0), GRID_MID);
}

/// 音量旋钮在某个存储值上的线性增益（`LL` 输出）。
fn volume_gain(volume: i32) -> f32 {
    dsp::gains(0, volume)[0]
}

/// 增益换成文字：`0.0dB` / `-4.5dB` / 全关时 `-INFdB`。
fn db_text(g: f32) -> String {
    if !(g > 0.0) {
        "-INFdB".into()
    } else {
        let db = 20.0 * f64::from(g).log10();
        if db.abs() < 0.05 { "0.0dB".into() } else { format!("{db:+.1}dB") }
    }
}

/// 平衡的文字：居中，或者偏到某一边的百分比。
fn side_text(v: i32) -> String {
    match v {
        0 => "Centred".into(),
        v => format!(
            "{:.1}% {}",
            f64::from(v.unsigned_abs()) / 128.0 * 100.0,
            if v < 0 { "left" } else { "right" }
        ),
    }
}

fn text(k: usize, v: i32) -> String {
    match k {
        BALANCE => side_text(v),
        _ => db_text(volume_gain(v)),
    }
}

/// 取字符串开头的数字（允许正负号与小数点）。
fn leading_number(s: &str) -> Option<f64> {
    let s = s.trim();
    let end = s
        .char_indices()
        .find(|(i, c)| !(*c == '-' || *c == '+' || *c == '.' || c.is_ascii_digit() || (*i > 0 && *c == 'e')))
        .map(|(i, _)| i)
        .unwrap_or(s.len());
    s[..end].parse().ok()
}

fn parse(k: usize, s: &str) -> Option<i32> {
    let t = s.trim().to_ascii_lowercase();
    match k {
        BALANCE => {
            if t.starts_with('c') {
                return Some(0);
            }
            let x = leading_number(&t)?;
            let x = if t.contains('l') { -x.abs() } else { x };
            Some(((x / 100.0) * 128.0).round().clamp(-128.0, 128.0) as i32)
        }
        _ => {
            let x = leading_number(t.trim_end_matches("db"))?;
            // 在 0..320 里找最接近这个 dB 的存储值。
            let mut best = 256;
            let mut err = f64::INFINITY;
            for v in 0..=320 {
                let g = f64::from(volume_gain(v));
                let db = if g > 0.0 { 20.0 * g.log10() } else { -144.0 };
                let e = (db - x).abs();
                if e < err {
                    err = e;
                    best = v;
                }
            }
            Some(best)
        }
    }
}

struct TrimSound {
    dsp: Balance,
    v: [i32; 2],
}

impl Sound for TrimSound {
    fn set(&mut self, v: &[i32]) {
        for (i, slot) in self.v.iter_mut().enumerate() {
            if let Some(x) = v.get(i) {
                *slot = *x;
            }
        }
        self.dsp.set(&Settings { v: self.v });
    }

    fn set_sample_rate(&mut self, rate: u32) {
        self.dsp.set_sample_rate(rate);
    }

    /// 增益直接站在设置值上（不上滑）。
    fn reset(&mut self) {
        self.dsp.flush();
    }

    fn process(&mut self, left: &mut [f32], right: &mut [f32]) {
        self.dsp.process(left, right);
    }
}

fn sound(rate: u32, v: &[i32]) -> Box<dyn Sound> {
    let mut s = TrimSound { dsp: Balance::with_settings(rate, &Settings { v: [v[0], v[1]] }), v: [0; 2] };
    s.v = [v[0], v[1]];
    Box::new(s)
}

/// `Spec::paint`：标题、井里的 L / R 输出条、平衡标记与读数。
fn paint(c: &mut Canvas, _area: Rect, v: &[i32], _levels: Levels) {
    c.text(TITLE, 22.0, 2.0, INK, "DS TRIM");
    c.text(SUB, 22.0, 22.0, FAINT, "UTILITY · BALANCE / VOLUME");

    well(c, WELL);

    let [ll, rr, rl, lr] = dsp::gains(v[BALANCE], v[VOLUME]);
    let (l, r) = (ll + rl, rr + lr);
    let (x, w) = (WELL.x + 34.0, WELL.w - 48.0);
    for (i, (name, g)) in [("L", l), ("R", r)].into_iter().enumerate() {
        let y = WELL.y + 18.0 + i as f32 * 30.0;
        c.text(TINY, WELL.x + 10.0, y + 2.0, FAINT, name);
        c.fill_rrect(Rect::new(x, y, w, 12.0), 3.0, TRACK);
        let n = (g / 2.0).clamp(0.0, 1.0);
        let bw = (w * n).round();
        if bw > 1.0 {
            c.fill_rrect(Rect::new(x, y, bw, 12.0), 3.0, if i == 0 { ACCENT_DIM } else { ACCENT });
        }
    }

    // 平衡标记：井底一条水平轨，标记落在 -128..128 对应的位置。
    let ty = WELL.bottom() - 16.0;
    c.fill_rect(Rect::new(x, ty, w, 2.0), TRACK);
    let t = (v[BALANCE] as f32 / 128.0).clamp(-1.0, 1.0);
    let mx = (x + w * (0.5 + t * 0.5)).round();
    c.fill_rect(Rect::new(mx - 1.0, ty - 5.0, 3.0, 12.0), ACCENT);

    let read = format!("L {:.1} dB · R {:.1} dB", db_of(l), db_of(r));
    let tw = c.text_width(TINY, &read);
    c.text(TINY, (WELL.right() - tw - 10.0).round(), WELL.bottom() - 15.0, FAINT, &read);
}

fn db_of(g: f32) -> f64 {
    if g > 0.0 { 20.0 * f64::from(g).log10() } else { -144.0 }
}

pub struct DsTrimKind;

impl Kind for DsTrimKind {
    const SPEC: &'static Spec = SPEC;
    const CLAP_ID: &'static str = "org.openstudio.ds-trim";
    const CLAP_DESCRIPTION: &'static str = "DS Studio's trim";
    const CLAP_FEATURES: &'static [ClapFeature] = &[
        ClapFeature::AudioEffect,
        ClapFeature::Utility,
        ClapFeature::Mixing,
        ClapFeature::Stereo,
    ];
    const VST3_CLASS_ID: [u8; 16] = *b"DSStudioTrim0000";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] =
        &[Vst3SubCategory::Fx, Vst3SubCategory::Spatial];
}

pub type DsTrim = SmallFx<DsTrimKind>;

#[cfg(not(feature = "linked"))]
nih_export_clap!(DsTrim);
#[cfg(not(feature = "linked"))]
nih_export_vst3!(DsTrim);
os_plugkit::linked_clap_entry!(DsTrim);

#[cfg(test)]
mod tests {
    use super::*;

    /// 两个参数、两个旋钮，都落在面板里。
    #[test]
    fn one_control_per_setting_and_the_knobs_have_room() {
        assert_eq!(SPEC.size, (420, 256));
        assert_eq!(SPEC.controls.len(), SETTINGS.len());
        for c in SPEC.controls {
            if let Control::Knob { id, cx, cy, r, .. } = c {
                assert!(cx - r - 3.0 >= 8.0 && cx + r + 3.0 <= 412.0, "{id}");
                assert!(cy - r - 3.0 >= 28.0 && cy + r + 3.0 <= 244.0, "{id}");
            }
        }
        assert!(WELL.bottom() < 200.0 - 26.0 - 3.0, "井压到旋钮了");
    }

    #[test]
    fn value_texts_and_typed_values() {
        assert_eq!(text(BALANCE, 0), "Centred");
        assert_eq!(text(BALANCE, -128), "100.0% left");
        assert_eq!(text(BALANCE, 32), "25.0% right");
        assert_eq!(text(VOLUME, 256), "0.0dB");
        assert_eq!(text(VOLUME, 0), "-INFdB");
        assert_eq!(parse(BALANCE, "centre"), Some(0));
        assert_eq!(parse(BALANCE, "50% left"), Some(-64));
        assert_eq!(parse(BALANCE, "-25"), Some(-32));
        assert_eq!(parse(VOLUME, "0 dB"), Some(256));
    }

    /// 声音还是引擎的 Balance：第一块就已经站在设置值上，没有滑音。
    #[test]
    fn the_plugin_plays_the_engines_balance_from_its_settings() {
        let v = [-64, 200];
        let mut s = sound(44100, &v);
        let mut l = vec![0.5f32, -0.25, 0.75];
        let mut r = vec![0.1f32, 0.3, -0.6];
        let (l0, r0) = (l.clone(), r.clone());
        s.process(&mut l, &mut r);
        let [ll, rr, rl, lr] = dsp::gains(v[0], v[1]);
        for i in 0..3 {
            assert!((l[i] - (ll * l0[i] + rl * r0[i])).abs() < 1e-6);
            assert!((r[i] - (rr * r0[i] + lr * l0[i])).abs() < 1e-6);
        }
    }
}
