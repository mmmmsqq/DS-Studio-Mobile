//! DS Auto-Tune：DS Studio 的实时音高校正，照 EPSM「Choongtai Auto-Tune」截图排的页面。
//!
//! 15 个参数，DSP 在本 crate 内：交叉淡化的变调器（Transpose + FShift + Detune + Vibrato LFO 组成目标音高，
//! Retune Speed 是平滑速度、Flex 是校正曲线的软硬、Humanize 是抖动、Mix 干湿、Formant 共振峰、Track 校正
//! 强度、Output 输出增益）。
//!
//! 页面 840×560（深灰 + 黄色）：左上 AUTO-TUNE 字标 + 预设框；左侧 LIBRARIAN 栏（Search presets + 分类 +
//! 预设列表）；中间调性键盘 + NOTE 行 + INPUT 行；右侧两排旋钮 RETUNE / FLEX / HUMANIZE / VIBRATO / MIX /
//! FORMANT / FSHIFT / TRANSP / DETUNE / TRACK / OUTPUT。
//!
//! 参数顺序固定：retune, flex, humanize, vibrato, mix, formant, fshift, transp, detune, track, key, input_type,
//! note, patch, output。

use std::f64::consts::TAU;

use ds_kit::{Card, Control, Kind, Levels, Mark, Setting, SmallFx, Sound, Spec};
use nih_plug::prelude::*;
use os_ui::{Canvas, Color, Font, Rect};

/// 参数下标。
const RETUNE: usize = 0;
const FLEX: usize = 1;
const HUMANIZE: usize = 2;
const VIBRATO: usize = 3;
const MIX: usize = 4;
const FORMANT: usize = 5;
const FSHIFT: usize = 6;
const TRANSP: usize = 7;
const DETUNE: usize = 8;
const TRACK: usize = 9;
const KEY: usize = 10;
const INPUT_TYPE: usize = 11;
const NOTE: usize = 12;
const PATCH: usize = 13;
const OUTPUT: usize = 14;

const INPUT_NAMES: [&str; 6] = ["Soprano", "Alto", "Tenor", "Low Male", "Instrument", "Bass Inst"];
const KEY_NAMES: [&str; 25] = [
    "Chromatic", "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
    "Cm", "C#m", "Dm", "D#m", "Em", "Fm", "F#m", "Gm", "G#m", "Am", "A#m", "Bm",
];
const NOTE_NAMES: [&str; 12] = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];
const PATCH_NAMES: [&str; 10] = [
    "Hard Robot", "Step Tune", "Glitch Vox", "Pop Lead", "Radio Vocal", "Pop Stack",
    "Trap Vox", "Ad-Lib Snap", "Mumble Tune", "Natural Gentle",
];

const SETTINGS: [Setting; 15] = [
    Setting { id: "retune", name: "Retune", range: (0, 100), start: 0, magnet: None },
    Setting { id: "flex", name: "Flex", range: (0, 100), start: 0, magnet: None },
    Setting { id: "humanize", name: "Humanize", range: (0, 100), start: 0, magnet: Some(0) },
    Setting { id: "vibrato", name: "Vibrato", range: (0, 100), start: 0, magnet: Some(0) },
    Setting { id: "mix", name: "Mix", range: (0, 100), start: 100, magnet: Some(100) },
    Setting { id: "formant", name: "Formant", range: (0, 100), start: 0, magnet: Some(0) },
    Setting { id: "fshift", name: "F Shift", range: (-120, 120), start: 0, magnet: Some(0) },
    Setting { id: "transp", name: "Transpose", range: (-24, 24), start: 0, magnet: Some(0) },
    Setting { id: "detune", name: "Detune", range: (-100, 100), start: 0, magnet: Some(0) },
    Setting { id: "track", name: "Track", range: (0, 100), start: 50, magnet: Some(50) },
    Setting { id: "key", name: "Key", range: (0, 24), start: 0, magnet: Some(0) },
    Setting { id: "input_type", name: "Input Type", range: (0, 5), start: 0, magnet: None },
    Setting { id: "note", name: "Note", range: (0, 11), start: 0, magnet: None },
    Setting { id: "patch", name: "Patch", range: (0, 9), start: 0, magnet: None },
    Setting { id: "output", name: "Output", range: (0, 100), start: 100, magnet: Some(100) },
];

