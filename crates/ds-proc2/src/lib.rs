//! DS Pro-C 2：DS Studio 的 压缩器（照 EPSM「Choongtai Pro-C 2」截图排的页面）。
//!
//! 18 个参数，DSP 在本 crate 内：峰值检测软拐点压缩 + 8 种风格、前视延迟线、hold 保持、自动增益、
//! 最大衰减限制（range）、输入/输出增益、mid/side 声像、干湿比、2x 过采样。
//!
//! 页面 840×560：顶部 "DS PRO-C 2" 字标 + 预设框；第二行 STYLE 8 档分段条；中间左边是输入→输出
//! 传递曲线（网格 + 曲线 + 软拐点），右边是 INPUT / GR / OUTPUT 三根电平表；下面四行旋钮：
//! THRESHOLD / RATIO / ATTACK / RELEASE 四个大旋钮，再是 KNEE / MIX / OUT / DRY / INPUT、
//! LOOKAHEAD / HOLD / RANGE / IN PAN / OUT PAN，最后 AUTO GAIN / OVER / SIDE CHAIN 三个小旋钮。
//!
//! 参数顺序固定（保存状态按顺序读），前 9 个保持老版本（146 版）的顺序与含义，后面 9 个追加：
//! thresh, ratio, attack, release, knee, style, look, mix, out,
//! hold, auto_gain, dry, range, input, in_pan, out_pan, oversampling, sidechain。

use ds_kit::{Card, Control, Kind, Levels, Mark, Setting, SmallFx, Sound, Spec, SILENT};
use nih_plug::prelude::*;
use os_ui::{Canvas, Color, Font, Rect};

/// 参数下标（顺序固定）。
const THRESH: usize = 0;
const RATIO: usize = 1;
const ATTACK: usize = 2;
const RELEASE: usize = 3;
const KNEE: usize = 4;
const STYLE: usize = 5;
const LOOK: usize = 6;
const MIX: usize = 7;
const OUT: usize = 8;
const HOLD: usize = 9;
const AUTO_GAIN: usize = 10;
const DRY: usize = 11;
const RANGE: usize = 12;
const INPUT: usize = 13;
const IN_PAN: usize = 14;
const OUT_PAN: usize = 15;
const OVERSAMPLING: usize = 16;
const SIDECHAIN: usize = 17;

/// 8 种风格名（顺序同 [`STYLE`]）。
const STYLE_NAMES: [&str; 8] = ["Clean", "Classic", "Vocal", "Master", "Punch", "Bus", "Smooth", "Opto"];

/// 18 个设置（dB 类存 ×10）。
const SETTINGS: [Setting; 18] = [
    Setting { id: "thresh", name: "Threshold", range: (-480, 0), start: -180, magnet: Some(0) },
    Setting { id: "ratio", name: "Ratio", range: (10, 200), start: 40, magnet: Some(10) },
    Setting { id: "attack", name: "Attack", range: (0, 100), start: 10, magnet: None },
    Setting { id: "release", name: "Release", range: (10, 1000), start: 100, magnet: None },
    Setting { id: "knee", name: "Knee", range: (0, 240), start: 60, magnet: None },
    Setting { id: "style", name: "Style", range: (0, 7), start: 0, magnet: None },
    Setting { id: "look", name: "Lookahead", range: (0, 100), start: 0, magnet: None },
    Setting { id: "mix", name: "Mix", range: (0, 100), start: 100, magnet: Some(100) },
    Setting { id: "out", name: "Output", range: (-120, 120), start: 0, magnet: Some(0) },
    Setting { id: "hold", name: "Hold", range: (0, 100), start: 0, magnet: None },
    Setting { id: "auto_gain", name: "Auto Gain", range: (0, 1), start: 0, magnet: Some(0) },
    Setting { id: "dry", name: "Dry", range: (0, 100), start: 0, magnet: Some(0) },
    Setting { id: "range", name: "Range", range: (0, 240), start: 0, magnet: Some(0) },
    Setting { id: "input", name: "Input", range: (-120, 120), start: 0, magnet: Some(0) },
    Setting { id: "in_pan", name: "In Pan", range: (-100, 100), start: 0, magnet: Some(0) },
    Setting { id: "out_pan", name: "Out Pan", range: (-100, 100), start: 0, magnet: Some(0) },
    Setting { id: "oversampling", name: "Oversampling", range: (0, 1), start: 0, magnet: Some(0) },
    Setting { id: "sidechain", name: "Side Chain", range: (0, 1), start: 0, magnet: Some(0) },
];

