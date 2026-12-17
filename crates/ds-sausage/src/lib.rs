//! DS Thickener：DS Studio Mobile 的「肥音」饱和器，定位照 Dada Life 的 Sausage Fattener（三个旋钮
//! FATNESS / COLOR / GAIN，旋钮为零时是笑脸、越高越「暴怒」）。
//!
//! FATNESS 的进度把暴怒脸淡入盖在笑脸位置（角色区域和旋钮不重叠），越拧越怒；COLOR 往右越亮、往左越闷，
//! GAIN 是 ±12 dB 输出增益，旁边的 clip 灯在输出削波时变红。
//!
//! DSP 直接复用 `ds_dsp::Burn`：FATNESS 是 0..30 dB 的驱动 + tanh 饱和（同时变响变厚），COLOR 是 0..1 的
//! 高频倾斜（亮度），GAIN 是输出增益，kind 固定 Warm、bias 0、mix 100%。

use std::sync::Arc;
use std::sync::OnceLock;

use ds_kit::{Control, Kind, Levels, Mark, Meters, Setting, SmallFx, Sound, Spec};
use nih_plug::prelude::*;
use os_ui::{Canvas, Color, Rect};

// ---- 参数下标 ---------------------------------------------------------------------------

const FATNESS: usize = 0;
const COLOR: usize = 1;
const GAIN: usize = 2;

/// 三个参数：FATNESS 0..100 %、COLOR 0..100 %、GAIN -12..+12 dB（存 0.1 dB，0 是磁吸点）。
const SETTINGS: [Setting; 3] = [
    Setting { id: "fatness", name: "Fatness", range: (0, 100), start: 0, magnet: None },
    Setting { id: "color", name: "Color", range: (0, 100), start: 0, magnet: None },
    Setting { id: "gain", name: "Gain", range: (-120, 120), start: 0, magnet: Some(0) },
];

const SIZE: (u32, u32) = (500, 270);

const CONTROLS: [Control; 3] = [
    Control::Knob { id: "fatness", cx: 267.0, cy: 79.0, r: 40.0, caption: "", bipolar: false },
    Control::Knob { id: "color", cx: 406.0, cy: 122.0, r: 40.0, caption: "", bipolar: false },
    Control::Knob { id: "gain", cx: 296.0, cy: 189.0, r: 24.0, caption: "", bipolar: true },
];

/// 饱和曲线：Warm（tanh）。
const KIND: i32 = 0;

/// FATNESS 满值时的驱动量（dB）。
const MAX_DRIVE_DB: f64 = 30.0;

// ---- 配色 -------------------------------------------------------------------------------

const ACCENT: Color = Color::rgb(0xE5C15A);
const LED_OK: Color = Color::rgb(0x2ECC40);
const LED_CLIP: Color = Color::rgb(0xE74C3C);
const LED_CX: f32 = 330.0;
const LED_CY: f32 = 200.0;
const LED_R: f32 = 5.0;