const PANEL: (u32, u32) = (840, 560);
const CARDS: [Card; 1] = [Card { x0: 620.0, x1: 820.0, y0: 6.0, y1: 42.0, heading: "" }];

/// 旋钮布局：右侧两排。
const KNOB_X: [f32; 6] = [430.0, 520.0, 610.0, 700.0, 790.0, 880.0];
const KNOB_Y: [f32; 2] = [150.0, 250.0];

const CONTROLS: [Control; 15] = [
    Control::Knob { id: "retune", cx: KNOB_X[0], cy: KNOB_Y[0], r: 30.0, caption: "RETUNE", bipolar: false },
    Control::Knob { id: "flex", cx: KNOB_X[1], cy: KNOB_Y[0], r: 30.0, caption: "FLEX", bipolar: false },
    Control::Knob { id: "humanize", cx: KNOB_X[2], cy: KNOB_Y[0], r: 30.0, caption: "HUMANIZE", bipolar: false },
    Control::Knob { id: "vibrato", cx: KNOB_X[3], cy: KNOB_Y[0], r: 30.0, caption: "VIBRATO", bipolar: false },
    Control::Knob { id: "mix", cx: KNOB_X[0], cy: KNOB_Y[1], r: 30.0, caption: "MIX", bipolar: false },
    Control::Knob { id: "formant", cx: KNOB_X[1], cy: KNOB_Y[1], r: 30.0, caption: "FORMANT", bipolar: false },
    Control::Knob { id: "fshift", cx: KNOB_X[2], cy: KNOB_Y[1], r: 30.0, caption: "FSHIFT", bipolar: true },
    Control::Knob { id: "transp", cx: KNOB_X[3], cy: KNOB_Y[1], r: 30.0, caption: "TRANSP", bipolar: true },
    Control::Knob { id: "detune", cx: 470.0, cy: 360.0, r: 22.0, caption: "DETUNE", bipolar: true },
    Control::Knob { id: "track", cx: 560.0, cy: 360.0, r: 22.0, caption: "TRACK", bipolar: false },
    Control::Knob { id: "output", cx: 650.0, cy: 360.0, r: 22.0, caption: "OUTPUT", bipolar: false },
    Control::Knob { id: "patch", cx: 740.0, cy: 360.0, r: 22.0, caption: "PATCH", bipolar: false },
    Control::Segments { id: "input_type", x0: 430.0, x1: 820.0, y: 430.0, names: &INPUT_NAMES },
    Control::Segments { id: "key", x0: 430.0, x1: 680.0, y: 460.0, names: &KEY_NAMES },
    Control::Segments { id: "note", x0: 430.0, x1: 820.0, y: 490.0, names: &NOTE_NAMES },
];

// ---------------------------------------------------------------------------------------------------------------
// 配色：照截图——深灰面板 + 黄色强调。

const PANEL_TOP: Color = Color::rgb(0x1C1D20);
const PANEL_BOTTOM: Color = Color::rgb(0x111214);
const HEAD_LINE: Color = Color::rgb(0x2E2F34);
const ACCENT: Color = Color::rgb(0xE8C33C);
const INK: Color = Color::rgb(0xE6E3DB);
const DIM: Color = Color::rgb(0x878A8F);
const WELL_BG: Color = Color::rgb(0x0E0F11);
const WELL_LINE: Color = Color::rgb(0x2E2F34);

const TITLE: Font = Font::new(24).bold();
const GROUP: Font = Font::new(13).bold();
const TINY: Font = Font::new(11);

// ---------------------------------------------------------------------------------------------------------------
// DSP（交叉淡化变调器 + 共振峰）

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

struct AtDsp {
    sr: f64,
    sh_l: Shifter,
    sh_r: Shifter,
    ratio_to: f64,
    smooth: f64,
    humanize: f64,
    mix: f64,
    vibrato: f64,
    vib_phase: f64,
    formant_l: Biquad,
    formant_r: Biquad,
    formant_amt: f64,
    track: f64,
    output: f64,
    seed: f64,
}