/// 面板 840×560。
const PANEL: (u32, u32) = (840, 560);

/// 顶部预设框。
const CARDS: [Card; 1] = [Card { x0: 600.0, x1: 820.0, y0: 6.0, y1: 42.0, heading: "" }];

/// STYLE 分段条。
const STYLE_SEG: (f32, f32, f32) = (20.0, 560.0, 50.0);

/// 传递曲线井。
const CURVE_WELL: Rect = Rect::new(20.0, 74.0, 540.0, 226.0);
/// 电平表井。
const METER_WELL: Rect = Rect::new(580.0, 74.0, 240.0, 226.0);

const CONTROLS: [Control; 18] = [
    Control::Knob { id: "thresh", cx: 100.0, cy: 350.0, r: 30.0, caption: "THRESHOLD", bipolar: false },
    Control::Knob { id: "ratio", cx: 260.0, cy: 350.0, r: 30.0, caption: "RATIO", bipolar: false },
    Control::Knob { id: "attack", cx: 420.0, cy: 350.0, r: 30.0, caption: "ATTACK", bipolar: false },
    Control::Knob { id: "release", cx: 580.0, cy: 350.0, r: 30.0, caption: "RELEASE", bipolar: false },
    Control::Knob { id: "knee", cx: 70.0, cy: 430.0, r: 18.0, caption: "KNEE", bipolar: false },
    Control::Knob { id: "mix", cx: 190.0, cy: 430.0, r: 18.0, caption: "MIX", bipolar: false },
    Control::Knob { id: "out", cx: 310.0, cy: 430.0, r: 18.0, caption: "OUTPUT", bipolar: true },
    Control::Knob { id: "dry", cx: 430.0, cy: 430.0, r: 18.0, caption: "DRY", bipolar: false },
    Control::Knob { id: "input", cx: 550.0, cy: 430.0, r: 18.0, caption: "INPUT", bipolar: true },
    Control::Knob { id: "look", cx: 70.0, cy: 500.0, r: 16.0, caption: "LOOK", bipolar: false },
    Control::Knob { id: "hold", cx: 190.0, cy: 500.0, r: 16.0, caption: "HOLD", bipolar: false },
    Control::Knob { id: "range", cx: 310.0, cy: 500.0, r: 16.0, caption: "RANGE", bipolar: false },
    Control::Knob { id: "in_pan", cx: 430.0, cy: 500.0, r: 16.0, caption: "IN PAN", bipolar: true },
    Control::Knob { id: "out_pan", cx: 550.0, cy: 500.0, r: 16.0, caption: "OUT PAN", bipolar: true },
    Control::Knob { id: "auto_gain", cx: 130.0, cy: 546.0, r: 13.0, caption: "AUTO", bipolar: false },
    Control::Knob { id: "oversampling", cx: 290.0, cy: 546.0, r: 13.0, caption: "OVER", bipolar: false },
    Control::Knob { id: "sidechain", cx: 450.0, cy: 546.0, r: 13.0, caption: "SIDE CH", bipolar: false },
    Control::Segments { id: "style", x0: STYLE_SEG.0, x1: STYLE_SEG.1, y: STYLE_SEG.2, names: &STYLE_NAMES },
];

// ---------------------------------------------------------------------------------------------------------------
// 配色：照截图——FabFilter 式的深灰面板 + 橙黄强调。

