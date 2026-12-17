//! DS Auto-Tune EFX：DS Studio 的实时变调 + 效果架，照 EPSM「Choongtai Auto-Tune EFX」截图排的页面。
//!
//! 18 个参数，DSP 在本 crate 内：交叉淡化的变调器（移调半音，Retune Speed 是平滑速度，Humanize 是抖动，
//! Mix 干湿），共振峰 / 喉音（两个高架滤波），效果架（合唱 / 延迟 / 混响 / 过载）+ EFX Gain。
//!
//! 页面 840×560（深色 + 青色）：顶部 "DS AUTO-TUNE EFX" 字标 + INPUT TYPE / KEY / SCALE 下拉条 + FORMANT /
//! AUTO KEY 按钮 + MIX 旋钮；中间左 RETUNE SPEED 大旋钮、中 AUTO-TUNE 刻度盘（-100..+100）、右 HUMANIZE
//! 大旋钮；右侧 PATCHES 列表（10 个）+ EFFECTS 四个效果槽；底部 4 个效果旋钮 + PITCH / THROAT + 键盘。
//!
//! 参数顺序固定：retune, input_type, key, formant, auto_key, mix, humanize, trigger, motion, auto_efx,
//! efx_gain, patch, pitch, throat, chorus, delay, reverb, drive。

use std::f64::consts::TAU;

use ds_kit::{Card, Control, Kind, Levels, Mark, Setting, SmallFx, Sound, Spec};
use nih_plug::prelude::*;
use os_ui::{Canvas, Color, Font, Rect};

/// 参数下标。
const RETUNE: usize = 0;
const INPUT_TYPE: usize = 1;
const KEY: usize = 2;
const FORMANT: usize = 3;
const AUTO_KEY: usize = 4;
const MIX: usize = 5;
const HUMANIZE: usize = 6;
const TRIGGER: usize = 7;
const MOTION: usize = 8;
const AUTO_EFX: usize = 9;
const EFX_GAIN: usize = 10;
const PATCH: usize = 11;
const PITCH: usize = 12;
const THROAT: usize = 13;
const CHORUS: usize = 14;
const DELAY: usize = 15;
const REVERB: usize = 16;
const DRIVE: usize = 17;

const INPUT_NAMES: [&str; 6] = ["Soprano", "Alto", "Tenor", "Low Male", "Instrument", "Bass Inst"];
const KEY_NAMES: [&str; 25] = [
    "Chromatic", "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
    "Cm", "C#m", "Dm", "D#m", "Em", "Fm", "F#m", "Gm", "G#m", "Am", "A#m", "Bm",
];
const PATCH_NAMES: [&str; 10] = [
    "Clean Vocal", "Hard Tune Pop", "Robot Choir", "Double Take", "Deep Throat",
    "Breathy Air", "Tube Warmth", "Alien Voice", "Echo Chamber", "Chorus Wash",
];

const SETTINGS: [Setting; 18] = [
    Setting { id: "retune", name: "Retune Speed", range: (0, 100), start: 20, magnet: None },
    Setting { id: "input_type", name: "Input Type", range: (0, 5), start: 0, magnet: None },
    Setting { id: "key", name: "Key", range: (0, 24), start: 0, magnet: Some(0) },
    Setting { id: "formant", name: "Formant", range: (0, 1), start: 0, magnet: Some(0) },
    Setting { id: "auto_key", name: "Auto Key", range: (0, 1), start: 0, magnet: Some(0) },
    Setting { id: "mix", name: "Mix", range: (0, 100), start: 100, magnet: Some(100) },
    Setting { id: "humanize", name: "Humanize", range: (0, 100), start: 0, magnet: Some(0) },
    Setting { id: "trigger", name: "Trigger Mode", range: (0, 1), start: 0, magnet: None },
    Setting { id: "motion", name: "Auto-Motion", range: (0, 2), start: 0, magnet: None },
    Setting { id: "auto_efx", name: "Auto-EFX", range: (0, 1), start: 0, magnet: None },
    Setting { id: "efx_gain", name: "EFX Gain", range: (0, 100), start: 50, magnet: Some(50) },
    Setting { id: "patch", name: "Patch", range: (0, 9), start: 0, magnet: None },
    Setting { id: "pitch", name: "Pitch", range: (-24, 24), start: 0, magnet: Some(0) },
    Setting { id: "throat", name: "Throat", range: (0, 100), start: 50, magnet: Some(50) },
    Setting { id: "chorus", name: "Chorus", range: (0, 100), start: 0, magnet: Some(0) },
    Setting { id: "delay", name: "Delay", range: (0, 100), start: 0, magnet: Some(0) },
    Setting { id: "reverb", name: "Reverb", range: (0, 100), start: 0, magnet: Some(0) },
    Setting { id: "drive", name: "Drive", range: (0, 100), start: 0, magnet: Some(0) },
];