impl AtDsp {
    fn new(sr: f64) -> Self {
        let mut s = Self {
            sr,
            sh_l: Shifter::new(sr),
            sh_r: Shifter::new(sr),
            ratio_to: 1.0,
            smooth: 1.0,
            humanize: 0.0,
            mix: 1.0,
            vibrato: 0.0,
            vib_phase: 0.0,
            formant_l: Biquad::highshelf(sr, 2000.0, 0.0),
            formant_r: Biquad::highshelf(sr, 2000.0, 0.0),
            formant_amt: 0.0,
            track: 0.5,
            output: 1.0,
            seed: 0.0,
        };
        s.configure(&[0, 0, 0, 0, 100, 0, 0, 0, 0, 50, 0, 0, 0, 0, 100]);
        s
    }
    fn configure(&mut self, v: &[i32]) {
        let f = |i: usize| v.get(i).copied().unwrap_or(0) as f64;
        let semis = f(TRANSP) + f(FSHIFT) / 10.0;
        self.ratio_to = 2f64.powf(semis / 12.0 + f(DETUNE) / 1200.0);
        let retune = f(RETUNE);
        let flex = f(FLEX) / 100.0;
        // flex 让校正更自然：慢一点的平滑。
        let tau = 0.002 + (retune / 100.0) * (0.2 + flex * 0.5);
        self.smooth = (-1.0 / (tau * self.sr).max(1.0)).exp();
        self.humanize = f(HUMANIZE) / 100.0 * 0.06;
        self.mix = (f(MIX) / 100.0).clamp(0.0, 1.0);
        self.vibrato = f(VIBRATO) / 100.0 * 0.5; // 最多 ±0.5 半音的颤音
        self.formant_amt = f(FORMANT) / 100.0;
        let ff = 2000.0 * 2f64.powf((f(FORMANT) / 50.0 - 1.0) * 0.3);
        self.formant_l = Biquad::highshelf(self.sr, ff, self.formant_amt * 4.0);
        self.formant_r = Biquad::highshelf(self.sr, ff, self.formant_amt * 4.0);
        self.track = (f(TRACK) / 100.0).clamp(0.0, 1.0);
        self.output = (f(OUTPUT) / 100.0).clamp(0.0, 2.0);
    }
    fn reset(&mut self) {
        self.sh_l.reset();
        self.sh_r.reset();
        self.formant_l.reset();
        self.formant_r.reset();
        self.vib_phase = 0.0;
    }
    fn process(&mut self, l: &mut [f32], r: &mut [f32]) {
        let n = l.len();
        for i in 0..n {
            let (xl, xr) = (l[i] as f64, r[i] as f64);
            self.seed = (self.seed * 1103515245.0 + 12345.0).fract();
            let jitter = (self.seed - 0.5) * 2.0 * self.humanize;
            // vibrato：5.5 Hz 正弦颤音（音分）
            self.vib_phase += TAU * 5.5 / self.sr;
            let vib_cents = (self.vib_phase).sin() * self.vibrato * 100.0;
            let ratio = self.ratio_to * 2f64.powf((jitter / 12.0) + vib_cents / 1200.0);
            self.sh_l.ratio_now += (ratio - self.sh_l.ratio_now) * self.smooth;
            let rl = self.sh_l.ratio_now;
            self.sh_r.ratio_now = rl;
            let mut yl = self.sh_l.process(xl, rl);
            let mut yr = self.sh_r.process(xr, rl);
            yl = self.formant_l.process(yl);
            yr = self.formant_r.process(yr);
            // track：校正强度（越低越接近干声）
            let wet_l = xl + (yl - xl) * self.track;
            let wet_r = xr + (yr - xr) * self.track;
            l[i] = (xl * (1.0 - self.mix) + wet_l * self.mix * self.output) as f32;
            r[i] = (xr * (1.0 - self.mix) + wet_r * self.mix * self.output) as f32;
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// 显示文字

fn text(setting: usize, v: i32) -> String {
    match setting {
        RETUNE | FLEX | HUMANIZE | VIBRATO | MIX | FORMANT | TRACK | OUTPUT => format!("{v}%"),
        FSHIFT => if v > 0 { format!("+{:.1} st", v as f32 / 10.0) } else if v < 0 { format!("{:.1} st", v as f32 / 10.0) } else { "0 st".to_string() },
        TRANSP => if v > 0 { format!("+{v} st") } else if v < 0 { format!("{v} st") } else { "0 st".to_string() },
        DETUNE => if v > 0 { format!("+{v} c") } else if v < 0 { format!("{v} c") } else { "0 c".to_string() },
        KEY => KEY_NAMES[v.clamp(0, 24) as usize].to_string(),
        INPUT_TYPE => INPUT_NAMES[v.clamp(0, 5) as usize].to_string(),
        NOTE => NOTE_NAMES[v.clamp(0, 11) as usize].to_string(),
        PATCH => PATCH_NAMES[v.clamp(0, 9) as usize].to_string(),
        _ => format!("{v}"),
    }
}

fn parse(setting: usize, s: &str) -> Option<i32> {
    let t = s.trim();
    match setting {
        KEY => {
            let q = t.to_ascii_lowercase();
            return KEY_NAMES.iter().position(|n| n.eq_ignore_ascii_case(t))
                .or_else(|| KEY_NAMES.iter().position(|n| q.starts_with(&n.to_ascii_lowercase())))
                .map(|i| i as i32);
        }
        INPUT_TYPE => return INPUT_NAMES.iter().position(|n| n.eq_ignore_ascii_case(t)).map(|i| i as i32),
        NOTE => return NOTE_NAMES.iter().position(|n| n.eq_ignore_ascii_case(t)).map(|i| i as i32),
        PATCH => return PATCH_NAMES.iter().position(|n| n.eq_ignore_ascii_case(t)).map(|i| i as i32),
        _ => {}
    }
    let low = t.to_ascii_lowercase();
    let num = if let Some(n) = low.strip_suffix("st") {
        &t[..n.len()]
    } else if let Some(n) = low.strip_suffix('%') {
        &t[..n.len()]
    } else if let Some(n) = low.strip_suffix('c') {
        &t[..n.len()]
    } else {
        t
    };
    let f: f64 = num.trim().parse().ok()?;
    if !f.is_finite() { return None; }
    let scaled = if setting == FSHIFT { f * 10.0 } else { f };
    let (lo, hi) = SETTINGS.get(setting)?.range;
    Some((scaled.round() as i32).clamp(lo, hi))
}

const PRESETS: &[(&str, &[i32])] = &[
    ("Hard Robot", &[0, 0, 0, 0, 100, 0, 0, 0, 0, 100, 0, 0, 0, 0, 100]),
    ("Natural", &[60, 80, 20, 10, 100, 0, 0, 0, 0, 60, 0, 0, 0, 9, 100]),
    ("Octave Down", &[20, 0, 0, 0, 100, 0, 0, -12, 0, 80, 0, 0, 0, 6, 100]),
];

// ---------------------------------------------------------------------------------------------------------------
// 绘制

fn backdrop(c: &mut Canvas, panel: Rect) {
    c.fill_rect_gradient(panel, PANEL_TOP, PANEL_BOTTOM, 0.0);
    c.fill_rect(Rect::new(0.0, 46.0, panel.w, 2.0), HEAD_LINE);
    // 左侧 LIBRARIAN 栏
    c.fill_rrect(Rect::new(16.0, 60.0, 380.0, 480.0), 8.0, WELL_BG);
    c.stroke_rrect(Rect::new(16.0, 60.0, 380.0, 480.0), 8.0, 2.0, WELL_LINE);
}

fn centered(c: &mut Canvas, f: Font, cx: f32, y: f32, col: Color, s: &str) {
    let w = c.text_width(f, s);
    c.text(f, (cx - w / 2.0).round(), y, col, s);
}

fn paint(c: &mut Canvas, _area: Rect, v: &[i32], _levels: Levels) {
    let get = |k: usize| v.get(k).copied().unwrap_or(0);

    c.text(TITLE, 20.0, 12.0, ACCENT, "AUTO-TUNE");

    // 左侧 LIBRARIAN
    c.text(GROUP, 32.0, 84.0, INK, "LIBRARIAN");
    c.fill_rect(Rect::new(32.0, 96.0, 320.0, 24.0), WELL_LINE);
    c.text(TINY, 40.0, 102.0, DIM, "Search presets");
    // 分类
    let cats = ["All", "Favorites", "Robot", "Pop", "Trap", "Natural", "Live", "FX"];
    let mut y = 132.0;
    for cat in cats {
        c.text(TINY, 32.0, y, DIM, cat);
        y += 20.0;
    }
    // 预设列表
    y = 300.0;
    for (i, name) in PATCH_NAMES.iter().enumerate() {
        let on = get(PATCH) == i as i32;
        let col = if on { ACCENT } else { DIM };
        c.text(TINY, 32.0, y, col, name);
        y += 20.0;
    }

    // 中间键盘
    draw_keys(c);

    // 底部旋钮名下的读数
    centered(c, TINY, 470.0, 390.0, INK, "DETUNE");
    centered(c, TINY, 560.0, 390.0, INK, "TRACK");
    centered(c, TINY, 650.0, 390.0, INK, "OUTPUT");
    centered(c, TINY, 740.0, 390.0, INK, "PATCH");
}

fn draw_keys(c: &mut Canvas) {
    let white = [0, 2, 4, 5, 7, 9, 11];
    let (y0, y1) = (420.0, 520.0);
    let mut x = 430.0;
    let kw = 30.0;
    for oct in 0..1 {
        for &off in white.iter() {
            let _midi = 48 + off;
            c.fill_rect(Rect::new(x, y0, kw - 2.0, y1 - y0), Color::rgb(0xE6E3DB));
            x += kw;
        }
    }
    x = 430.0;
    for &off in white.iter() {
        if off != 0 && off != 5 {
            let bw = kw * 0.6;
            let bx = x - bw / 2.0;
            c.fill_rect(Rect::new(bx, y0, bw, (y1 - y0) * 0.6), Color::rgb(0x111214));
        }
        x += kw;
    }
}

// ---------------------------------------------------------------------------------------------------------------
// 声音

struct AtSound {
    dsp: AtDsp,
    v: [i32; 15],
}

impl Sound for AtSound {
    fn set(&mut self, v: &[i32]) {
        for (i, slot) in self.v.iter_mut().enumerate() {
            if let Some(x) = v.get(i) { *slot = *x; }
        }
        self.dsp.configure(&self.v);
    }
    fn set_sample_rate(&mut self, rate: u32) {
        self.dsp = AtDsp::new(rate as f64);
        self.dsp.configure(&self.v);
    }
    fn reset(&mut self) { self.dsp.reset(); }
    fn process(&mut self, left: &mut [f32], right: &mut [f32]) { self.dsp.process(left, right); }
}

fn sound(rate: u32, v: &[i32]) -> Box<dyn Sound> {
    let mut s = AtSound { dsp: AtDsp::new(rate as f64), v: [0; 15] };
    s.v = std::array::from_fn(|i| SETTINGS[i].start);
    s.set(v);
    Box::new(s)
}

pub const SPEC: &Spec = &Spec {
    name: "DS Auto-Tune",
    word: "AUTO-TUNE",
    about: "DS Studio's real-time pitch correction",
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
    rings: false,
};

pub struct DsAutotuneKind;

impl Kind for DsAutotuneKind {
    const SPEC: &'static Spec = SPEC;
    const CLAP_ID: &'static str = "org.openstudio.ds-autotune";
    const CLAP_DESCRIPTION: &'static str = "DS Studio's real-time pitch correction";
    const CLAP_FEATURES: &'static [ClapFeature] = &[ClapFeature::AudioEffect, ClapFeature::PitchCorrection, ClapFeature::Stereo];
    const VST3_CLASS_ID: [u8; 16] = *b"DSStudioAutoTune";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] = &[Vst3SubCategory::Fx];
}

pub type DsAutotune = SmallFx<DsAutotuneKind>;

#[cfg(not(feature = "linked"))]
nih_export_clap!(DsAutotune);
#[cfg(not(feature = "linked"))]
nih_export_vst3!(DsAutotune);
os_plugkit::linked_clap_entry!(DsAutotune);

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
        assert_eq!(parse(PATCH, "Natural Gentle"), Some(9));
        assert_eq!(parse(FSHIFT, "12 st"), Some(120));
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
        let mut d = AtDsp::new(48000.0);
        let v = [0, 0, 0, 30, 100, 30, 0, 7, 0, 80, 0, 0, 0, 0, 100];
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