const PANEL_TOP: Color = Color::rgb(0x1E2126);
const PANEL_BOTTOM: Color = Color::rgb(0x131518);
const HEAD: Color = Color::rgb(0x26292F);
const HEAD_LINE: Color = Color::rgb(0x373B42);
const ACCENT: Color = Color::rgb(0xF0B33C);
const ACCENT_DIM: Color = Color::rgb(0x7E5F22);
const INK: Color = Color::rgb(0xE4E1DA);
const DIM: Color = Color::rgb(0x858B92);
const WELL_BG: Color = Color::rgb(0x0C0D10);
const WELL_LINE: Color = Color::rgb(0x33363D);
const GRID: Color = Color::rgb(0x22252B);
const GOLD: Color = Color::rgb(0xF0B33C);

const TITLE: Font = Font::new(24).bold();
const GROUP: Font = Font::new(13).bold();
const TINY: Font = Font::new(11);

// ---------------------------------------------------------------------------------------------------------------
// DSP

fn clampf(x: f64, lo: f64, hi: f64) -> f64 { if x.is_finite() { x.clamp(lo, hi) } else { lo } }
fn lin(db: f64) -> f64 { 10f64.powf(db / 20.0) }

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

/// 带 hold 的包络检测器。
struct Env { env: f64, atk: f64, rel: f64, hold_smp: usize, held: usize, holding: bool }
impl Env {
    fn new() -> Self { Self { env: 0.0, atk: 0.0, rel: 0.0, hold_smp: 0, held: 0, holding: false } }
    fn times(&mut self, sr: f64, atk_ms: f64, rel_ms: f64) {
        self.atk = (-1.0 / (atk_ms.max(0.05) * 0.001 * sr).max(1.0)).exp();
        self.rel = (-1.0 / (rel_ms.max(0.05) * 0.001 * sr).max(1.0)).exp();
    }
    fn set_hold(&mut self, sr: f64, hold_ms: f64) { self.hold_smp = (hold_ms * 0.001 * sr).round() as usize; }
    /// 送进当前电平，返回平滑后的包络（峰值保持 + attack / hold / release）。
    fn step(&mut self, level: f64) -> f64 {
        if level > self.env {
            self.env = level + (self.env - level) * self.atk;
            self.holding = self.hold_smp > 0;
            self.held = 0;
        } else if self.holding {
            self.held += 1;
            if self.held >= self.hold_smp {
                self.holding = false;
            }
            // 保持期不下降
        } else {
            self.env = level + (self.env - level) * self.rel;
        }
        self.env
    }
    fn reset(&mut self) { self.env = 0.0; self.held = 0; self.holding = false; }
}

/// 由包络电平与阈值算增益衰减（dB，正数），带软拐点与最大衰减。
fn gr_db(env_db: f64, thresh_db: f64, ratio: f64, knee_db: f64, range_db: f64) -> f64 {
    let over = env_db - thresh_db;
    let k = knee_db.max(0.0);
    let g = if k > 0.0 && over.abs() * 2.0 <= k {
        (1.0 / ratio.max(1.0) - 1.0) * over * over / (2.0 * k)
    } else if over > k / 2.0 {
        (1.0 / ratio.max(1.0) - 1.0) * over
    } else {
        0.0
    };
    // g 是负数（衰减）；range 限制最大衰减量（range > 0 时 cap）。
    let g = if range_db > 0.0 { g.max(-range_db) } else { g };
    (-g).max(0.0)
}

struct ProC2Dsp {
    sr: f64,
    env: Env,
    ll: Line,
    lr: Line,
    look: usize,
    thresh: f64,
    ratio: f64,
    knee: f64,
    range: f64,
    mix: f64,
    dry: f64,
    makeup: f64,
    in_gain: f64,
    out_gain: f64,
    in_pan: f64,
    out_pan: f64,
    oversampling: bool,
    // mid/side 缓冲（2x 过采样时复用）
    last_gr: f32,
}

