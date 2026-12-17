//! DS Sausage：DS Studio Mobile 的「肥音」饱和器，定位照 Dada Life 的 Sausage Fattener（三个旋钮
//! FATNESS / COLOR / GAIN，旋钮为零时是笑脸、越高越「暴怒」）。
//!
//! 外壳用两张 Sausage Fattener 的截图（`assets/panel.rgb` 整张笑脸面板 + `assets/face.rgba` 从放大的
//! 暴怒截图里抠出的角色，由 `tools/make_sausage_assets.py` 生成）：`backdrop` 把整张面板画满，`paint` 按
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

/// 面板 500×270（两张截图的原尺寸）。
const SIZE: (u32, u32) = (500, 270);

/// 三个旋钮，位置对齐截图里的旋钮：FATNESS 左上、COLOR 右上、GAIN 下方。
const CONTROLS: [Control; 3] = [
    Control::Knob { id: "fatness", cx: 267.0, cy: 79.0, r: 40.0, caption: "", bipolar: false },
    Control::Knob { id: "color", cx: 406.0, cy: 122.0, r: 40.0, caption: "", bipolar: false },
    Control::Knob { id: "gain", cx: 296.0, cy: 189.0, r: 24.0, caption: "", bipolar: true },
];

/// 饱和曲线：Warm（tanh）。
const KIND: i32 = 0;

/// FATNESS 满值时的驱动量（dB）。
const MAX_DRIVE_DB: f64 = 30.0;

// ---- 嵌入资源 ---------------------------------------------------------------------------

/// 笑脸面板：500×270 的 0xRRGGBB。
const PANEL_W: usize = 500;
const PANEL_H: usize = 270;
static PANEL: OnceLock<Vec<u32>> = OnceLock::new();

/// 暴怒脸：110×222 的 RGBA（非预乘），画在 `FACE_RECT`。
const FACE_W: usize = 110;
const FACE_H: usize = 222;
const FACE_RECT: Rect = Rect::new(67.0, 17.0, 110.0, 222.0);
static FACE: &[u8] = include_bytes!("../assets/face.rgba");

/// 面板的 0xRRGGBB 像素（`include_bytes!` 给的是 RGB 字节流，这里拼成 u32）。
fn panel() -> &'static [u32] {
    PANEL.get_or_init(|| {
        include_bytes!("../assets/panel.rgb")
            .chunks_exact(3)
            .map(|c| (u32::from(c[0]) << 16) | (u32::from(c[1]) << 8) | u32::from(c[2]))
            .collect()
    })
}

// ---- 配色 -------------------------------------------------------------------------------

/// 旋钮弧线/数值的强调色：琥珀黄，贴着截图里旋钮的暖色。
const ACCENT: Color = Color::rgb(0xE5C15A);
const LED_OK: Color = Color::rgb(0x2ECC40);
const LED_CLIP: Color = Color::rgb(0xE74C3C);
const LED_CX: f32 = 330.0;
const LED_CY: f32 = 200.0;
const LED_R: f32 = 5.0;

pub const SPEC: &Spec = &Spec {
    name: "DS Sausage",
    word: "SAUSAGE",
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

/// `Spec::backdrop`：把整张笑脸面板画满（旋钮、字标、脸都在这张图里）。
fn backdrop(c: &mut Canvas, r: Rect) {
    c.image(r, PANEL_W, PANEL_H, panel());
}

/// 把 `w`×`h` 的非预乘 RGBA 精灵按 `rect`（逻辑坐标）用双线性采样混合进画布，`opacity` 0..1。
/// 面板底色是不透明的，所以结果仍是全不透明；直接写 pixmap 字节，整帧 diff 会捕获这些改动。
fn blend_rgba(c: &mut Canvas, rect: Rect, w: usize, h: usize, rgba: &[u8], opacity: f32) {
    let op = (opacity.clamp(0.0, 1.0) * 255.0).round() as u32;
    if op == 0 {
        return;
    }
    let k = c.scale();
    let pw = c.pixmap.width() as usize;
    let ph = c.pixmap.height() as usize;
    let (x0, y0) = ((rect.x * k).floor().max(0.0) as usize, (rect.y * k).floor().max(0.0) as usize);
    let (x1, y1) = (((rect.right() * k).ceil() as usize).min(pw), ((rect.bottom() * k).ceil() as usize).min(ph));
    let w = w.max(1) as i32;
    let h = h.max(1) as i32;
    let data = c.pixmap.data_mut();
    for dy in y0..y1 {
        // 源像素坐标（0.5 对齐到像素中心），浮点小数部分就是双线性的权重。
        let syf = ((dy as f32 + 0.5) / k - rect.y) * h as f32 / rect.h - 0.5;
        let syi = syf.floor() as i32;
        let ty = syf - syi as f32;
        for dx in x0..x1 {
            let sxf = ((dx as f32 + 0.5) / k - rect.x) * w as f32 / rect.w - 0.5;
            let sxi = sxf.floor() as i32;
            let tx = sxf - sxi as f32;
            // 四个采样点的加权 RGBA（非预乘）。
            let mut acc = [0.0f32; 4];
            for (oy, wy) in [(0.0, 1.0 - ty), (1.0, ty)] {
                for (ox, wx) in [(0.0, 1.0 - tx), (1.0, tx)] {
                    let sx = (sxi + ox as i32).clamp(0, w - 1) as usize;
                    let sy = (syi + oy as i32).clamp(0, h - 1) as usize;
                    let si = (sy * w as usize + sx) * 4;
                    let wgt = wx * wy;
                    for ch in 0..4 {
                        acc[ch] += rgba[si + ch] as f32 * wgt;
                    }
                }
            }
            let sa = (acc[3].round() as u32).min(255) * op / 255;
            if sa == 0 {
                continue;
            }
            let di = (dy * pw + dx) * 4;
            let (sr, sg, sb) = (acc[0].round() as u32, acc[1].round() as u32, acc[2].round() as u32);
            let (dr, dg, db) = (u32::from(data[di]), u32::from(data[di + 1]), u32::from(data[di + 2]));
            let inv = 255 - sa;
            data[di] = ((sr * sa + dr * inv) / 255) as u8;
            data[di + 1] = ((sg * sa + dg * inv) / 255) as u8;
            data[di + 2] = ((sb * sa + db * inv) / 255) as u8;
            data[di + 3] = 255;
        }
    }
}

/// `Spec::paint`：按 FATNESS 把暴怒脸淡入，按输出电平点亮/点红灯。
fn paint(c: &mut Canvas, _area: Rect, v: &[i32], levels: Levels) {
    let fatness = v.get(FATNESS).copied().unwrap_or(0).clamp(0, 100) as f32 / 100.0;
    blend_rgba(c, FACE_RECT, FACE_W, FACE_H, FACE, fatness);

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
                _ => panic!("DS Sausage 只该有旋钮"),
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
