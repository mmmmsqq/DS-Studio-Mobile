//! DS ShaperBox：照 EPSM「Choongtai ShaperBox」的截图排的页面（Gridline 移植样子：灰面板、8 个旋钮两行、
//! 顶部预设框、底部 "8 parameters · 7 presets"）。
//!
//! 8 个参数：Volume slot（4 个形状槽）、Time slot（Off / 1/4 / 1/8 / 1/16 的切片重放）、Volume mix、
//! Time mix、Filter（Off / Lowpass / Highpass / Bandpass）、Cutoff、Resonance、Mix。
//! DSP 在本 crate 里：音量 LFO（2 Hz）、时间切片（按 120 BPM 算的 1/4、1/8、1/16）、二阶滤波。

use ds_kit::{Card, Control, Kind, Levels, Mark, Setting, SmallFx, Sound, Spec};
use nih_plug::prelude::*;
use os_ui::{Canvas, Color, Font, Rect};

const VOL_SLOT: usize = 0;
const TIME_SLOT: usize = 1;
const VOL_MIX: usize = 2;
const TIME_MIX: usize = 3;
const FILTER: usize = 4;
const CUTOFF: usize = 5;
const RESONANCE: usize = 6;
const MIX: usize = 7;

const SETTINGS: [Setting; 8] = [
    Setting { id: "vol_slot", name: "Volume slot", range: (0, 3), start: 0, magnet: None },
    Setting { id: "time_slot", name: "Time slot", range: (0, 3), start: 0, magnet: None },
    Setting { id: "vol_mix", name: "Volume mix", range: (0, 1000), start: 1000, magnet: Some(0) },
    Setting { id: "time_mix", name: "Time mix", range: (0, 1000), start: 1000, magnet: Some(0) },
    Setting { id: "filter", name: "Filter", range: (0, 3), start: 0, magnet: None },
    Setting { id: "cutoff", name: "Cutoff", range: (20, 20000), start: 12000, magnet: None },
    Setting { id: "resonance", name: "Resonance", range: (0, 1000), start: 0, magnet: Some(0) },
    Setting { id: "mix", name: "Mix", range: (0, 1000), start: 1000, magnet: Some(0) },
];

const VOL_SLOT_NAMES: [&str; 4] = ["Slot 1", "Slot 2", "Slot 3", "Slot 4"];
const TIME_SLOT_NAMES: [&str; 4] = ["Off", "1/4", "1/8", "1/16"];
const FILTER_NAMES: [&str; 4] = ["Off", "Lowpass", "Highpass", "Bandpass"];

/// 面板 840×600（截图比例约 1.4:1）。
const SIZE: (u32, u32) = (840, 600);

/// 顶部一条窄卡片：预设按钮（照截图顶上的预设框）。
const CARDS: [Card; 1] = [Card { x0: 230.0, x1: 560.0, y0: 12.0, y1: 46.0, heading: "" }];

/// 2 行 4 列旋钮（截图里的大旋钮）。
const KNOB_X: [f32; 4] = [180.0, 340.0, 500.0, 660.0];
const KNOB_Y: [f32; 2] = [240.0, 430.0];
const KNOB_R: f32 = 34.0;

const CONTROLS: [Control; 8] = [
    Control::Knob { id: "vol_slot", cx: KNOB_X[0], cy: KNOB_Y[0], r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "time_slot", cx: KNOB_X[1], cy: KNOB_Y[0], r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "vol_mix", cx: KNOB_X[2], cy: KNOB_Y[0], r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "time_mix", cx: KNOB_X[3], cy: KNOB_Y[0], r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "filter", cx: KNOB_X[0], cy: KNOB_Y[1], r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "cutoff", cx: KNOB_X[1], cy: KNOB_Y[1], r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "resonance", cx: KNOB_X[2], cy: KNOB_Y[1], r: KNOB_R, caption: "", bipolar: false },
    Control::Knob { id: "mix", cx: KNOB_X[3], cy: KNOB_Y[1], r: KNOB_R, caption: "", bipolar: false },
];