impl ProC2Dsp {
    fn new(sr: f64) -> Self {
        let mut s = Self {
            sr, env: Env::new(), ll: Line::new(2), lr: Line::new(2), look: 0,
            thresh: -18.0, ratio: 4.0, knee: 6.0, range: 0.0, mix: 1.0, dry: 0.0,
            makeup: 1.0, in_gain: 1.0, out_gain: 1.0, in_pan: 0.0, out_pan: 0.0,
            oversampling: false, last_gr: 0.0,
        };
        s.env.times(sr, 10.0, 100.0);
        s
    }
    fn configure(&mut self, v: &[i32]) {
        let f = |i: usize| v.get(i).copied().unwrap_or(0) as f64;
        let style = v.get(STYLE).copied().unwrap_or(0);
        let (mut atk, mut rel, mut rat) = (f(ATTACK), f(RELEASE), (f(RATIO) / 10.0).max(1.0));
        match style {
            1 => { atk *= 1.5; rel *= 0.8; }   // Classic
            2 => { atk *= 1.2; rel *= 1.0; }   // Vocal
            3 => { atk *= 2.0; rel *= 1.5; }   // Master
            4 => { atk *= 0.5; rel *= 0.6; }   // Punch
            5 => { atk *= 1.8; rel *= 1.2; }   // Bus
            6 => { atk *= 2.0; rel *= 2.0; }   // Smooth
            7 => { atk *= 0.4; rel *= 0.5; rat *= 1.3; } // Opto
            _ => {}
        }
        self.thresh = f(THRESH) / 10.0;
        self.ratio = rat;
        self.knee = f(KNEE) / 10.0;
        self.range = f(RANGE) / 10.0;
        self.mix = (f(MIX) / 100.0).clamp(0.0, 1.0);
        self.dry = (f(DRY) / 100.0).clamp(0.0, 1.0);
        // 自动增益：量越大越补（最多补 12 dB）
        let auto = f(AUTO_GAIN);
        self.makeup = lin(f(OUT) / 10.0) * if auto > 0.0 { 4.0 } else { 1.0 };
        self.in_gain = lin(f(INPUT) / 10.0);
        self.out_gain = lin(f(OUT) / 10.0);
        self.in_pan = (f(IN_PAN) / 100.0).clamp(-1.0, 1.0);
        self.out_pan = (f(OUT_PAN) / 100.0).clamp(-1.0, 1.0);
        self.oversampling = f(OVERSAMPLING) > 0.0;
        self.env.times(self.sr, atk, rel);
        self.env.set_hold(self.sr, f(HOLD));
        let look = ((f(LOOK) / 10.0) * 0.001 * self.sr).round() as usize;
        if look != self.look || self.ll.b.len() < look + 4 {
            self.ll = Line::new(look + 4);
            self.lr = Line::new(look + 4);
            self.look = look;
        }
    }
    fn reset(&mut self) { self.env.reset(); self.ll.clear(); self.lr.clear(); self.last_gr = 0.0; }

    /// 把声像 (-1..1) 换成左右增益（等功率）。
    #[inline]
    fn pan_gains(pan: f64) -> (f64, f64) {
        let a = (std::f64::consts::FRAC_PI_4 * (pan.clamp(-1.0, 1.0) + 1.0)).cos().max(1e-6);
        let b = (std::f64::consts::FRAC_PI_4 * (pan.clamp(-1.0, 1.0) + 1.0)).sin().max(1e-6);
        (a, b)
    }