const PANEL: (u32, u32) = (840, 560);
const CARDS: [Card; 1] = [Card { x0: 560.0, x1: 820.0, y0: 6.0, y1: 42.0, heading: "" }];

const BAR_Y: [f32; 3] = [64.0, 92.0, 120.0];

const RETUNE_CX: f32 = 150.0;
const DIAL_CX: f32 = 330.0;
const HUMANIZE_CX: f32 = 510.0;
const BIG_CY: f32 = 260.0;
const BIG_R: f32 = 40.0;

const CONTROLS: [Control; 18] = [
    Control::Knob { id: "retune", cx: RETUNE_CX, cy: BIG_CY, r: BIG_R, caption: "RETUNE", bipolar: false },
    Control::Knob { id: "pitch", cx: DIAL_CX, cy: BIG_CY, r: 46.0, caption: "AUTO-TUNE", bipolar: true },
    Control::Knob { id: "humanize", cx: HUMANIZE_CX, cy: BIG_CY, r: BIG_R, caption: "HUMANIZE", bipolar: false },
    Control::Knob { id: "mix", cx: 660.0, cy: 120.0, r: 22.0, caption: "MIX", bipolar: false },
    Control::Knob { id: "formant", cx: 720.0, cy: 120.0, r: 18.0, caption: "FORMANT", bipolar: false },
    Control::Knob { id: "auto_key", cx: 790.0, cy: 120.0, r: 18.0, caption: "AUTO KEY", bipolar: false },
    Control::Knob { id: "efx_gain", cx: 660.0, cy: 200.0, r: 18.0, caption: "EFX GAIN", bipolar: false },
    Control::Knob { id: "patch", cx: 740.0, cy: 200.0, r: 18.0, caption: "PATCH", bipolar: false },
    Control::Knob { id: "chorus", cx: 150.0, cy: 430.0, r: 20.0, caption: "CHORUS", bipolar: false },
    Control::Knob { id: "delay", cx: 260.0, cy: 430.0, r: 20.0, caption: "DELAY", bipolar: false },
    Control::Knob { id: "reverb", cx: 370.0, cy: 430.0, r: 20.0, caption: "REVERB", bipolar: false },
    Control::Knob { id: "drive", cx: 480.0, cy: 430.0, r: 20.0, caption: "DRIVE", bipolar: false },
    Control::Knob { id: "throat", cx: 610.0, cy: 430.0, r: 20.0, caption: "THROAT", bipolar: false },
    Control::Knob { id: "trigger", cx: 700.0, cy: 430.0, r: 16.0, caption: "TRIG", bipolar: false },
    Control::Knob { id: "motion", cx: 770.0, cy: 430.0, r: 16.0, caption: "MOTION", bipolar: false },
    Control::Segments { id: "input_type", x0: 160.0, x1: 520.0, y: BAR_Y[0], names: &INPUT_NAMES },
    Control::Segments { id: "key", x0: 160.0, x1: 320.0, y: BAR_Y[1], names: &KEY_NAMES },
    Control::Segments { id: "auto_efx", x0: 340.0, x1: 520.0, y: BAR_Y[2], names: &["Off", "Auto-EFX"] },
];

