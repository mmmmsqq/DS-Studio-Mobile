//! DS Dynamics：DS Studio 的 动态处理。
//!
//! 参数与界面走 `ds-kit` 的 `SmallFx`，DSP 在本 crate 内（压缩 + 噪声门 + 限幅）。

use ds_kit::{Card, Control, Kind, Levels, Mark, Setting, SmallFx, Sound, Spec};
use nih_plug::prelude::*;
use os_ui::{Canvas, Color, Font, Rect};

const SETTINGS: [Setting; 7] = [
    Setting { id: "thresh", name: "Threshold", range: (-480, 0), start: -180, magnet: None },
    Setting { id: "ratio", name: "Ratio", range: (10, 200), start: 40, magnet: None },
    Setting { id: "attack", name: "Attack", range: (0, 100), start: 10, magnet: None },
    Setting { id: "release", name: "Release", range: (10, 1000), start: 120, magnet: None },
    Setting { id: "gate", name: "Gate Thresh", range: (-600, -100), start: -600, magnet: None },
    Setting { id: "ceiling", name: "Ceiling", range: (-120, 0), start: -10, magnet: None },
    Setting { id: "mix", name: "Mix", range: (0, 100), start: 100, magnet: None },
];

const SIZE: (u32, u32) = (520, 256);
const CARDS: [Card; 1] = [Card { x0: 8.0, x1: 512.0, y0: 34.0, y1: 62.0, heading: "" }];

const CONTROLS: [Control; 7] = [
    Control::Knob { id: "thresh", cx: 65.0, cy: 186.0, r: 22.0, caption: "", bipolar: false },
    Control::Knob { id: "ratio", cx: 130.0, cy: 186.0, r: 22.0, caption: "", bipolar: false },
    Control::Knob { id: "attack", cx: 195.0, cy: 186.0, r: 22.0, caption: "", bipolar: false },
    Control::Knob { id: "release", cx: 260.0, cy: 186.0, r: 22.0, caption: "", bipolar: false },
    Control::Knob { id: "gate", cx: 325.0, cy: 186.0, r: 22.0, caption: "", bipolar: false },
    Control::Knob { id: "ceiling", cx: 390.0, cy: 186.0, r: 22.0, caption: "", bipolar: false },
    Control::Knob { id: "mix", cx: 455.0, cy: 186.0, r: 22.0, caption: "", bipolar: false },
];