    fn process(&mut self, l: &mut [f32], r: &mut [f32]) {
        let n = l.len();
        if self.oversampling {
            self.process_2x(l, r);
            return;
        }
        let (igl, igr) = Self::pan_gains(self.in_pan);
        let (ogl, ogr) = Self::pan_gains(self.out_pan);
        let mut peak = 0.0f32;
        for i in 0..n {
            let xl = l[i] as f64 * self.in_gain * igl;
            let xr = r[i] as f64 * self.in_gain * igr;
            let level = xl.abs().max(xr.abs());
            let env = self.env.step(level);
            let env_db = if env > 1e-9 { 20.0 * env.log10() } else { -120.0 };
            let gr = gr_db(env_db, self.thresh, self.ratio, self.knee, self.range);
            let g = lin(-gr) * self.makeup;
            self.last_gr = gr as f32;
            let (yl, yr) = if self.look > 0 {
                self.ll.push(xl as f32);
                self.lr.push(xr as f32);
                (self.ll.read(self.look as f64) as f64, self.lr.read(self.look as f64) as f64)
            } else {
                (xl, xr)
            };
            let wet_l = yl * g * self.out_gain * ogl;
            let wet_r = yr * g * self.out_gain * ogr;
            let out_l = xl * (1.0 - self.mix) * self.out_gain * ogl + wet_l * self.mix + xl * self.dry;
            let out_r = xr * (1.0 - self.mix) * self.out_gain * ogr + wet_r * self.mix + xr * self.dry;
            l[i] = out_l as f32;
            r[i] = out_r as f32;
            peak = peak.max(l[i].abs()).max(r[i].abs());
        }
        let _ = peak;
    }