// ---------------------------------------------------------------------------------------------------------------
// 配色

const PANEL_TOP: Color = Color::rgb(0x142026);
const PANEL_BOTTOM: Color = Color::rgb(0x0A1014);
const HEAD_LINE: Color = Color::rgb(0x24343C);
const ACCENT: Color = Color::rgb(0x37C8C0);
const INK: Color = Color::rgb(0xE0EBE9);
const DIM: Color = Color::rgb(0x7E9690);
const WELL_BG: Color = Color::rgb(0x0C1418);
const WELL_LINE: Color = Color::rgb(0x24343C);

const TITLE: Font = Font::new(24).bold();
const GROUP: Font = Font::new(13).bold();
const TINY: Font = Font::new(11);

// ---------------------------------------------------------------------------------------------------------------
// DSP

struct Shifter {
    buf: Vec<f32>,
    w: usize,
    phase: f64,
    win: f64,
    ratio_now: f64,
}

impl Shifter {
    fn new(sr: f64) -> Self {
        let win = (sr * 0.030).round().max(64.0);
        let n = (2.0 * win) as usize + 8;
        Self { buf: vec![0.0; n], w: 0, phase: 0.0, win, ratio_now: 1.0 }
    }
    fn reset(&mut self) {
        self.buf.iter_mut().for_each(|x| *x = 0.0);
        self.w = 0;
        self.phase = 0.0;
    }
    #[inline]
    fn tap(&self, d: f64) -> f64 {
        let n = self.buf.len();
        let i = d.floor() as usize;
        let f = d - i as f64;
        let a = self.buf[(self.w + n - (i % n)) % n] as f64;
        let b = self.buf[(self.w + n - ((i + 1) % n)) % n] as f64;
        a + (b - a) * f
    }
    #[inline]
    fn process(&mut self, x: f64, ratio: f64) -> f64 {
        self.buf[self.w] = x as f32;
        let p1 = self.phase;
        let p2 = (p1 + 0.5).fract();
        let g1 = 0.5 - 0.5 * (TAU * p1).cos();
        let g2 = 0.5 - 0.5 * (TAU * p2).cos();
        let y = g1 * self.tap(p1 * self.win) + g2 * self.tap(p2 * self.win);
        let ph = self.phase + (1.0 - ratio) / self.win;
        self.phase = ph - ph.floor();
        self.w = (self.w + 1) % self.buf.len();
        y
    }
}

#[derive(Clone, Copy)]
struct Biquad {
    b0: f64, b1: f64, b2: f64, a1: f64, a2: f64, z1: f64, z2: f64,
}