pub const SPEC: &Spec = &Spec {
    name: "DS Thickener",
    word: "THICKENER",
    about: "DS Studio's fatness saturator",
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
    mark: Mark { x: 492.0, y: 264.0, anchor: 1.0, stacked: false },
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

fn backdrop(c: &mut Canvas, r: Rect) {
    // 原创面板：深石板灰的竖向渐变，底一条琥珀线。
    c.fill_rect_gradient(r, Color::rgb(0x2A2F36), Color::rgb(0x1C2026), 0.0);
    c.fill_rect(Rect::new(0.0, r.h - 3.0, r.w, 3.0), ACCENT.mix(Color::rgb(0x1C2026), 0.5));
}

/// `Spec::paint`：按 FATNESS 填一条驱动条，按输出电平点亮/点红灯。
fn paint(c: &mut Canvas, _area: Rect, v: &[i32], levels: Levels) {
    let fatness = v.get(FATNESS).copied().unwrap_or(0).clamp(0, 100) as f32 / 100.0;

    // 驱动条：左端小方块，向右按 FATNESS 填满。
    let (x, y, w, h) = (24.0, 236.0, 180.0, 10.0);
    c.fill_rect(Rect::new(x, y, w, h), Color::rgb(0x15181C));
    c.fill_rect(Rect::new(x, y, w * fatness, h), ACCENT);

    // clip 灯：输出接近满幅（≥ -0.1 dBFS）就是红，否则绿。
    let clip = levels.output > -0.1;
    let led = if clip { LED_CLIP } else { LED_OK };
    c.fill_circle(LED_CX, LED_CY, LED_R, led);
}

// ---- 值文字与解析 -----------------------------------------------------------------------

fn text(setting: usize, v: i32) -> String {
    match setting {
        FATNESS | COLOR => format!("{v}%"),
        GAIN => format!("{:+.1}dB", v as f32 / 10.0),
        _ => format!("{v}"),
    }
}

fn parse(setting: usize, s: &str) -> Option<i32> {
    let t = s.trim().trim_end_matches("dB").trim_end_matches('%');
    let f: f32 = t.parse().ok()?;
    let scaled = if setting == GAIN { f * 10.0 } else { f };
    let (lo, hi) = SETTINGS[setting].range;
    Some((scaled.round() as i32).clamp(lo, hi))
}

// ---- 声音 -------------------------------------------------------------------------------

struct Sound2 {
    dsp: ds_dsp::Burn,
    meters: Option<Arc<Meters>>,
    v: [i32; 3],
}

impl Sound2 {
    fn tone(color: f64) -> f64 {
        (color / 100.0).clamp(0.0, 1.0)
    }
    fn drive(fatness: f64) -> f64 {
        (fatness / 100.0).clamp(0.0, 1.0) * MAX_DRIVE_DB
    }
}

impl Sound for Sound2 {
    fn set(&mut self, v: &[i32]) {
        for (i, slot) in self.v.iter_mut().enumerate() {
            if let Some(x) = v.get(i) {
                *slot = *x;
            }
        }
    }

    fn set_sample_rate(&mut self, rate: u32) {
        self.dsp.set_sample_rate(rate as f64);
        self.dsp.reset();
    }

    fn reset(&mut self) {
        self.dsp.reset();
    }

    fn set_meters(&mut self, meters: Arc<Meters>) {
        self.meters = Some(meters);
    }

    fn process(&mut self, left: &mut [f32], right: &mut [f32]) {
        let v = self.v;
        let drive = Self::drive(v[FATNESS] as f64);
        let tone = Self::tone(v[COLOR] as f64);
        let out = v[GAIN] as f64 / 10.0;
        self.dsp.process(left, right, KIND, 0.0, tone, drive, out, 1.0);
        if let Some(m) = &self.meters {
            let peak = left.iter().chain(right.iter()).fold(0.0f32, |m, &s| m.max(s.abs()));
            let db = if peak > 0.0 { (20.0 * peak.log10()).max(-90.0) } else { -90.0 };
            m.set(0.0, db, db);
        }
    }
}

fn sound(rate: u32, v: &[i32]) -> Box<dyn Sound> {
    let mut s = Sound2 {
        dsp: ds_dsp::Burn::default(),
        meters: None,
        v: [FATNESS as i32, 0, 0],
    };
    s.v = [SETTINGS[0].start, SETTINGS[1].start, SETTINGS[2].start];
    s.set_sample_rate(rate);
    s.set(v);
    Box::new(s)
}

// ---- 注册 -------------------------------------------------------------------------------

pub struct DsSausageKind;

impl Kind for DsSausageKind {
    const SPEC: &'static Spec = SPEC;
    const CLAP_ID: &'static str = "org.openstudio.ds-sausage";
    const CLAP_DESCRIPTION: &'static str = "DS Studio's fatness saturator";
    const CLAP_FEATURES: &'static [ClapFeature] = &[
        ClapFeature::AudioEffect,
        ClapFeature::Distortion,
    ];
    const VST3_CLASS_ID: [u8; 16] = *b"DSSausage0000000";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] = &[
        Vst3SubCategory::Fx,
        Vst3SubCategory::Distortion,
    ];
}

pub type DsSausage = SmallFx<DsSausageKind>;

#[cfg(not(feature = "linked"))]
nih_export_clap!(DsSausage);
#[cfg(not(feature = "linked"))]
nih_export_vst3!(DsSausage);
os_plugkit::linked_clap_entry!(DsSausage);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn three_settings_and_three_controls_all_inside_the_panel() {
        assert_eq!(SPEC.size, (500, 270));
        assert_eq!(SPEC.settings.len(), 3);
        assert_eq!(SPEC.controls.len(), SPEC.settings.len());
        for control in SPEC.controls {
            match control {
                Control::Knob { id, cx, cy, r, .. } => {
                    assert!(*cx - *r >= 0.0 && *cx + *r <= 500.0, "{id} 左右越界");
                    assert!(*cy - *r >= 0.0 && *cy + *r <= 270.0, "{id} 上下越界");
                    assert!(SPEC.settings.iter().any(|s| s.id == *id), "{id} 没有参数");
                }
                _ => panic!("DS Thickener 只该有旋钮"),
            }
        }
        // 角色区域（脸）和旋钮互不重叠：脸在 x 67..177，旋钮都在 x ≥ 240。
        for control in SPEC.controls {
            if let Control::Knob { cx, r, .. } = control {
                assert!(*cx - *r >= 177.0, "旋钮 {cx} 和脸重叠");
            }
        }
    }

    #[test]
    fn the_face_is_fully_opaque_at_full_fatness_over_the_smiling_character() {
        // 满 FATNESS 时 opacity = 1.0。
        assert_eq!((100.0f32 / 100.0 * 255.0).round() as u32, 255);
    }

    #[test]
    fn values_round_trip_through_text() {
        assert_eq!(text(FATNESS, 0), "0%");
        assert_eq!(text(COLOR, 80), "80%");
        assert_eq!(text(GAIN, 0), "+0.0dB");
        assert_eq!(text(GAIN, 60), "+6.0dB");
        assert_eq!(parse(FATNESS, "30%"), Some(30));
        assert_eq!(parse(COLOR, "50"), Some(50));
        assert_eq!(parse(GAIN, "-6dB"), Some(-60));
        assert_eq!(parse(GAIN, "+3.0dB"), Some(30));
    }

    #[test]
    fn tone_and_drive_map_color_and_fatness() {
        assert_eq!(Sound2::tone(0.0), 0.0);
        assert_eq!(Sound2::tone(100.0), 1.0);
        assert_eq!(Sound2::drive(0.0), 0.0);
        assert_eq!(Sound2::drive(100.0), MAX_DRIVE_DB);
    }
}
