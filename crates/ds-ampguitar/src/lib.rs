//! DS Amp Guitar：DS Studio 的 吉他音箱。
//!
//! 参数与界面走 `ds-kit` 的 `SmallFx`，DSP 在本 crate 内（增益 + 饱和 + 音色/临场 + 箱体滤波）。

use ds_kit::{Card, Control, Kind, Levels, Mark, Setting, SmallFx, Sound, Spec};
use nih_plug::prelude::*;
use os_ui::{Canvas, Color, Font, Rect};

const SETTINGS: [Setting; 6] = [
    Setting { id: "drive", name: "Drive", range: (0, 100), start: 40, magnet: None },
    Setting { id: "tone", name: "Tone", range: (0, 100), start: 50, magnet: None },
    Setting { id: "presence", name: "Presence", range: (0, 100), start: 50, magnet: None },
    Setting { id: "cab", name: "Cab", range: (0, 3), start: 0, magnet: None },
    Setting { id: "low", name: "Low", range: (0, 100), start: 50, magnet: None },
    Setting { id: "mix", name: "Mix", range: (0, 100), start: 100, magnet: None },
];

const SIZE: (u32, u32) = (520, 256);
const CARDS: [Card; 1] = [Card { x0: 8.0, x1: 512.0, y0: 34.0, y1: 62.0, heading: "" }];

const CONTROLS: [Control; 6] = [
    Control::Knob { id: "drive", cx: 74.0, cy: 186.0, r: 22.0, caption: "", bipolar: false },
    Control::Knob { id: "tone", cx: 149.0, cy: 186.0, r: 22.0, caption: "", bipolar: false },
    Control::Knob { id: "presence", cx: 223.0, cy: 186.0, r: 22.0, caption: "", bipolar: false },
    Control::Knob { id: "cab", cx: 297.0, cy: 186.0, r: 22.0, caption: "", bipolar: false },
    Control::Knob { id: "low", cx: 371.0, cy: 186.0, r: 22.0, caption: "", bipolar: false },
    Control::Knob { id: "mix", cx: 446.0, cy: 186.0, r: 22.0, caption: "", bipolar: false },
];