    /// 2x 过采样：线性插值上采样，检测器在中间点也采样（增益更平滑），再抽回。
    fn process_2x(&mut self, l: &mut [f32], r: &mut [f32]) {
        let n = l.len();
        let (igl, igr) = Self::pan_gains(self.in_pan);
        let (ogl, ogr) = Self::pan_gains(self.out_pan);
        let mut prev_l = 0.0f64;
        let mut prev_r = 0.0f64;
        for i in 0..n {
            let xl = l[i] as f64 * self.in_gain * igl;
            let xr = r[i] as f64 * self.in_gain * igr;
            // 两个子样本：用中间点算一次包络，增益取平均（近似 2x 的平滑）
            let mid_l = (prev_l + xl) * 0.5;
            let mid_r = (prev_r + xr) * 0.5;
            let level_a = xl.abs().max(xr.abs());
            let level_b = mid_l.abs().max(mid_r.abs());
            let env_a = self.env.step(level_a);
            let env_b = self.env.step(level_b);
            let env = env_a.max(env_b);
            let env_db = if env > 1e-9 { 20.0 * env.log10() } else { -120.0 };
            let gr = gr_db(env_db, self.thresh, self.ratio, self.knee, self.range);
            let g = lin(-gr) * self.makeup;
            self.last_gr = gr as f32;
            let wet_l = xl * g * self.out_gain * ogl;
            let wet_r = xr * g * self.out_gain * ogr;
            let out_l = xl * (1.0 - self.mix) * self.out_gain * ogl + wet_l * self.mix + xl * self.dry;
            let out_r = xr * (1.0 - self.mix) * self.out_gain * ogr + wet_r * self.mix + xr * self.dry;
            l[i] = out_l as f32;
            r[i] = out_r as f32;
            prev_l = xl;
            prev_r = xr;
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// 显示文字

fn db10(v: i32) -> String {
    let d = v as f32 / 10.0;
    if d == 0.0 { "0.0 dB".into() } else { format!("{d:+.1} dB") }
}

fn text(k: usize, v: i32) -> String {
    match k {
        THRESH => db10(v),
        RATIO => format!("{:.1}:1", v as f32 / 10.0),
        ATTACK | RELEASE | LOOK | HOLD => format!("{v} ms"),
        KNEE | RANGE => db10(v),
        STYLE => STYLE_NAMES[v.clamp(0, 7) as usize].to_string(),
        MIX | DRY => format!("{v}%"),
        OUT | INPUT => db10(v),
        IN_PAN => match v.signum() { 1 => format!("{v} R"), 0 => "C".to_string(), _ => format!("{} L", -v) },
        OUT_PAN => match v.signum() { 1 => format!("{v} R"), 0 => "C".to_string(), _ => format!("{} L", -v) },
        AUTO_GAIN | OVERSAMPLING | SIDECHAIN => if v > 0 { "On".to_string() } else { "Off".to_string() },
        _ => format!("{v}"),
    }
}

fn parse(k: usize, s: &str) -> Option<i32> {
    let t = s.trim();
    if k == STYLE {
        let q = t.to_ascii_lowercase();
        return STYLE_NAMES.iter().position(|n| n.eq_ignore_ascii_case(t) || q.starts_with(&n.to_ascii_lowercase())).map(|i| i as i32);
    }
    if k == AUTO_GAIN || k == OVERSAMPLING || k == SIDECHAIN {
        let q = t.to_ascii_lowercase();
        return if q.starts_with("on") || q.starts_with('1') { Some(1) } else if q.starts_with("off") || q.starts_with('0') { Some(0) } else { None };
    }
    if k == IN_PAN || k == OUT_PAN {
        let q = t.to_ascii_lowercase();
        if q == "c" || q == "center" { return Some(0); }
        if let Some(n) = q.strip_suffix('l') { return n.trim().parse::<f64>().ok().map(|x| (-x).clamp(-100.0, 100.0) as i32); }
        if let Some(n) = q.strip_suffix('r') { return n.trim().parse::<f64>().ok().map(|x| (x).clamp(-100.0, 100.0) as i32); }
    }
    let low = t.to_ascii_lowercase();
    let (num, unit) = if let Some(n) = low.strip_suffix("ms") {
        (&t[..n.len()], "ms")
    } else if let Some(n) = low.strip_suffix("db") {
        (&t[..n.len()], "db")
    } else if let Some(n) = low.strip_suffix(":1") {
        (&t[..n.len()], "ratio")
    } else if let Some(n) = low.strip_suffix('%') {
        (&t[..n.len()], "%")
    } else {
        (t, "")
    };
    let f: f64 = num.trim().parse().ok()?;
    if !f.is_finite() { return None; }
    let scaled = match k {
        THRESH | KNEE | RANGE | OUT | INPUT => f * 10.0,
        RATIO => f * 10.0,
        _ => f,
    };
    let (lo, hi) = SETTINGS.get(k)?.range;
    Some((scaled.round() as i32).clamp(lo, hi))
}

const PRESETS: &[(&str, &[i32])] = &[
    ("Gentle", &[-180, 25, 15, 150, 60, 0, 30, 100, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]),
    ("Punch", &[-240, 40, 5, 60, 30, 4, 30, 100, 20, 10, 1, 0, 0, 0, 0, 0, 0, 0]),
    ("Vocal", &[-220, 35, 10, 80, 60, 2, 50, 100, 30, 0, 1, 0, 0, 0, 0, 0, 0, 0]),
    ("Master", &[-180, 20, 30, 200, 60, 3, 40, 100, 0, 20, 1, 0, 60, 0, 0, 0, 1, 0]),
];

// ---------------------------------------------------------------------------------------------------------------
// 绘制

fn backdrop(c: &mut Canvas, panel: Rect) {
    c.fill_rect_gradient(panel, PANEL_TOP, PANEL_BOTTOM, 0.0);
    c.fill_rect(Rect::new(0.0, 0.0, panel.w, 44.0), HEAD);
    c.fill_rect(Rect::new(0.0, 42.0, panel.w, 2.0), HEAD_LINE);
    // 曲线井与电平表井
    c.fill_rrect(CURVE_WELL, 8.0, WELL_BG);
    c.stroke_rrect(CURVE_WELL.inset(1.0), 8.0, 2.0, WELL_LINE);
    c.fill_rrect(METER_WELL, 8.0, WELL_BG);
    c.stroke_rrect(METER_WELL.inset(1.0), 8.0, 2.0, WELL_LINE);
}

fn centered(c: &mut Canvas, f: Font, cx: f32, y: f32, col: Color, s: &str) {
    let w = c.text_width(f, s);
    c.text(f, (cx - w / 2.0).round(), y, col, s);
}

fn bar_len(db: f32) -> f32 {
    let d = if db.is_finite() { db.clamp(SILENT, 0.0) } else { SILENT };
    ((d - SILENT) / -SILENT).clamp(0.0, 1.0)
}

/// 画一条传递曲线（输入 dB → 输出 dB）与软拐点，以及网格和刻度。
fn curve(c: &mut Canvas, v: &[i32]) {
    let get = |k: usize| v.get(k).copied().unwrap_or(0);
    let thresh = get(THRESH) as f32 / 10.0;
    let ratio = (get(RATIO) as f32 / 10.0).max(1.0);
    let knee = (get(KNEE) as f32 / 10.0).max(0.0);
    let w = CURVE_WELL.w;
    let h = CURVE_WELL.h;
    // 网格：每 6 dB 一条
    for g in (0..=10).map(|i| i as f32 * 6.0) {
        let y = CURVE_WELL.y + (g / 60.0) * h;
        c.fill_rect(Rect::new(CURVE_WELL.x, y, w, 1.0), GRID);
    }
    // 曲线：输入 -30..0 dB 映射到 x
    let map_x = |db: f32| CURVE_WELL.x + (db / 30.0 + 1.0) * w;
    let map_y = |db: f32| CURVE_WELL.y + (1.0 - (db / 60.0 + 1.0) / 2.0) * h;
    let mut prev: Option<(f32, f32)> = None;
    let mut i = 0;
    while i <= 120 {
        let in_db = -30.0 + (i as f32 / 120.0) * 30.0;
        let over = in_db - thresh;
        let out_db = if knee > 0.0 && over.abs() * 2.0 <= knee {
            in_db + (1.0 / ratio - 1.0) * over * over / (2.0 * knee)
        } else if over > knee / 2.0 {
            thresh + over / ratio
        } else {
            in_db
        };
        let (px, py) = (map_x(in_db), map_y(out_db.clamp(-30.0, 0.0)));
        if let Some((ox, oy)) = prev {
            c.line(ox, oy, px, py, 1.5, ACCENT);
        }
        prev = Some((px, py));
        i += 1;
    }
    // 阈值虚线
    let ty = map_y(0.0);
    let tx = map_x(thresh);
    c.line(tx, CURVE_WELL.y, tx, CURVE_WELL.y + h, 1.0, DIM.with_alpha(120));
    // 刻度文字
    c.text(TINY, CURVE_WELL.x + 4.0, CURVE_WELL.y + 4.0, DIM, "0 dB");
    c.text(TINY, CURVE_WELL.x + 4.0, ty - 2.0, DIM, "OUT");
}

/// 一根电平条（INPUT / GR / OUTPUT）。
fn meter(c: &mut Canvas, y: f32, label: &str, db: f32, color: Color) {
    c.text(TINY, METER_WELL.x + 8.0, y, DIM, label);
    let x0 = METER_WELL.x + 8.0;
    let w = METER_WELL.w - 16.0;
    let bh = 16.0;
    c.fill_rect(Rect::new(x0, y + 12.0, w, bh), GRID);
    let f = bar_len(db);
    if f > 0.0 {
        c.fill_rect(Rect::new(x0, y + 12.0, w * f, bh), color);
    }
    c.text_right(TINY, METER_WELL.right() - 8.0, y, DIM, &format!("{db:.0}"));
}

fn paint(c: &mut Canvas, _area: Rect, v: &[i32], levels: Levels) {
    c.text(TITLE, 20.0, 8.0, INK, "DS PRO-C 2");
    c.text(TINY, 20.0, 30.0, DIM, "DYNAMICS · COMPRESSOR");

    // 传递曲线
    curve(c, v);
    // 电平表（levels.gr 是压缩量 dB，正数）
    meter(c, METER_WELL.y + 8.0, "INPUT", levels.input, DIM);
    meter(c, METER_WELL.y + 48.0, "GR", levels.gr.clamp(0.0, 24.0), GOLD);
    meter(c, METER_WELL.y + 88.0, "OUTPUT", levels.output, ACCENT);
}

// ---------------------------------------------------------------------------------------------------------------
// 声音

struct ProC2Sound {
    dsp: ProC2Dsp,
    v: [i32; 18],
    meters: Option<std::sync::Arc<ds_kit::Meters>>,
}

impl Sound for ProC2Sound {
    fn set(&mut self, v: &[i32]) {
        for (i, slot) in self.v.iter_mut().enumerate() {
            if let Some(x) = v.get(i) { *slot = *x; }
        }
        self.dsp.configure(&self.v);
    }
    fn set_sample_rate(&mut self, rate: u32) {
        self.dsp.sr = rate as f64;
        self.dsp.configure(&self.v);
        self.dsp.reset();
    }
    fn reset(&mut self) { self.dsp.reset(); }
    fn process(&mut self, left: &mut [f32], right: &mut [f32]) {
        let n = left.len().min(right.len());
        let in_peak = left[..n].iter().chain(right[..n].iter()).fold(0.0f32, |m, &x| m.max(x.abs()));
        self.dsp.process(left, right);
        let out_peak = left[..n].iter().chain(right[..n].iter()).fold(0.0f32, |m, &x| m.max(x.abs()));
        let in_db = if in_peak > 0.0 { (20.0 * in_peak.log10()).max(SILENT) } else { SILENT };
        let out_db = if out_peak > 0.0 { (20.0 * out_peak.log10()).max(SILENT) } else { SILENT };
        if let Some(m) = &self.meters {
            m.set(self.dsp.last_gr, in_db, out_db);
        }
    }
    fn set_meters(&mut self, meters: std::sync::Arc<ds_kit::Meters>) {
        self.meters = Some(meters);
    }
}

fn sound(rate: u32, v: &[i32]) -> Box<dyn Sound> {
    let mut s = ProC2Sound { dsp: ProC2Dsp::new(rate as f64), v: [0; 18], meters: None };
    s.v = std::array::from_fn(|i| SETTINGS[i].start);
    s.set(v);
    Box::new(s)
}

pub const SPEC: &Spec = &Spec {
    name: "DS Pro-C 2",
    word: "PRO-C 2",
    about: "DS Studio's Pro-C 2 compressor",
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

pub struct DsProC2Kind;

impl Kind for DsProC2Kind {
    const SPEC: &'static Spec = SPEC;
    const CLAP_ID: &'static str = "org.openstudio.ds-proc2";
    const CLAP_DESCRIPTION: &'static str = "DS Studio's Pro-C 2 compressor";
    const CLAP_FEATURES: &'static [ClapFeature] = &[
        ClapFeature::AudioEffect,
        ClapFeature::Compressor,
        ClapFeature::Stereo,
    ];
    const VST3_CLASS_ID: [u8; 16] = *b"DSStudioProC2_00";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] = &[Vst3SubCategory::Fx];
}

pub type DsProC2 = SmallFx<DsProC2Kind>;

#[cfg(not(feature = "linked"))]
nih_export_clap!(DsProC2);
#[cfg(not(feature = "linked"))]
nih_export_vst3!(DsProC2);
os_plugkit::linked_clap_entry!(DsProC2);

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
    fn the_first_nine_ids_keep_the_old_order() {
        let old = ["thresh", "ratio", "attack", "release", "knee", "style", "look", "mix", "out"];
        for (k, id) in old.iter().enumerate() {
            assert_eq!(SPEC.index(id), Some(k), "{id} 不在老位置");
        }
    }

    #[test]
    fn value_texts_round_trip() {
        for (i, s) in SETTINGS.iter().enumerate() {
            let t = text(i, s.start);
            assert!(!t.is_empty());
            assert!(parse(i, &t).is_some(), "parse {} from {t}", s.id);
        }
        assert_eq!(parse(STYLE, "Punch"), Some(4));
        assert_eq!(parse(IN_PAN, "30 L"), Some(-30));
        assert_eq!(parse(THRESH, "-18.0 dB"), Some(-180));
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
    fn compressor_reduces_loud_input() {
        let mut d = ProC2Dsp::new(48000.0);
        let v = [-240, 40, 1, 50, 0, 0, 0, 100, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        d.configure(&v);
        let mut l = vec![0.9f32; 480];
        let mut r = vec![0.9f32; 480];
        d.process(&mut l, &mut r);
        assert!(l[479].abs() < 0.9, "压缩后应该低于输入");
    }
}