impl Biquad {
    fn highshelf(sr: f64, f: f64, gain_db: f64) -> Self {
        let w = TAU * f.clamp(20.0, sr * 0.49) / sr;
        let (co, si) = (w.cos(), w.sin());
        let a = 10f64.powf(gain_db / 40.0);
        let alpha = si / 2.0 * 2.0f64.sqrt();
        let two = 2.0 * a.sqrt() * alpha;
        let b0 = a * ((a + 1.0) + (a - 1.0) * co + two);
        let b1 = -2.0 * a * ((a - 1.0) + (a + 1.0) * co);
        let b2 = a * ((a + 1.0) + (a - 1.0) * co - two);
        let a0 = (a + 1.0) - (a - 1.0) * co + two;
        let a1 = 2.0 * ((a - 1.0) - (a + 1.0) * co);
        let a2 = (a + 1.0) - (a - 1.0) * co - two;
        Self { b0: b0 / a0, b1: b1 / a0, b2: b2 / a0, a1: a1 / a0, a2: a2 / a0, z1: 0.0, z2: 0.0 }
    }
    fn process(&mut self, x: f64) -> f64 {
        let y = self.b0 * x + self.z1;
        self.z1 = self.b1 * x - self.a1 * y + self.z2;
        self.z2 = self.b2 * x - self.a2 * y;
        y
    }
    fn reset(&mut self) { self.z1 = 0.0; self.z2 = 0.0; }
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

struct EfxDsp {
    sr: f64,
    sh_l: Shifter,
    sh_r: Shifter,
    ratio_to: f64,
    smooth: f64,
    humanize: f64,
    mix: f64,
    formant_l: Biquad,
    formant_r: Biquad,
    throat_l: Biquad,
    throat_r: Biquad,
    formant_on: bool,
    throat_amt: f64,
    chorus_l: Line,
    chorus_r: Line,
    chorus_lfo: f64,
    delay_l: Line,
    delay_r: Line,
    rev_l: Line,
    rev_r: Line,
    rev2_l: Line,
    rev2_r: Line,
    fx: [f64; 4],
    fx_gain: f64,
    seed: f64,
}

impl EfxDsp {
    fn new(sr: f64) -> Self {
        let mut s = Self {
            sr,
            sh_l: Shifter::new(sr),
            sh_r: Shifter::new(sr),
            ratio_to: 1.0,
            smooth: 1.0,
            humanize: 0.0,
            mix: 1.0,
            formant_l: Biquad::highshelf(sr, 2000.0, 0.0),
            formant_r: Biquad::highshelf(sr, 2000.0, 0.0),
            throat_l: Biquad::highshelf(sr, 1200.0, 0.0),
            throat_r: Biquad::highshelf(sr, 1200.0, 0.0),
            formant_on: false,
            throat_amt: 0.0,
            chorus_l: Line::new((sr * 0.03) as usize + 4),
            chorus_r: Line::new((sr * 0.03) as usize + 4),
            chorus_lfo: 0.0,
            delay_l: Line::new((sr * 0.5) as usize + 4),
            delay_r: Line::new((sr * 0.5) as usize + 4),
            rev_l: Line::new((sr * 0.09) as usize + 4),
            rev_r: Line::new((sr * 0.09) as usize + 4),
            rev2_l: Line::new((sr * 0.06) as usize + 4),
            rev2_r: Line::new((sr * 0.06) as usize + 4),
            fx: [0.0; 4],
            fx_gain: 1.0,
            seed: 0.0,
        };
        s.configure(&[20, 0, 0, 0, 0, 100, 0, 0, 0, 0, 50, 0, 0, 50, 0, 0, 0, 0]);
        s
    }
    fn configure(&mut self, v: &[i32]) {
        let f = |i: usize| v.get(i).copied().unwrap_or(0) as f64;
        let pitch = f(PITCH);
        self.ratio_to = 2f64.powf(pitch / 12.0);
        let retune = f(RETUNE);
        let tau = 0.002 + retune / 100.0 * 0.5;
        self.smooth = (-1.0 / (tau * self.sr).max(1.0)).exp();
        self.humanize = f(HUMANIZE) / 100.0 * 0.06;
        self.mix = (f(MIX) / 100.0).clamp(0.0, 1.0);
        self.formant_on = f(FORMANT) > 0.0;
        self.throat_amt = (f(THROAT) / 50.0 - 1.0).clamp(-1.0, 1.0);
        let ff = 2000.0 * 2f64.powf(self.throat_amt * 0.5);
        let fg = if self.formant_on { 6.0 * self.throat_amt } else { 0.0 };
        self.formant_l = Biquad::highshelf(self.sr, ff, fg);
        self.formant_r = Biquad::highshelf(self.sr, ff, fg);
        let tf = 1200.0 * 2f64.powf(self.throat_amt * 0.4);
        self.throat_l = Biquad::highshelf(self.sr, tf, 4.0 * self.throat_amt);
        self.throat_r = Biquad::highshelf(self.sr, tf, 4.0 * self.throat_amt);
        self.fx[0] = f(CHORUS) / 100.0;
        self.fx[1] = f(DELAY) / 100.0;
        self.fx[2] = f(REVERB) / 100.0;
        self.fx[3] = f(DRIVE) / 100.0;
        self.fx_gain = (f(EFX_GAIN) / 100.0).clamp(0.0, 1.0);
    }
    fn reset(&mut self) {
        self.sh_l.reset();
        self.sh_r.reset();
        self.formant_l.reset();
        self.formant_r.reset();
        self.throat_l.reset();
        self.throat_r.reset();
        self.chorus_l.clear();
        self.chorus_r.clear();
        self.delay_l.clear();
        self.delay_r.clear();
        self.rev_l.clear();
        self.rev_r.clear();
        self.rev2_l.clear();
        self.rev2_r.clear();
    }
    #[inline]
    fn drive(x: f64, amt: f64) -> f64 {
        if amt <= 0.0 { return x; }
        let g = 1.0 + amt * 6.0;
        (x * g).tanh() / (1.0 + amt * 2.0).max(1.0)
    }
    fn process(&mut self, l: &mut [f32], r: &mut [f32]) {
        let n = l.len();
        for i in 0..n {
            let (xl, xr) = (l[i] as f64, r[i] as f64);
            self.seed = (self.seed * 1103515245.0 + 12345.0).fract();
            let jitter = (self.seed - 0.5) * 2.0 * self.humanize;
            let ratio = self.ratio_to * 2f64.powf(jitter / 12.0);
            self.sh_l.ratio_now += (ratio - self.sh_l.ratio_now) * self.smooth;
            let rl = self.sh_l.ratio_now;
            self.sh_r.ratio_now = rl;
            let mut yl = self.sh_l.process(xl, rl);
            let mut yr = self.sh_r.process(xr, rl);

            yl = self.formant_l.process(yl);
            yr = self.formant_r.process(yr);
            yl = self.throat_l.process(yl);
            yr = self.throat_r.process(yr);

            let fx = self.fx;
            if fx[0] > 0.0 {
                self.chorus_lfo += 0.6 / self.sr;
                let m = (TAU * self.chorus_lfo).sin() * 0.004 * self.sr;
                let dl = self.chorus_l.read(0.006 * self.sr + m);
                let dr = self.chorus_r.read(0.006 * self.sr - m);
                yl = yl * (1.0 - fx[0] * 0.5) + dl as f64 * fx[0] * 0.5;
                yr = yr * (1.0 - fx[0] * 0.5) + dr as f64 * fx[0] * 0.5;
            }
            self.chorus_l.push(yl as f32);
            self.chorus_r.push(yr as f32);
            if fx[1] > 0.0 {
                let d = 0.25 * self.sr;
                let dl = self.delay_l.read(d) as f64;
                let dr = self.delay_r.read(d) as f64;
                yl += dl * fx[1] * 0.6;
                yr += dr * fx[1] * 0.6;
            }
            self.delay_l.push(yl as f32);
            self.delay_r.push(yr as f32);
            if fx[2] > 0.0 {
                let a = self.rev_l.at((0.09 * self.sr) as usize) as f64;
                let b = self.rev2_l.at((0.06 * self.sr) as usize) as f64;
                let rev_l = (a + b) * 0.5;
                let c = self.rev_r.at((0.09 * self.sr) as usize) as f64;
                let d = self.rev2_r.at((0.06 * self.sr) as usize) as f64;
                let rev_r = (c + d) * 0.5;
                yl += rev_l * fx[2];
                yr += rev_r * fx[2];
            }
            self.rev_l.push(yl as f32);
            self.rev_r.push(yr as f32);
            self.rev2_l.push(yl as f32);
            self.rev2_r.push(yr as f32);
            yl = Self::drive(yl, fx[3]);
            yr = Self::drive(yr, fx[3]);

            let wet_l = yl * (0.6 + 0.4 * self.fx_gain);
            let wet_r = yr * (0.6 + 0.4 * self.fx_gain);
            l[i] = (xl * (1.0 - self.mix) + wet_l * self.mix) as f32;
            r[i] = (xr * (1.0 - self.mix) + wet_r * self.mix) as f32;
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// 显示文字

fn text(setting: usize, v: i32) -> String {
    match setting {
        RETUNE | MIX | HUMANIZE | EFX_GAIN | THROAT | CHORUS | DELAY | REVERB | DRIVE => format!("{v}%"),
        INPUT_TYPE => INPUT_NAMES[v.clamp(0, 5) as usize].to_string(),
        KEY => KEY_NAMES[v.clamp(0, 24) as usize].to_string(),
        FORMANT | AUTO_KEY | TRIGGER | AUTO_EFX => if v > 0 { "On".to_string() } else { "Off".to_string() },
        MOTION => ["Off", "Melody", "Pattern"][v.clamp(0, 2) as usize].to_string(),
        PATCH => PATCH_NAMES[v.clamp(0, 9) as usize].to_string(),
        PITCH => if v > 0 { format!("+{v} st") } else if v < 0 { format!("{v} st") } else { "0 st".to_string() },
        _ => format!("{v}"),
    }
}

fn parse(setting: usize, s: &str) -> Option<i32> {
    let t = s.trim();
    match setting {
        INPUT_TYPE => return INPUT_NAMES.iter().position(|n| n.eq_ignore_ascii_case(t)).map(|i| i as i32),
        KEY => {
            let q = t.to_ascii_lowercase();
            return KEY_NAMES.iter().position(|n| n.eq_ignore_ascii_case(t))
                .or_else(|| KEY_NAMES.iter().position(|n| q.starts_with(&n.to_ascii_lowercase())))
                .map(|i| i as i32);
        }
        FORMANT | AUTO_KEY | TRIGGER | AUTO_EFX => {
            let q = t.to_ascii_lowercase();
            return if q.starts_with("on") || q.starts_with('1') { Some(1) } else if q.starts_with("off") || q.starts_with('0') { Some(0) } else { None };
        }
        MOTION => return ["Off", "Melody", "Pattern"].iter().position(|n| n.eq_ignore_ascii_case(t)).map(|i| i as i32),
        PATCH => return PATCH_NAMES.iter().position(|n| n.eq_ignore_ascii_case(t)).map(|i| i as i32),
        _ => {}
    }
    let low = t.to_ascii_lowercase();
    let num = if let Some(n) = low.strip_suffix('%') { &t[..n.len()] } else if let Some(n) = low.strip_suffix("st") { &t[..n.len()] } else { t };
    let f: f64 = num.trim().parse().ok()?;
    if !f.is_finite() { return None; }
    let (lo, hi) = SETTINGS.get(setting)?.range;
    Some((f.round() as i32).clamp(lo, hi))
}

const PRESETS: &[(&str, &[i32])] = &[
    ("Clean Vocal", &[20, 0, 0, 0, 0, 100, 0, 0, 0, 0, 50, 0, 0, 50, 0, 0, 0, 0]),
    ("Hard Tune", &[0, 0, 0, 0, 0, 100, 0, 0, 0, 0, 50, 1, 0, 50, 0, 0, 0, 0]),
    ("Robot", &[0, 0, 0, 1, 0, 100, 0, 0, 0, 0, 50, 2, 0, 20, 0, 0, 0, 20]),
    ("Echo", &[40, 0, 0, 0, 0, 90, 0, 0, 0, 0, 60, 8, 0, 50, 0, 60, 30, 0]),
];

// ---------------------------------------------------------------------------------------------------------------
// 绘制

fn backdrop(c: &mut Canvas, panel: Rect) {
    c.fill_rect_gradient(panel, PANEL_TOP, PANEL_BOTTOM, 0.0);
    c.fill_rect(Rect::new(0.0, 46.0, panel.w, 2.0), HEAD_LINE);
    c.fill_circle(DIAL_CX, BIG_CY, 54.0, WELL_BG);
    c.stroke_circle(DIAL_CX, BIG_CY, 54.0, 2.0, WELL_LINE);
}

fn centered(c: &mut Canvas, f: Font, cx: f32, y: f32, col: Color, s: &str) {
    let w = c.text_width(f, s);
    c.text(f, (cx - w / 2.0).round(), y, col, s);
}

fn paint(c: &mut Canvas, _area: Rect, v: &[i32], _levels: Levels) {
    let get = |k: usize| v.get(k).copied().unwrap_or(0);

    c.text(TITLE, 20.0, 12.0, ACCENT, "DS AUTO-TUNE EFX");

    c.text(TINY, 20.0, BAR_Y[0], DIM, "INPUT");
    c.text(TINY, 20.0, BAR_Y[1], DIM, "KEY");
    c.text(TINY, 20.0, BAR_Y[2], DIM, "MOTION");

    centered(c, TINY, RETUNE_CX, BIG_CY + BIG_R + 14.0, INK, "RETUNE SPEED");
    centered(c, TINY, DIAL_CX, BIG_CY + 46.0 + 14.0, INK, &format!("{} st", get(PITCH)));
    centered(c, TINY, HUMANIZE_CX, BIG_CY + BIG_R + 14.0, INK, "HUMANIZE");

    c.text(GROUP, 640.0, 250.0, INK, "PATCHES");
    c.text(GROUP, 640.0, 330.0, INK, "EFFECTS");
    c.text(TINY, 640.0, 268.0, DIM, PATCH_NAMES[get(PATCH).clamp(0, 9) as usize]);

    draw_keys(c);
}

fn draw_keys(c: &mut Canvas) {
    let white = [0, 2, 4, 5, 7, 9, 11];
    let (y0, y1) = (480.0, 548.0);
    let mut x = 20.0;
    let kw = 22.0;
    for oct in 0..2 {
        for &off in white.iter() {
            let _midi = 48 + oct * 12 + off;
            c.fill_rect(Rect::new(x, y0, kw - 2.0, y1 - y0), Color::rgb(0xE0EBE9));
            x += kw;
        }
    }
    x = 20.0;
    for _oct in 0..2 {
        for &off in white.iter() {
            if off != 0 && off != 5 {
                let bw = kw * 0.6;
                let bx = x - bw / 2.0;
                c.fill_rect(Rect::new(bx, y0, bw, (y1 - y0) * 0.6), Color::rgb(0x0A1014));
            }
            x += kw;
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// 声音

struct EfxSound {
    dsp: EfxDsp,
    v: [i32; 18],
}

impl Sound for EfxSound {
    fn set(&mut self, v: &[i32]) {
        for (i, slot) in self.v.iter_mut().enumerate() {
            if let Some(x) = v.get(i) { *slot = *x; }
        }
        self.dsp.configure(&self.v);
    }
    fn set_sample_rate(&mut self, rate: u32) {
        self.dsp = EfxDsp::new(rate as f64);
        self.dsp.configure(&self.v);
    }
    fn reset(&mut self) { self.dsp.reset(); }
    fn process(&mut self, left: &mut [f32], right: &mut [f32]) { self.dsp.process(left, right); }
}

fn sound(rate: u32, v: &[i32]) -> Box<dyn Sound> {
    let mut s = EfxSound { dsp: EfxDsp::new(rate as f64), v: [0; 18] };
    s.v = std::array::from_fn(|i| SETTINGS[i].start);
    s.set(v);
    Box::new(s)
}

pub const SPEC: &Spec = &Spec {
    name: "DS Auto-Tune EFX",
    word: "AUTO-TUNE EFX",
    about: "DS Studio's real-time pitch correction and EFX",
    settings: &SETTINGS,
    version: None,
    any_version: false,
    fields: &[],
    tail: &[],
    blank: None,
    locate: None,
    size: PANEL,
    cards: &CARDS,
    controls: &CONTROLS,
    display: None,
    mark: Mark { x: 832.0, y: 552.0, anchor: 1.0, stacked: false },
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
    rings: true,
};

pub struct DsAutotuneEfxKind;

impl Kind for DsAutotuneEfxKind {
    const SPEC: &'static Spec = SPEC;
    const CLAP_ID: &'static str = "org.openstudio.ds-autotune-efx";
    const CLAP_DESCRIPTION: &'static str = "DS Studio's real-time pitch correction and effects rack";
    const CLAP_FEATURES: &'static [ClapFeature] = &[ClapFeature::AudioEffect, ClapFeature::PitchShifter, ClapFeature::Stereo];
    const VST3_CLASS_ID: [u8; 16] = *b"DSStudioATEFX000";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] = &[Vst3SubCategory::Fx];
}

pub type DsAutotuneEfx = SmallFx<DsAutotuneEfxKind>;

#[cfg(not(feature = "linked"))]
nih_export_clap!(DsAutotuneEfx);
#[cfg(not(feature = "linked"))]
nih_export_vst3!(DsAutotuneEfx);
os_plugkit::linked_clap_entry!(DsAutotuneEfx);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_setting_has_one_control_and_stays_inside() {
        assert_eq!(SPEC.controls.len(), SETTINGS.len());
        for (k, setting) in SETTINGS.iter().enumerate() {
            assert_eq!(SPEC.index(setting.id), Some(k), "{} 的顺序不对", setting.id);
            assert_eq!(SPEC.controls.iter().filter(|c| c.id() == setting.id).count(), 1, "{} 没有唯一控件", setting.id);
        }
        for c in SPEC.controls {
            if let Control::Knob { cx, cy, r, .. } = c {
                assert!(*cx - *r >= 0.0 && *cx + *r <= PANEL.0 as f32, "{cx}");
                assert!(*cy - *r >= 0.0 && *cy + *r <= PANEL.1 as f32, "{cy}");
            }
        }
    }

    #[test]
    fn value_texts_round_trip() {
        for (i, s) in SETTINGS.iter().enumerate() {
            let t = text(i, s.start);
            assert!(!t.is_empty());
            assert!(parse(i, &t).is_some(), "parse {} from {t}", s.id);
        }
        assert_eq!(text(INPUT_TYPE, 0), "Soprano");
        assert_eq!(text(PATCH, 0), "Clean Vocal");
        assert_eq!(parse(PATCH, "Robot Choir"), Some(2));
    }

    #[test]
    fn presets_are_complete_and_in_range() {
        for (name, values) in SPEC.presets {
            assert_eq!(values.len(), SETTINGS.len(), "{name} 的预设没写全");
            for (k, &v) in values.iter().enumerate() {
                let (lo, hi) = SETTINGS[k].range;
                assert!((lo..=hi).contains(&v), "{name} 的第 {k} 个值 {v} 越界");
            }
        }
    }

    #[test]
    fn dsp_stays_finite() {
        let mut d = EfxDsp::new(48000.0);
        let v = [20, 0, 0, 1, 0, 100, 0, 0, 0, 0, 50, 0, 12, 50, 40, 50, 40, 30];
        d.configure(&v);
        let n = 4800;
        let (mut l, mut r) = (vec![0.0f32; n], vec![0.0f32; n]);
        for i in 0..n {
            let s = (TAU as f32 * 220.0 * i as f32 / 48000.0).sin() * 0.5;
            l[i] = s;
            r[i] = s;
        }
        d.process(&mut l, &mut r);
        assert!(l.iter().chain(r.iter()).all(|x| x.is_finite()), "出现了 NaN / inf");
        let peak = l.iter().chain(r.iter()).fold(0.0f32, |m, x| m.max(x.abs()));
        assert!(peak < 4.0, "输出涨到了 {peak}");
    }
}
