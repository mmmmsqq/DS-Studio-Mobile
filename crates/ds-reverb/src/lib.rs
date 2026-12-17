//! DS Reverb：用 `ds-kit` 重写的 Freeverb 式立体声混响（FL Fruity Reverb 2 的观感）。
//!
//! 四个参数没变：Room（梳状滤波反馈）、Damp（阻尼）、Width（立体声宽度）、Mix（干湿比）；
//! DSP 还是 `ds-dsp::Reverb`，不碰 `crates/ds-dsp`。
//!
//! 外观换成深灰蓝面板（#3B4652）+ 青色强调色（#57B9C9）：上排四个旋钮，下面一条按
//! Room / Damp 画出来的指数衰减折线。

use ds_kit::{Card, Control, Kind, Levels, Mark, Setting, SmallFx, Sound, Spec};
use nih_plug::prelude::*;
use os_ui::kit::lemon::plug;
use os_ui::{Canvas, Color, Font, Rect};

const ROOM: usize = 0;
const DAMP: usize = 1;
const WIDTH: usize = 2;
const MIX: usize = 3;

const SETTINGS: [Setting; 4] = [
    Setting { id: "room", name: "Room", range: (0, 100), start: 70, magnet: None },
    Setting { id: "damp", name: "Damp", range: (0, 100), start: 40, magnet: None },
    Setting { id: "width", name: "Width", range: (0, 100), start: 100, magnet: None },
    Setting { id: "mix", name: "Mix", range: (0, 100), start: 30, magnet: None },
];

/// 面板 420×256，一张通栏卡片。
const SIZE: (u32, u32) = (420, 256);

const CARDS: [Card; 1] =
    [Card { x0: 8.0, x1: 412.0, y0: 28.0, y1: 244.0, heading: "REVERB" }];

/// 上排四个旋钮：Room / Damp / Width / Mix。
const CONTROLS: [Control; 4] = [
    Control::Knob { id: "room", cx: 70.0, cy: 88.0, r: 26.0, caption: "", bipolar: false },
    Control::Knob { id: "damp", cx: 170.0, cy: 88.0, r: 26.0, caption: "", bipolar: false },
    Control::Knob { id: "width", cx: 270.0, cy: 88.0, r: 26.0, caption: "", bipolar: false },
    Control::Knob { id: "mix", cx: 370.0, cy: 88.0, r: 26.0, caption: "", bipolar: false },
];

/// 面板配色：深灰蓝底 + 青色强调色（Fruity Reverb 2 那种冷色玻璃感）。
const PANEL: Color = Color::rgb(0x3B4652);
const ACCENT: Color = Color::rgb(0x57B9C9);
const SUB_INK: Color = Color::rgb(0x9BA8B4);

const TITLE: Font = Font::new(10).bold();
const TICKS: Font = Font::new(8);

/// 衰减曲线的画布（卡片下半部分）。
const CURVE: Rect = Rect::new(40.0, 148.0, 340.0, 76.0);

pub const SPEC: &Spec = &Spec {
    name: "DS Reverb",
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
    mark: Mark { x: 412.0, y: 14.0, anchor: 1.0, stacked: false },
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
    // 混响拖尾：输入停了之后宿主还要继续跑块。
    rings: true,
};

/// 深灰蓝面板：顶部略亮的竖向渐变。
fn backdrop(c: &mut Canvas, panel: Rect) {
    c.fill_rect_gradient(panel, PANEL.shade(0.05), PANEL.shade(-0.06), 0.0);
}

fn text(_setting: usize, v: i32) -> String {
    format!("{v}%")
}

fn parse(setting: usize, s: &str) -> Option<i32> {
    let t = s.trim().trim_end_matches('%');
    let f: f32 = t.parse().ok()?;
    let (lo, hi) = SETTINGS[setting].range;
    Some((f.round() as i32).clamp(lo, hi))
}

struct ReverbSound {
    dsp: ds_dsp::Reverb,
    v: [i32; 4],
}

impl Sound for ReverbSound {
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
            v[ROOM] as f64 / 100.0,
            v[DAMP] as f64 / 100.0,
            v[WIDTH] as f64 / 100.0,
            v[MIX] as f64 / 100.0,
        );
    }
}

fn sound(rate: u32, v: &[i32]) -> Box<dyn Sound> {
    let mut s = ReverbSound { dsp: ds_dsp::Reverb::default(), v: [0; 4] };
    s.set_sample_rate(rate);
    s.v = std::array::from_fn(|i| SETTINGS[i].start);
    s.set(v);
    Box::new(s)
}

/// Room / Damp 换算成衰减速度：Room 越大越慢，Damp 越大越快。
///
/// 返回 `k`，曲线是 `e^(-k·t)`：k 越小，尾巴拖得越长。
fn decay_rate(room: i32, damp: i32) -> f32 {
    let room = room.clamp(0, 100) as f32 / 100.0;
    let damp = damp.clamp(0, 100) as f32 / 100.0;
    2.0 * (1.0 - room) + 1.5 * damp + 0.2
}