const LABELS: [(f32, f32, &'static str); 6] = [
    (74.0, 152.0, "DRIVE"),
    (149.0, 152.0, "TONE"),
    (223.0, 152.0, "PRESENCE"),
    (297.0, 152.0, "CAB"),
    (371.0, 152.0, "LOW"),
    (446.0, 152.0, "MIX"),
];

const PRESETS: &[(&str, &[i32])] = &[
    ("Clean", &[10, 50, 50, 2, 50, 100]),
    ("Crunch", &[50, 55, 60, 0, 55, 100]),
    ("Lead", &[80, 60, 70, 1, 60, 100]),
];

const PANEL_TOP: Color = Color::rgb(0x1C232B);
const PANEL_BOTTOM: Color = Color::rgb(0x12171D);
const HEADER: Color = Color::rgb(0x222A33);
const HEAD_LINE: Color = Color::rgb(0x2E3842);
const WELL_FILL: Color = Color::rgb(0x0D1216);
const WELL_LINE: Color = Color::rgb(0x2A333D);
const GRID: Color = Color::rgb(0x1E262E);
const ACCENT: Color = Color::rgb(0xE0A030);
const ACCENT_DIM: Color = Color::rgb(0x8A5F18);
const TRACK: Color = Color::rgb(0x1A2229);
const INK: Color = Color::rgb(0xD5DEE4);
const FAINT: Color = Color::rgb(0x7C8A95);

const TITLE: Font = Font::condensed(18, 0).bold();
const SUB: Font = Font::new(8).bold();
const TINY: Font = Font::new(8);

// ---------------------------------------------------------------------------
// DSP helpers: biquad filters (RBJ cookbook), a ring-buffer delay, a compressor and a one-pole.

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
    fn peaking(sr: f64, f: f64, q: f64, gain_db: f64) -> Self {
        let w = std::f64::consts::TAU * clampf(f, 10.0, sr * 0.49) / sr;
        let (co, si) = (w.cos(), w.sin());
        let al = si / (2.0 * q.max(0.001));
        let a = 10f64.powf(gain_db / 40.0);
        Self::norm(1.0 + al * a, -2.0 * co, 1.0 - al * a, 1.0 + al / a, -2.0 * co, 1.0 - al / a)
    }
    fn lowshelf(sr: f64, f: f64, gain_db: f64) -> Self {
        let w = std::f64::consts::TAU * clampf(f, 10.0, sr * 0.49) / sr;
        let (co, si) = (w.cos(), w.sin());
        let a = 10f64.powf(gain_db / 40.0);
        let sa = 2.0 * a.sqrt() * si / 2.0 * 2.0f64.sqrt();
        Self::norm(
            a * ((a + 1.0) - (a - 1.0) * co + sa), 2.0 * a * ((a - 1.0) - (a + 1.0) * co), a * ((a + 1.0) - (a - 1.0) * co - sa),
            (a + 1.0) + (a - 1.0) * co + sa, -2.0 * ((a - 1.0) + (a + 1.0) * co), (a + 1.0) + (a - 1.0) * co - sa,
        )
    }
    fn highshelf(sr: f64, f: f64, gain_db: f64) -> Self {
        let w = std::f64::consts::TAU * clampf(f, 10.0, sr * 0.49) / sr;
        let (co, si) = (w.cos(), w.sin());
        let a = 10f64.powf(gain_db / 40.0);
        let sa = 2.0 * a.sqrt() * si / 2.0 * 2.0f64.sqrt();
        Self::norm(
            a * ((a + 1.0) + (a - 1.0) * co + sa), -2.0 * a * ((a - 1.0) + (a + 1.0) * co), a * ((a + 1.0) + (a - 1.0) * co - sa),
            (a + 1.0) - (a - 1.0) * co + sa, 2.0 * ((a - 1.0) - (a + 1.0) * co), (a + 1.0) - (a - 1.0) * co - sa,
        )
    }
    fn process(&mut self, x: f64) -> f64 {
        let y = self.b0 * x + self.z1;
        self.z1 = self.b1 * x - self.a1 * y + self.z2;
        self.z2 = self.b2 * x - self.a2 * y;
        y
    }
    fn reset(&mut self) { self.z1 = 0.0; self.z2 = 0.0; }
    fn mag(&self, sr: f64, f: f64) -> f64 {
        let w = std::f64::consts::TAU * f / sr;
        let (c1, s1) = (w.cos(), w.sin());
        let (c2, s2) = ((2.0 * w).cos(), (2.0 * w).sin());
        let nr = self.b0 + self.b1 * c1 + self.b2 * c2;
        let ni = -(self.b1 * s1 + self.b2 * s2);
        let dr = 1.0 + self.a1 * c1 + self.a2 * c2;
        let di = -(self.a1 * s1 + self.a2 * s2);
        ((nr * nr + ni * ni) / (dr * dr + di * di).max(1e-30)).sqrt()
    }
}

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

fn clampf(x: f64, lo: f64, hi: f64) -> f64 { if x.is_finite() { x.clamp(lo, hi) } else { lo } }
fn lin(db: f64) -> f64 { 10f64.powf(db / 20.0) }