/// 旋钮名字（截图里名字在旋钮上面）。
const LABELS: [(f32, f32, &'static str); 8] = [
    (KNOB_X[0], 190.0, "Volume slot"),
    (KNOB_X[1], 190.0, "Time slot"),
    (KNOB_X[2], 190.0, "Volume mix"),
    (KNOB_X[3], 190.0, "Time mix"),
    (KNOB_X[0], 380.0, "Filter"),
    (KNOB_X[1], 380.0, "Cutoff"),
    (KNOB_X[2], 380.0, "Resonance"),
    (KNOB_X[3], 380.0, "Mix"),
];

/// 7 个预设（截图写着 7 presets）：名字 + 8 个整数。
const PRESETS: &[(&str, &[i32])] = &[
    ("Gate Chopper", &[0, 0, 1000, 1000, 0, 12000, 0, 1000]),
    ("Half Gate", &[0, 1, 1000, 0, 0, 12000, 0, 1000]),
    ("Pump", &[1, 0, 700, 1000, 0, 12000, 0, 1000]),
    ("Quarter Stutter", &[0, 1, 0, 1000, 0, 12000, 0, 1000]),
    ("Eighth Chop", &[0, 2, 0, 1000, 0, 12000, 0, 1000]),
    ("Filter Sweep", &[0, 0, 0, 0, 1, 800, 300, 1000]),
    ("Phone", &[2, 0, 500, 0, 3, 1800, 500, 1000]),
];

// ---------------------------------------------------------------------------
// 配色：照截图——中灰面板、浅灰字、深灰旋钮、高亮黄（选中/旋钮弧）。

const PANEL_TOP: Color = Color::rgb(0x3E3E40);
const PANEL_BOTTOM: Color = Color::rgb(0x353537);
const HEAD_LINE: Color = Color::rgb(0x505052);
const ACCENT: Color = Color::rgb(0xE8D44A);
const ACCENT_DIM: Color = Color::rgb(0x8A7F2A);
const INK: Color = Color::rgb(0xE6E6E6);
const DIM: Color = Color::rgb(0x9A9A9C);

const TITLE: Font = Font::new(30).bold();
const SUB: Font = Font::new(15);
const TINY: Font = Font::new(13);

// ---------------------------------------------------------------------------
// DSP

#[derive(Clone, Copy, Debug, Default)]
struct Biquad { b0: f64, b1: f64, b2: f64, a1: f64, a2: f64, z1: f64, z2: f64 }

impl Biquad {
    fn norm(b0: f64, b1: f64, b2: f64, a0: f64, a1: f64, a2: f64) -> Self {
        Self { b0: b0 / a0, b1: b1 / a0, b2: b2 / a0, a1: a1 / a0, a2: a2 / a0, z1: 0.0, z2: 0.0 }
    }
    fn lowpass(sr: f64, f: f64, q: f64) -> Self {
        let w = std::f64::consts::TAU * clampf(f, 10.0, sr * 0.49) / sr;
        let (co, si) = (w.cos(), w.sin());
        let al = si / (2.0 * q.max(0.001));
        Self::norm((1.0 - co) / 2.0, 1.0 - co, (1.0 - co) / 2.0, 1.0 + al, -2.0 * co, 1.0 - al)
    }
    fn highpass(sr: f64, f: f64, q: f64) -> Self {
        let w = std::f64::consts::TAU * clampf(f, 10.0, sr * 0.49) / sr;
        let (co, si) = (w.cos(), w.sin());
        let al = si / (2.0 * q.max(0.001));
        Self::norm((1.0 + co) / 2.0, -(1.0 + co), (1.0 + co) / 2.0, 1.0 + al, -2.0 * co, 1.0 - al)
    }
    fn bandpass(sr: f64, f: f64, q: f64) -> Self {
        let w = std::f64::consts::TAU * clampf(f, 10.0, sr * 0.49) / sr;
        let (co, si) = (w.cos(), w.sin());
        let al = si / (2.0 * q.max(0.001));
        Self::norm(al, 0.0, -al, 1.0 + al, -2.0 * co, 1.0 - al)
    }
    fn process(&mut self, x: f64) -> f64 {
        let y = self.b0 * x + self.z1;
        self.z1 = self.b1 * x - self.a1 * y + self.z2;
        self.z2 = self.b2 * x - self.a2 * y;
        y
    }
    fn reset(&mut self) { self.z1 = 0.0; self.z2 = 0.0; }
}

fn clampf(x: f64, lo: f64, hi: f64) -> f64 { if x.is_finite() { x.clamp(lo, hi) } else { lo } }

struct Line { b: Vec<f32>, w: usize }
impl Line {
    fn new(n: usize) -> Self { Self { b: vec![0.0; n.max(2)], w: 0 } }
    fn push(&mut self, x: f32) { self.b[self.w] = x; self.w = (self.w + 1) % self.b.len(); }
    fn at(&self, d: usize) -> f32 { let n = self.b.len(); self.b[(self.w + n - (d % n)) % n] }
    fn read(&self, d: f64) -> f32 {
        let d = d.max(0.0);
        let i = d.floor() as usize;
        let f = (d - i as f64) as f32;
        let a = self.at(i);
        let b = self.at(i + 1);
        a + (b - a) * f
    }
    fn clear(&mut self) { self.b.iter_mut().for_each(|x| *x = 0.0); }
}

/// 音量槽的波形（-1..1）：0 = 门（半拍关半拍开），1 = 泵（上升锯齿），2 = 正弦，3 = 三角。
fn vol_shape(slot: i32, phase: f64) -> f64 {
    let p = phase - phase.floor();
    match slot {
        0 => if p < 0.5 { 1.0 } else { -1.0 },
        1 => 2.0 * p - 1.0,
        2 => (std::f64::consts::TAU * p).sin(),
        _ => 1.0 - 4.0 * (p - 0.5).abs(),
    }
}

struct ShaperBoxDsp {
    sr: f64,
    vph: f64,
    vslot: i32,
    tslot: i32,
    vmix: f64,
    tmix: f64,
    filter: i32,
    cutoff: f64,
    reso: f64,
    mix: f64,
    ll: Line,
    lr: Line,
    fl: Biquad,
    fr: Biquad,
    tl: f64,
    tr: f64,
    slot_pos: usize,
}

impl ShaperBoxDsp {
    fn new(sr: f64) -> Self {
        let mut s = Self { sr, vph: 0.0, vslot: 0, tslot: 0, vmix: 1.0, tmix: 1.0, filter: 0, cutoff: 12000.0, reso: 0.0, mix: 1.0,
            ll: Line::new(1), lr: Line::new(1), fl: Biquad::default(), fr: Biquad::default(), tl: 0.0, tr: 0.0, slot_pos: 0 };
        s.configure(&[0, 0, 1000, 1000, 0, 12000, 0, 1000]);
        s
    }
    fn configure(&mut self, v: &[i32]) {
        let f = |i: usize| v.get(i).copied().unwrap_or(0) as f64;
        self.vslot = v.get(0).copied().unwrap_or(0);
        self.tslot = v.get(1).copied().unwrap_or(0);
        self.vmix = (f(2) / 1000.0).clamp(0.0, 1.0);
        self.tmix = (f(3) / 1000.0).clamp(0.0, 1.0);
        self.filter = v.get(4).copied().unwrap_or(0);
        self.cutoff = f(5).max(20.0);
        self.reso = (f(6) / 1000.0).clamp(0.0, 1.0);
        self.mix = (f(7) / 1000.0).clamp(0.0, 1.0);
        let q = 0.707 + self.reso * 12.0;
        self.fl = match self.filter { 1 => Biquad::lowpass(self.sr, self.cutoff, q), 2 => Biquad::highpass(self.sr, self.cutoff, q), 3 => Biquad::bandpass(self.sr, self.cutoff, q), _ => Biquad::default() };
        self.fr = self.fl;
        // 时间切片的循环长度：120 BPM 下 1/4 = 0.5 s、1/8 = 0.25 s、1/16 = 0.125 s。
        let len = match self.tslot { 1 => 0.5, 2 => 0.25, 3 => 0.125, _ => 0.0 };
        let n = ((len * self.sr) as usize + 4).max(4);
        if self.tslot != 0 && self.ll.b.len() != n {
            self.ll = Line::new(n);
            self.lr = Line::new(n);
        }
    }
    fn reset(&mut self) { self.vph = 0.0; self.ll.clear(); self.lr.clear(); self.fl.reset(); self.fr.reset(); self.tl = 0.0; self.tr = 0.0; self.slot_pos = 0; }
    fn process(&mut self, l: &mut [f32], r: &mut [f32]) {
        let n = l.len();
        for i in 0..n {
            let (xl0, xr0) = (l[i] as f64, r[i] as f64);
            // 音量 LFO：2 Hz 一循环
            self.vph += 2.0 / self.sr;
            if self.vph >= 1.0 { self.vph -= 1.0; }
            let vs = vol_shape(self.vslot, self.vph);
            let vgr = 1.0 - self.vmix * (0.5 + 0.5 * vs);
            let (mut xl, mut xr) = (xl0 * vgr, xr0 * vgr);
            // 时间切片：在最近 len 个样本里循环重放
            if self.tslot != 0 {
                let len = self.ll.b.len();
                self.ll.push(xl as f32);
                self.lr.push(xr as f32);
                let d = self.slot_pos % len;
                let (sl, sr) = (self.ll.at(d) as f64, self.lr.at(d) as f64);
                self.slot_pos += 1;
                xl = xl * (1.0 - self.tmix) + sl * self.tmix;
                xr = xr * (1.0 - self.tmix) + sr * self.tmix;
            }
            // 滤波器
            if self.filter != 0 {
                xl = self.fl.process(xl);
                xr = self.fr.process(xr);
            }
            l[i] = (xl0 * (1.0 - self.mix) + xl * self.mix) as f32;
            r[i] = (xr0 * (1.0 - self.mix) + xr * self.mix) as f32;
        }
    }
}

// ---------------------------------------------------------------------------
// 页面

fn text(setting: usize, v: i32) -> String {
    match setting {
        VOL_SLOT => VOL_SLOT_NAMES[v.clamp(0, 3) as usize].to_string(),
        TIME_SLOT => TIME_SLOT_NAMES[v.clamp(0, 3) as usize].to_string(),
        VOL_MIX | TIME_MIX | RESONANCE | MIX => format!("{:.3} %", v as f32 / 1000.0),
        FILTER => FILTER_NAMES[v.clamp(0, 3) as usize].to_string(),
        CUTOFF => format!("{} Hz", v),
        _ => format!("{v}"),
    }
}

fn parse(setting: usize, s: &str) -> Option<i32> {
    let t = s.trim().to_ascii_lowercase();
    match setting {
        VOL_SLOT => VOL_SLOT_NAMES.iter().position(|n| n.eq_ignore_ascii_case(&t)).map(|p| p as i32)
            .or_else(|| t.strip_prefix("slot ").and_then(|x| x.parse::<i32>().ok()).map(|v| (v - 1).clamp(0, 3))),
        TIME_SLOT => TIME_SLOT_NAMES.iter().position(|n| n.eq_ignore_ascii_case(&t)).map(|p| p as i32),
        FILTER => FILTER_NAMES.iter().position(|n| n.eq_ignore_ascii_case(&t)).map(|p| p as i32),
        CUTOFF => t.trim_end_matches("hz").trim().parse::<f64>().ok().map(|x| x.round().clamp(20.0, 20000.0) as i32),
        _ => t.trim_end_matches('%').trim_end_matches(" %").trim().parse::<f64>().ok().map(|x| (x * 1000.0).round().clamp(0.0, 1000.0) as i32),
    }
}

fn backdrop(c: &mut Canvas, panel: Rect) {
    c.fill_rect_gradient(panel, PANEL_TOP, PANEL_BOTTOM, 0.0);
    c.fill_rect(Rect::new(0.0, 86.0, panel.w, 1.0), HEAD_LINE);
}

fn paint(c: &mut Canvas, _area: Rect, v: &[i32], _levels: Levels) {
    c.text(TITLE, 22.0, 12.0, INK, "ShaperBox");
    c.text(SUB, 22.0, 50.0, DIM, "Gridline port · GPL-3.0");
    // 顶右：IN/OUT 小指示
    for (i, name) in ["IN", "OUT"].iter().enumerate() {
        let y = 18.0 + i as f32 * 16.0;
        c.text(TINY, 640.0, y, DIM, name);
        c.fill_rrect(Rect::new(672.0, y + 3.0, 90.0, 8.0), 3.0, Color::rgb(0x2A2A2C));
    }
    // 底：参数与预设数
    c.text(TINY, 22.0, 560.0, DIM, &format!("{} parameters · {} presets", SETTINGS.len(), PRESETS.len()));
    // 预设名（框架的预设按钮由框架画在 CARDS 里；当前预设名写在卡片上面）
    let preset = PRESETS.iter().find(|(_, vals)| vals.iter().enumerate().all(|(k, &x)| v.get(k) == Some(&x))).map_or("Default", |(n, _)| *n);
    c.text_mid(TINY, 395.0, 29.0, INK, preset);
}

struct ShaperBoxSound { dsp: ShaperBoxDsp, v: [i32; 8] }

impl Sound for ShaperBoxSound {
    fn set(&mut self, v: &[i32]) {
        for (i, slot) in self.v.iter_mut().enumerate() { if let Some(x) = v.get(i) { *slot = *x; } }
        self.dsp.configure(&self.v);
    }
    fn set_sample_rate(&mut self, rate: u32) { self.dsp.sr = f64::from(rate); self.dsp.configure(&self.v); self.dsp.reset(); }
    fn reset(&mut self) { self.dsp.reset(); }
    fn process(&mut self, left: &mut [f32], right: &mut [f32]) { self.dsp.process(left, right); }
}

fn sound(rate: u32, v: &[i32]) -> Box<dyn Sound> {
    let mut s = ShaperBoxSound { dsp: ShaperBoxDsp::new(f64::from(rate)), v: [0; 8] };
    Sound::set(&mut s, v);
    Box::new(s)
}

pub const SPEC: &Spec = &Spec {
    name: "DS ShaperBox",
    word: "SHAPERBOX",
    about: "DS Studio's ShaperBox shaper",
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
    mark: Mark { x: 832.0, y: 596.0, anchor: 1.0, stacked: false },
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

pub struct DsShaperBoxKind;

impl Kind for DsShaperBoxKind {
    const SPEC: &'static Spec = SPEC;
    const CLAP_ID: &'static str = "org.openstudio.ds-shaperbox";
    const CLAP_DESCRIPTION: &'static str = "DS Studio's ShaperBox volume/time/filter shaper";
    const CLAP_FEATURES: &'static [ClapFeature] = &[
        ClapFeature::AudioEffect,
        ClapFeature::Tremolo,
        ClapFeature::Filter,
        ClapFeature::Stereo,
    ];
    const VST3_CLASS_ID: [u8; 16] = *b"DSStudioShaprBx0";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] = &[Vst3SubCategory::Fx];
}

pub type DsShaperBox = SmallFx<DsShaperBoxKind>;

#[cfg(not(feature = "linked"))]
nih_export_clap!(DsShaperBox);
#[cfg(not(feature = "linked"))]
nih_export_vst3!(DsShaperBox);
os_plugkit::linked_clap_entry!(DsShaperBox);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_control_per_setting_and_the_knobs_have_room() {
        assert_eq!(SPEC.controls.len(), SETTINGS.len());
        for c in SPEC.controls {
            if let Control::Knob { cx, cy, r, .. } = c {
                assert!(cx - r >= 0.0 && cx + r <= SIZE.0 as f32, "{cx}");
                assert!(cy - r >= 0.0 && cy + r <= SIZE.1 as f32, "{cy}");
            }
        }
    }

    #[test]
    fn value_texts_and_typed_values() {
        for (i, s) in SETTINGS.iter().enumerate() {
            let t = text(i, s.start);
            assert!(!t.is_empty());
            assert!(parse(i, &t).is_some(), "parse {} from {t}", s.id);
        }
    }
}