/// `Spec::paint`：旋钮名字 + 下半部分的指数衰减曲线（按 Room / Damp 折线）。
fn paint(c: &mut Canvas, _area: Rect, v: &[i32], _levels: Levels) {
    for (cx, y, name) in [
        (70.0f32, 46.0f32, "ROOM"),
        (170.0, 46.0, "DAMP"),
        (270.0, 46.0, "WIDTH"),
        (370.0, 46.0, "MIX"),
    ] {
        let w = c.text_width(TITLE, name);
        c.text(TITLE, cx - w / 2.0, y, SUB_INK, name);
    }

    let room = v.get(ROOM).copied().unwrap_or(70);
    let damp = v.get(DAMP).copied().unwrap_or(40);

    // 曲线框：深色井 + 网格。
    c.fill_rrect(CURVE, 6.0, plug::WELL);
    c.stroke_rrect(CURVE, 6.0, 1.0, plug::WELL_LINE);
    let inner = CURVE.inset(6.0);
    for i in 1..4 {
        let x = (inner.x + inner.w * i as f32 / 4.0).round();
        c.fill_rect(Rect::new(x, inner.y, 1.0, inner.h), plug::GRID);
    }
    for i in 1..3 {
        let y = (inner.y + inner.h * i as f32 / 3.0).round();
        c.fill_rect(Rect::new(inner.x, y, inner.w, 1.0), plug::GRID);
    }
    c.fill_rect(Rect::new(inner.x, inner.bottom() - 1.0, inner.w, 1.0), plug::TICK);

    // 指数衰减折线：e^(-k t)，k 由 Room / Damp 决定。
    let k = decay_rate(room, damp);
    let steps = 64;
    let at = |t: f32| (inner.x + inner.w * t, inner.bottom() - (-k * t).exp() * inner.h);
    let mut line = Vec::with_capacity(steps + 1);
    for i in 0..=steps {
        line.push(at(i as f32 / steps as f32));
    }
    // 曲线下面填一层淡青色，像余响。
    let mut fill = line.clone();
    fill.push((inner.right(), inner.bottom()));
    fill.push((inner.x, inner.bottom()));
    c.fill_polygon(&fill, ACCENT.with_alpha(38));
    c.polyline(&line, 2.0, ACCENT);
    // 起点的圆点。
    if let Some(&(x, y)) = line.first() {
        c.fill_circle(x, y, 2.5, ACCENT);
    }

    // 曲线框上方写曲线名字与参数，框里右下角标出时间方向。
    let label = format!("DECAY  ROOM {room}%  DAMP {damp}%");
    c.text(TICKS, CURVE.x, 134.0, SUB_INK, &label);
    let time = "TIME";
    let w = c.text_width(TICKS, time);
    c.text(TICKS, inner.right() - w, inner.bottom() - 12.0, plug::DIM, time);
}

pub struct DsReverbKind;

impl Kind for DsReverbKind {
    const SPEC: &'static Spec = SPEC;
    const CLAP_ID: &'static str = "org.openstudio.ds-reverb";
    const CLAP_DESCRIPTION: &'static str = "DS Studio's reverb";
    const CLAP_FEATURES: &'static [ClapFeature] = &[ClapFeature::AudioEffect, ClapFeature::Reverb];
    const VST3_CLASS_ID: [u8; 16] = *b"DSStudioReverb00";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] =
        &[Vst3SubCategory::Fx, Vst3SubCategory::Reverb];
}

pub type DsReverb = SmallFx<DsReverbKind>;

#[cfg(not(feature = "linked"))]
nih_export_clap!(DsReverb);
#[cfg(not(feature = "linked"))]
nih_export_vst3!(DsReverb);
// 编进宿主里时用它（`linked`），和别的 ds 插件一样。
os_plugkit::linked_clap_entry!(DsReverb);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_control_per_setting_and_all_inside_the_card() {
        assert_eq!(SPEC.size, (420, 256));
        assert_eq!(SPEC.controls.len(), SETTINGS.len());
        for c in SPEC.controls {
            if let Control::Knob { id, cx, cy, r, .. } = c {
                assert!(cx - r - 3.0 >= 8.0 && cx + r + 3.0 <= 412.0, "{id}");
                assert!(cy - r - 3.0 >= 28.0 && cy + r + 3.0 <= 244.0, "{id}");
            }
        }
        for setting in SPEC.settings {
            assert!(SPEC.controls.iter().any(|c| c.id() == setting.id), "{} 没有对应控件", setting.id);
        }
        // 曲线框在旋钮下面，左右都在卡片里。
        assert!(CURVE.y > 88.0 + 26.0 + 3.0);
        assert!(CURVE.x >= 8.0 && CURVE.right() <= 412.0 && CURVE.bottom() <= 244.0);
    }

    /// Room 越大、Damp 越小，衰减越慢（k 越小）。
    #[test]
    fn room_slows_the_decay_and_damp_quickens_it() {
        assert!(decay_rate(100, 0) < decay_rate(0, 0));
        assert!(decay_rate(50, 0) < decay_rate(50, 100));
        assert!(decay_rate(0, 100) > decay_rate(100, 100));
        // 曲线起点在左上、终点在右下。
        let k = decay_rate(70, 40);
        assert!((-k).exp() < 0.35);
    }

    #[test]
    fn values_round_trip() {
        assert_eq!(text(ROOM, 70), "70%");
        assert_eq!(parse(MIX, "30%"), Some(30));
        assert_eq!(parse(ROOM, "999"), Some(100));
    }
}