#[derive(Clone, Copy, Debug, Default)]
struct Comp { env: f64, atk: f64, rel: f64 }
impl Comp {
    fn times(&mut self, sr: f64, atk_ms: f64, rel_ms: f64) {
        self.atk = (-1.0 / (atk_ms.max(0.05) * 0.001 * sr).max(1.0)).exp();
        self.rel = (-1.0 / (rel_ms.max(0.05) * 0.001 * sr).max(1.0)).exp();
    }
    fn gain(&mut self, x: f64, thresh_db: f64, ratio: f64, knee_db: f64) -> f64 {
        let level = x.abs();
        let coef = if level > self.env { self.atk } else { self.rel };
        self.env = level + (self.env - level) * coef;
        let db = if self.env > 1e-9 { 20.0 * self.env.log10() } else { -120.0 };
        let over = db - thresh_db;
        let k = knee_db.max(0.0);
        let gr = if k > 0.0 && over.abs() * 2.0 <= k {
            (1.0 / ratio.max(1.0) - 1.0) * over * over / (2.0 * k)
        } else if over > k / 2.0 {
            (1.0 / ratio.max(1.0) - 1.0) * over
        } else { 0.0 };
        10f64.powf(gr / 20.0)
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct Pole { z: f64, a: f64 }
impl Pole {
    fn lp(sr: f64, f: f64) -> Self { Self { z: 0.0, a: (-std::f64::consts::TAU * clampf(f, 5.0, sr * 0.49) / sr).exp() } }
    fn process(&mut self, x: f64) -> f64 { self.z = x + (self.z - x) * self.a; self.z }
    fn reset(&mut self) { self.z = 0.0; }
}


struct AmpDsp { sr: f64, drive: f64, lp: Pole, hp: Biquad, cab_lp: Biquad, pres: Biquad, low: Biquad, mix: f64 }
impl AmpDsp {
    fn new(sr: f64) -> Self { let mut s = Self { sr, drive: 0.4, lp: Pole::default(), hp: Biquad::default(), cab_lp: Biquad::default(), pres: Biquad::default(), low: Biquad::default(), mix: 1.0 }; s.configure(&[40, 50, 50, 0, 50, 100]); s }
    fn configure(&mut self, v: &[i32]) {
        let f = |i: usize| v.get(i).copied().unwrap_or(0) as f64;
        self.drive = f(0) / 100.0;
        let tone = f(1) / 100.0;
        let pres = f(2) / 100.0;
        let low = f(4) / 100.0;
        let cab = v.get(3).copied().unwrap_or(0);
        self.lp = Pole::lp(self.sr, 1500.0 + tone * 5000.0);
        self.hp = Biquad::highpass(self.sr, 70.0, 0.707);
        let (cl, chz) = match cab { 0 => (4200.0, 90.0), 1 => (3600.0, 80.0), 2 => (6000.0, 60.0), _ => (20000.0, 20.0) };
        self.cab_lp = Biquad::lowpass(self.sr, cl, 0.707);
        self.hp = Biquad::highpass(self.sr, chz, 0.707);
        self.pres = Biquad::highshelf(self.sr, 2500.0, (pres - 0.5) * 12.0);
        self.low = Biquad::lowshelf(self.sr, 120.0, (low - 0.5) * 12.0);
        self.mix = (f(5) / 100.0).clamp(0.0, 1.0);
    }
    fn reset(&mut self) { self.lp.reset(); self.hp.reset(); self.cab_lp.reset(); self.pres.reset(); self.low.reset(); }
    fn process(&mut self, l: &mut [f32], r: &mut [f32]) {
        let g = 1.0 + self.drive * 20.0;
        for i in 0..l.len() {
            let (xl0, xr0) = (l[i] as f64, r[i] as f64);
            let sat = |x: f64, lp: &mut Pole, hp: &mut Biquad, cab: &mut Biquad, pres: &mut Biquad, low: &mut Biquad| -> f64 {
                let mut y = (x * g).tanh();
                y = lp.process(y);
                y = hp.process(y);
                y = cab.process(y);
                y = pres.process(y);
                y = low.process(y);
                y
            };
            let xl = sat(xl0, &mut self.lp, &mut self.hp, &mut self.cab_lp, &mut self.pres, &mut self.low);
            let xr = sat(xr0, &mut self.lp, &mut self.hp, &mut self.cab_lp, &mut self.pres, &mut self.low);
            l[i] = (xl0 * (1.0 - self.mix) + xl * self.mix) as f32;
            r[i] = (xr0 * (1.0 - self.mix) + xr * self.mix) as f32;
        }
    }
}


fn text(k: usize, v: i32) -> String {
    match k {
        0 => format!("{}%", v),
        1 => format!("{}%", v),
        2 => format!("{}%", v),
        3 => CHOICES_3[v.clamp(0, 3) as usize].to_string(),
        4 => format!("{}%", v),
        5 => format!("{}%", v),
        _ => format!("{}", v),
    }
}

const CHOICES_3: &[&str] = &["British", "American", "Clean", "Off"];

fn parse(k: usize, s: &str) -> Option<i32> {
    match k {
        0 => num(s).map(|x| (x * 1.0).round().clamp(0.0, 100.0) as i32),
        1 => num(s).map(|x| (x * 1.0).round().clamp(0.0, 100.0) as i32),
        2 => num(s).map(|x| (x * 1.0).round().clamp(0.0, 100.0) as i32),
        3 => { let t = s.trim().to_ascii_lowercase(); ["British", "American", "Clean", "Off"].iter().position(|n| n.eq_ignore_ascii_case(&t)).map(|p| p as i32).or_else(|| t.parse::<i32>().ok()).map(|v| v.clamp(0, 3)) }
        4 => num(s).map(|x| (x * 1.0).round().clamp(0.0, 100.0) as i32),
        5 => num(s).map(|x| (x * 1.0).round().clamp(0.0, 100.0) as i32),
        _ => None,
    }
}

fn num(s: &str) -> Option<f64> {
    let t = s.trim().to_ascii_lowercase();
    let t = t.trim_end_matches("db").trim_end_matches("hz").trim_end_matches("ms").trim_end_matches('%').trim_end_matches(":1").trim_end_matches('x').trim();
    let (body, mult) = if let Some(st) = t.strip_suffix('k') { (st, 1000.0) } else { (t, 1.0) };
    body.trim().parse::<f64>().ok().map(|x| x * mult)
}


struct DsAmpGuitarSound { dsp: AmpDsp, v: [i32; 6] }

impl Sound for DsAmpGuitarSound {
    fn set(&mut self, v: &[i32]) {
        for (i, slot) in self.v.iter_mut().enumerate() { if let Some(x) = v.get(i) { *slot = *x; } }
        self.dsp.configure(&self.v);
    }
    fn set_sample_rate(&mut self, rate: u32) {
        self.dsp.sr = f64::from(rate);
        self.dsp.configure(&self.v);
        self.dsp.reset();
    }
    fn reset(&mut self) { self.dsp.reset(); }
    fn process(&mut self, left: &mut [f32], right: &mut [f32]) { self.dsp.process(left, right); }
}

fn sound(rate: u32, v: &[i32]) -> Box<dyn Sound> {
    let mut s = DsAmpGuitarSound { dsp: AmpDsp::new(f64::from(rate)), v: [0; 6] };
    Sound::set(&mut s, v);
    Box::new(s)
}


pub const SPEC: &Spec = &Spec {
    name: "DS Amp Guitar",
    word: "AMP GUITAR",
    about: "DS Studio's Amp Guitar amp sim",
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
    mark: Mark { x: 512.0, y: 14.0, anchor: 1.0, stacked: false },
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

fn backdrop(c: &mut Canvas, panel: Rect) {
    c.fill_rect_gradient(panel, PANEL_TOP, PANEL_BOTTOM, 0.0);
    c.fill_rect(Rect::new(0.0, 0.0, panel.w, 34.0), HEADER);
    c.fill_rect(Rect::new(0.0, 34.0, panel.w, 1.0), HEAD_LINE);
    c.fill_rrect(Rect::new(12.0, 9.0, 3.0, 12.0), 1.5, ACCENT);
}


fn paint(c: &mut Canvas, _area: Rect, v: &[i32], _levels: Levels) {
    c.text(TITLE, 22.0, 2.0, INK, "DS AMP GUITAR");
    c.text(SUB, 22.0, 22.0, FAINT, "DISTORTION · AMP SIMULATOR");
    let r = Rect::new(14.0, 68.0, 492.0, 78.0);
    c.fill_rrect(r, 6.0, WELL_FILL);
    c.stroke_rrect(r.inset(0.5), 6.0, 1.0, WELL_LINE);
    let cab = ["British", "American", "Clean", "Off"][v[3].clamp(0, 3) as usize];
    let t = format!("DRIVE {:.0}%   TONE {:.0}%   CAB {cab}", v[0], v[1]);
    c.text(TINY, r.x + 10.0, r.y + 14.0, FAINT, &t);
    let w = r.w - 20.0;
    let d = (v[0] as f32 / 100.0).clamp(0.0, 1.0);
    c.fill_rrect(Rect::new(r.x + 10.0, r.y + 34.0, w, 12.0), 3.0, TRACK);
    if d > 0.0 { c.fill_rrect(Rect::new(r.x + 10.0, r.y + 34.0, w * d, 12.0), 3.0, ACCENT); }
}


pub struct DsAmpGuitarKind;

impl Kind for DsAmpGuitarKind {
    const SPEC: &'static Spec = SPEC;
    const CLAP_ID: &'static str = "org.openstudio.ds-ampguitar";
    const CLAP_DESCRIPTION: &'static str = "DS Studio's Amp Guitar amp sim";
    const CLAP_FEATURES: &'static [ClapFeature] = &[
ClapFeature::AudioEffect,
        ClapFeature::Distortion,
        ClapFeature::Filter,
        ClapFeature::Stereo,
    ];
    const VST3_CLASS_ID: [u8; 16] = *b"DSStudioAmpGtr00";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] = &[Vst3SubCategory::Fx];
}

pub type DsAmpGuitar = SmallFx<DsAmpGuitarKind>;

#[cfg(not(feature = "linked"))]
nih_export_clap!(DsAmpGuitar);
#[cfg(not(feature = "linked"))]
nih_export_vst3!(DsAmpGuitar);
os_plugkit::linked_clap_entry!(DsAmpGuitar);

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