const LABELS: [(f32, f32, &'static str); 7] = [
    (65.0, 152.0, "THRESHOLD"),
    (130.0, 152.0, "RATIO"),
    (195.0, 152.0, "ATTACK"),
    (260.0, 152.0, "RELEASE"),
    (325.0, 152.0, "GATE THRESH"),
    (390.0, 152.0, "CEILING"),
    (455.0, 152.0, "MIX"),
];

const PRESETS: &[(&str, &[i32])] = &[
    ("Default", &[-180, 40, 10, 120, -600, -10, 100]),
    ("Drums", &[-160, 45, 5, 80, -400, -6, 100]),
    ("Vocal", &[-200, 35, 8, 100, -450, -10, 100]),
];

const PANEL_TOP: Color = Color::rgb(0x1C232B);
const PANEL_BOTTOM: Color = Color::rgb(0x12171D);
const HEADER: Color = Color::rgb(0x222A33);
const HEAD_LINE: Color = Color::rgb(0x2E3842);
const WELL_FILL: Color = Color::rgb(0x0D1216);
const WELL_LINE: Color = Color::rgb(0x2A333D);
const GRID: Color = Color::rgb(0x1E262E);
const ACCENT: Color = Color::rgb(0xF0B33C);
const ACCENT_DIM: Color = Color::rgb(0x8E6A22);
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


struct DynDsp { sr: f64, comp: Comp, thresh: f64, ratio: f64, atk: f64, rel: f64, gate_th: f64, ceil: f64, mix: f64, gate_g: f64, gate_pole: Pole }
impl DynDsp {
    fn new(sr: f64) -> Self {
        let mut s = Self { sr, comp: Comp::default(), thresh: -18.0, ratio: 4.0, atk: 10.0, rel: 120.0, gate_th: 0.0, ceil: 0.89, mix: 1.0, gate_g: 1.0, gate_pole: Pole::default() };
        s.configure(&[-180, 40, 10, 120, -600, -10, 100]);
        s
    }
    fn configure(&mut self, v: &[i32]) {
        let f = |i: usize| v.get(i).copied().unwrap_or(0) as f64;
        self.thresh = f(0) / 10.0;
        self.ratio = (f(1) / 10.0).max(1.0);
        self.atk = f(2); self.rel = f(3);
        self.gate_th = lin(f(4) / 10.0);
        self.ceil = lin(f(5) / 10.0).max(0.001);
        self.mix = (f(6) / 100.0).clamp(0.0, 1.0);
        self.comp.times(self.sr, self.atk, self.rel);
        self.gate_pole = Pole::lp(self.sr, 20.0);
    }
    fn reset(&mut self) { self.comp.env = 0.0; self.gate_pole.reset(); self.gate_g = 1.0; }
    fn process(&mut self, l: &mut [f32], r: &mut [f32]) {
        for i in 0..l.len() {
            let (xl0, xr0) = (l[i] as f64, r[i] as f64);
            let (mut xl, mut xr) = (xl0, xr0);
            let g = self.comp.gain(xl.abs().max(xr.abs()), self.thresh, self.ratio, 6.0);
            xl *= g; xr *= g;
            let env = self.gate_pole.process(xl.abs().max(xr.abs()));
            let target = if env < self.gate_th { (env / self.gate_th.max(1e-9)).powf(2.0) } else { 1.0 };
            self.gate_g += (target - self.gate_g) * 0.05;
            xl *= self.gate_g; xr *= self.gate_g;
            let c = self.ceil;
            let lim = |x: f64| { let a = x.abs(); if a <= 0.7 * c { x } else { let t = (a - 0.7 * c) / (0.3 * c).max(1e-9); x.signum() * (0.7 * c + 0.3 * c * (t / (1.0 + t))) } };
            xl = lim(xl); xr = lim(xr);
            l[i] = (xl0 * (1.0 - self.mix) + xl * self.mix) as f32;
            r[i] = (xr0 * (1.0 - self.mix) + xr * self.mix) as f32;
        }
    }
}


fn text(k: usize, v: i32) -> String {
    match k {
        0 => { let d = v as f32 / 10.0; if d == 0.0 { "0.0dB".into() } else { format!("{d:+.1}dB") } }
        1 => format!("{:.1}:1", v as f32 / 10.0),
        2 => format!("{}ms", v),
        3 => format!("{}ms", v),
        4 => { let d = v as f32 / 10.0; if d == 0.0 { "0.0dB".into() } else { format!("{d:+.1}dB") } }
        5 => { let d = v as f32 / 10.0; if d == 0.0 { "0.0dB".into() } else { format!("{d:+.1}dB") } }
        6 => format!("{}%", v),
        _ => format!("{}", v),
    }
}



fn parse(k: usize, s: &str) -> Option<i32> {
    match k {
        0 => num(s).map(|x| (x * 10.0).round().clamp(-480.0, 0.0) as i32),
        1 => num(s).map(|x| (x * 10.0).round().clamp(10.0, 200.0) as i32),
        2 => num(s).map(|x| (x * 1.0).round().clamp(0.0, 100.0) as i32),
        3 => num(s).map(|x| (x * 1.0).round().clamp(10.0, 1000.0) as i32),
        4 => num(s).map(|x| (x * 10.0).round().clamp(-600.0, -100.0) as i32),
        5 => num(s).map(|x| (x * 10.0).round().clamp(-120.0, 0.0) as i32),
        6 => num(s).map(|x| (x * 1.0).round().clamp(0.0, 100.0) as i32),
        _ => None,
    }
}

fn num(s: &str) -> Option<f64> {
    let t = s.trim().to_ascii_lowercase();
    let t = t.trim_end_matches("db").trim_end_matches("hz").trim_end_matches("ms").trim_end_matches('%').trim_end_matches(":1").trim_end_matches('x').trim();
    let (body, mult) = if let Some(st) = t.strip_suffix('k') { (st, 1000.0) } else { (t, 1.0) };
    body.trim().parse::<f64>().ok().map(|x| x * mult)
}


struct DsDynamicsSound { dsp: DynDsp, v: [i32; 7] }

impl Sound for DsDynamicsSound {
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
    let mut s = DsDynamicsSound { dsp: DynDsp::new(f64::from(rate)), v: [0; 7] };
    Sound::set(&mut s, v);
    Box::new(s)
}


pub const SPEC: &Spec = &Spec {
    name: "DS Dynamics",
    word: "DYNAMICS",
    about: "DS Studio's Dynamics (compressor, gate, limiter)",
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
    c.text(TITLE, 22.0, 2.0, INK, "DS DYNAMICS");
    c.text(SUB, 22.0, 22.0, FAINT, "DYNAMICS · COMPRESSOR · GATE · LIMITER");
    let r = Rect::new(14.0, 68.0, 492.0, 78.0);
    c.fill_rrect(r, 6.0, WELL_FILL);
    c.stroke_rrect(r.inset(0.5), 6.0, 1.0, WELL_LINE);
    let t = format!("COMP {:.1} dB  {:.1}:1  A {} ms  R {} ms", v[0] as f32 / 10.0, v[1] as f32 / 10.0, v[2], v[3]);
    c.text(TINY, r.x + 10.0, r.y + 14.0, FAINT, &t);
    let t2 = format!("GATE {:.1} dB   CEILING {:.1} dB   MIX {}%", v[4] as f32 / 10.0, v[5] as f32 / 10.0, v[6]);
    c.text(TINY, r.x + 10.0, r.y + 34.0, FAINT, &t2);
}


pub struct DsDynamicsKind;

impl Kind for DsDynamicsKind {
    const SPEC: &'static Spec = SPEC;
    const CLAP_ID: &'static str = "org.openstudio.ds-dynamics";
    const CLAP_DESCRIPTION: &'static str = "DS Studio's Dynamics (compressor, gate, limiter)";
    const CLAP_FEATURES: &'static [ClapFeature] = &[
ClapFeature::AudioEffect,
        ClapFeature::Compressor,
        ClapFeature::Gate,
        ClapFeature::Limiter,
        ClapFeature::Stereo,
    ];
    const VST3_CLASS_ID: [u8; 16] = *b"DSStudioDynamcs0";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] = &[Vst3SubCategory::Fx];
}

pub type DsDynamics = SmallFx<DsDynamicsKind>;

#[cfg(not(feature = "linked"))]
nih_export_clap!(DsDynamics);
#[cfg(not(feature = "linked"))]
nih_export_vst3!(DsDynamics);
os_plugkit::linked_clap_entry!(DsDynamics);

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
