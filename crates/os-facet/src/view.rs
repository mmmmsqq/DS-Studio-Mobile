//! Facet's editor view: the original editor's player page, in landscape — the guitar (headstock left, body right, the
//! fingerboard across), its strings, the player controls and the on-screen keyboard (with the key switches in the low
//! octaves) — painted on os-ui's canvas in the original's light palette (`FacetEditor.h`'s `Palette`).

use os_ui::{Canvas, Color, Font, Rect};

/// The painted size in logical pixels (the original's 1200×620 layout, landscape).
pub const W: f32 = 660.0;
pub const H: f32 = 360.0;

// --- the original's light palette (FacetEditor.h `Palette`) ---
const BG_TOP: u32 = 0xf7f6f3;
const BG_BOTTOM: u32 = 0xeceae4;
const CARD: u32 = 0xffffff;
const CARD_SUBTLE: u32 = 0xf4f2ed;
const BORDER: u32 = 0xdcd8cf;
const BORDER_STRONG: u32 = 0xc4bfb4;
const INK: u32 = 0x1e232b;
const INK_2: u32 = 0x5a616e;
const INK_3: u32 = 0x8d94a0;
const AMBER: u32 = 0xd97706;
const AMBER_BRIGHT: u32 = 0xf59e0b;
const AMBER_SOFT: u32 = 0xfef3c7;
const SKY: u32 = 0x0284c7;
const SKY_BRIGHT: u32 = 0x38bdf8;
const EMERALD: u32 = 0x059669;
const EMERALD_BRIGHT: u32 = 0x10b981;
const ROSE: u32 = 0xe11d48;
const BODY_LIGHT: u32 = 0xdfd8d1;
const BODY_MID: u32 = 0xcfc6be;
const BODY_SHADE: u32 = 0xb9afa6;
const CYAN_LIGHT: u32 = 0x7ac2c6;
const CYAN_MID: u32 = 0x6fb9be;
const CYAN_SHADE: u32 = 0x65afb4;
const CYAN_EDGE: u32 = 0x4d9298;
const PG_LIGHT: u32 = 0xfdfcf9;
const PG_MID: u32 = 0xf3f1ea;
const PG_SHADE: u32 = 0xe4e1d7;
const MAPLE_LIGHT: u32 = 0xe8dac2;
const MAPLE_MID: u32 = 0xd8c4a4;
const MAPLE_EDGE: u32 = 0xbda785;
const ROSEWOOD: u32 = 0x281e1a;
const WOOD_BLACK: u32 = 0x000000;
const NUT_IVORY: u32 = 0xf2ede2;
const INLAY: u32 = 0xe3ddd0;
const CHROME_LIGHT: u32 = 0xf6f8fb;
const CHROME_MID: u32 = 0xcdd3dd;
const CHROME_DARK: u32 = 0x8f97a5;
const WHITE_KEY: u32 = 0xffffff;
const BLACK_KEY: u32 = 0x2b303a;
const KEY_OFF: u32 = 0xf0ece4;
const KEY_GREY: u32 = 0x7e8490;

const F_TITLE: Font = Font::new(13).bold();
const F_SUB: Font = Font::new(7);
const F_TAB: Font = Font::new(9);
const F_LABEL: Font = Font::new(8);
const F_SMALL: Font = Font::new(7);
const F_TINY: Font = Font::new(6);

// --- layout (landscape) ---
const STAGE: Rect = Rect::new(8.0, 30.0, W - 16.0, 222.0);
const CONTROLS_Y: f32 = 256.0;
const KEYS_Y: f32 = 288.0;
const KEYS_H: f32 = 58.0;
const KEYS_X: f32 = 56.0;
const KEYS_W: f32 = W - 8.0 - KEYS_X;
const STATUS_Y: f32 = 348.0;

const FRETS: i32 = 24;

/// The open strings' notes with the default tuning (FACGCE, the original's `FacetEngine::open`).
const OPEN_DEFAULT: [i32; 6] = [41, 45, 48, 55, 60, 64];

/// The pages the editor has.
pub const PLAYER: usize = 0;
pub const SETTINGS: usize = 1;

/// The settings page's parameters, in the original's order.
pub const SETTINGS_PARAMS: &[&str] = &[
    "pickup",
    "mute",
    "volume",
    "tone",
    "handPos",
    "capoOn",
    "capoFret",
    "tune0",
    "tune1",
    "tune2",
    "tune3",
    "tune4",
    "tune5",
    "slideTime",
    "strum",
    "strumTime",
    "strumRange",
    "stringIntent",
    "bendRange",
    "velocity",
    "midiGuitar",
    "lowFirst",
    "mpe",
    "mpeBendRange",
    "mpeByString",
    "ccHandPos",
    "ccMute",
    "ccVolume",
    "ccTone",
    "guitarModel",
    "guitarOrientation",
    "uiLanguage",
];

/// A point the page accepts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    /// A key of the on-screen keyboard (MIDI note).
    Key(u8),
    /// The keyboard's octave buttons: -12 / +12, or its fit (0).
    KeyShift(i32),
    KeyFit,
    /// The pickup selector's plate (three cells: neck / middle / bridge).
    Pickup,
    Volume,
    Tone,
    /// The hand-position bracket (above or below the neck).
    HandPos,
    /// The capo button in the controls row.
    Capo,
    /// The note-name / fret label toggle.
    Labels,
    /// The guitar model swatch.
    Model,
    /// The velocity slider.
    Velocity,
    Panic,
    /// The PLAYER (0) / SETTINGS (1) tab.
    Tab(usize),
    /// A settings page slider: the parameter's id.
    Param(&'static str),
}

/// What the editor reads: the parameters, by their ids.
pub trait Model {
    fn plain(&self, id: &str) -> f32;
    fn norm(&self, id: &str) -> f32;
    fn name(&self, id: &str) -> String;
    fn text(&self, id: &str) -> String;
}

/// The pages' volatile state.
#[derive(Clone)]
pub struct ViewState {
    pub mouse: Option<(f32, f32)>,
    pub pressed: Option<Target>,
    /// The last plucked (string, fret), showing lit.
    pub active: Option<(usize, i32)>,
    /// The page shown ([`PLAYER`] or [`SETTINGS`]).
    pub page: usize,
    /// Note names on the fret markers (else fret numbers).
    pub show_names: bool,
    /// The keyboard's visible range (MIDI notes).
    pub key_low: u8,
    pub key_high: u8,
}

impl Default for ViewState {
    fn default() -> Self {
        ViewState {
            mouse: None,
            pressed: None,
            active: None,
            page: PLAYER,
            show_names: true,
            key_low: 12,
            key_high: 76,
        }
    }
}

fn col(hex: u32) -> Color {
    Color::rgb(hex)
}

// ---------------------------------------------------------------------------------------------------------------------
// Geometry

/// The fret spacing the engine itself uses (`FacetEditor.h`'s `normalizedFretPosition`): 68% logarithmic, 32% linear.
fn fret_pos(fret: i32) -> f32 {
    if fret <= 0 {
        return 0.0;
    }
    let f = fret as f32;
    let log = (1.0 - 2f32.powf(-f / 12.0)) / 0.75;
    let lin = f / FRETS as f32;
    log * 0.68 + lin * 0.32
}

/// The guitar's rectangle in the stage (the original's 1024×345 aspect) and the coordinates of its parts.
struct Geo {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

impl Geo {
    fn from_stage() -> Geo {
        let avail_w = STAGE.w - 24.0;
        let avail_h = STAGE.h - 18.0;
        let aspect = 1024.0 / 345.0;
        let (mut gw, mut gh) = (avail_w, avail_w / aspect);
        if gh > avail_h {
            gh = avail_h;
            gw = gh * aspect;
        }
        Geo { x: STAGE.x + (STAGE.w - gw) * 0.5, y: STAGE.y + (STAGE.h - gh) * 0.5, w: gw, h: gh }
    }
    /// The original's normalized x, mirrored (the headstock is on the left).
    fn gx(&self, nx: f32) -> f32 {
        self.x + (1.0 - nx) * self.w
    }
    /// The original's normalized y, mirrored.
    fn gy(&self, ny: f32) -> f32 {
        self.y + (1.0 - ny) * self.h
    }
    fn nut_x(&self) -> f32 {
        self.gx(0.8037)
    }
    fn neck_end_x(&self) -> f32 {
        self.gx(0.3350)
    }
    fn saddle_x(&self) -> f32 {
        self.gx(0.1450)
    }
    fn neck_cy(&self) -> f32 {
        self.gy(0.4920)
    }
    fn nut_half(&self) -> f32 {
        self.h * 0.064
    }
    fn end_half(&self) -> f32 {
        self.h * 0.081
    }
    fn fret_x(&self, f: i32) -> f32 {
        self.nut_x() - fret_pos(f) * (self.nut_x() - self.neck_end_x())
    }
    fn fret_cx(&self, f: i32) -> f32 {
        if f <= 0 {
            self.nut_x() - 6.0
        } else {
            0.5 * (self.fret_x(f - 1) + self.fret_x(f))
        }
    }
    fn half_h(&self, x: f32) -> f32 {
        let t = ((x - self.nut_x()) / (self.neck_end_x() - self.nut_x())).clamp(0.0, 1.0);
        self.nut_half() + t * (self.end_half() - self.nut_half())
    }
    fn string_y(&self, s: usize, x: f32) -> f32 {
        let (lo, hi) = (self.saddle_x().min(self.nut_x()), self.saddle_x().max(self.nut_x()));
        let cx = x.clamp(lo, hi);
        let on_neck = cx <= self.neck_end_x();
        let half = if on_neck {
            self.half_h(cx) * 0.80
        } else {
            self.end_half() * 0.80
                + (cx - self.neck_end_x()).abs() / (self.saddle_x() - self.neck_end_x()).abs().max(1.0)
                    * (self.end_half() * 0.16)
        };
        let t = 1.0 - s as f32 / 5.0;
        (self.neck_cy() - half) + t * (half * 2.0)
    }
    fn volume_knob(&self) -> Rect {
        let cp = self.control_plate();
        let d = cp.h * 0.68;
        Rect::new(self.gx(0.1550) - d * 0.5, cp.cy() - d * 0.5, d, d)
    }
    fn tone_knob(&self) -> Rect {
        let cp = self.control_plate();
        let d = cp.h * 0.68;
        Rect::new(self.gx(0.0910) - d * 0.5, cp.cy() - d * 0.5, d, d)
    }
    fn switch_slot(&self) -> Rect {
        let cp = self.control_plate();
        let d = cp.h * 0.68;
        let (a, b) = (self.gx(0.1760), self.gx(0.2140));
        Rect::new(a.min(b), cp.cy() - d * 0.42, (a - b).abs(), d * 0.84)
    }
    fn control_plate(&self) -> Rect {
        let (x0, x1) = (self.gx(0.0680), self.gx(0.2315));
        let (y0, y1) = (self.gy(0.7120), self.gy(0.8080));
        Rect::new(x0.min(x1), y0.min(y1), (x1 - x0).abs(), (y1 - y0).abs())
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// Painting

/// Paints the page; returns the hit regions in drawing order (later ones are on top).
pub fn paint(c: &mut Canvas, m: &dyn Model, st: &ViewState) -> Vec<(Target, Rect)> {
    let mut hits = Vec::new();
    c.fill_rect_gradient(Rect::new(0.0, 0.0, W, H), col(BG_TOP), col(BG_BOTTOM), 0.0);
    draw_header(c, m, st, &mut hits);
    if st.page == PLAYER {
        draw_player(c, m, st, &mut hits);
    } else {
        draw_settings(c, m, &mut hits);
    }
    hits
}

fn draw_header(c: &mut Canvas, m: &dyn Model, st: &ViewState, hits: &mut Vec<(Target, Rect)>) {
    c.text_mid(F_TITLE, 10.0, 11.0, col(INK), "SONFORM: Facet");
    c.text_mid(F_SUB, 10.0, 22.0, col(INK_3), "琴桥模态引擎");
    let tab_player = Rect::new(250.0, 4.0, 58.0, 20.0);
    let tab_settings = Rect::new(312.0, 4.0, 58.0, 20.0);
    for (r, on, label, tab) in [
        (tab_player, st.page == PLAYER, "演奏", Target::Tab(PLAYER)),
        (tab_settings, st.page == SETTINGS, "设置", Target::Tab(SETTINGS)),
    ] {
        c.fill_rrect(r, 5.0, col(if on { CARD } else { CARD_SUBTLE }));
        c.stroke_rrect(r, 5.0, if on { 1.2 } else { 1.0 }, col(if on { AMBER } else { BORDER }));
        c.text_center(F_TAB, r, col(if on { AMBER } else { INK_2 }), label);
        hits.push((tab, r));
    }
    // The output meter (the original's header, right): the word and its segments.
    c.text_right(F_SUB, W - 76.0, 10.0, col(INK_3), "输出");
    let _ = m;
    for i in 0..12 {
        let r = Rect::new(W - 72.0 + i as f32 * 5.2, 8.0, 3.6, 10.0);
        c.fill_rrect(r, 1.0, col(0xe2ded6));
    }
}

fn draw_player(c: &mut Canvas, m: &dyn Model, st: &ViewState, hits: &mut Vec<(Target, Rect)>) {
    c.fill_rrect(STAGE, 8.0, col(CARD));
    c.stroke_rrect(STAGE, 8.0, 1.0, col(BORDER));
    let g = Geo::from_stage();
    let legacy = m.plain("guitarModel") >= 0.5;

    draw_body(c, &g, legacy);
    draw_pickguard(c, &g, legacy);
    draw_headstock(c, &g);
    draw_fretboard(c, &g, m);
    draw_inlays(c, &g, st);
    draw_hardware(c, &g, legacy, m, hits);
    draw_ruler(c, &g, st);
    draw_hand_bracket(c, &g, m, hits);
    draw_strings(c, &g, st, m);
    draw_capo(c, &g, m);
    draw_active(c, &g, st, m);

    draw_controls(c, m, st, hits);
    draw_keyboard(c, m, st, hits);
    draw_status(c);
}

// The original's guitar outlines (FacetEditor.h's kBodyPts / kPickguardPts / kHeadstockPts).
const BODY_PTS: &[f32] = &[
    0.0967, 0.0145, 0.1260, 0.0174, 0.1621, 0.0406, 0.1836, 0.0638, 0.2344, 0.1391, 0.2529, 0.1536,
    0.2842, 0.1478, 0.3232, 0.0986, 0.3535, 0.0754, 0.3682, 0.0754, 0.3877, 0.0899, 0.4053, 0.1275,
    0.4141, 0.1971, 0.4141, 0.2580, 0.4062, 0.3188, 0.3965, 0.3652, 0.3955, 0.3920, 0.3990, 0.4058,
    0.3809, 0.4058, 0.3809, 0.5710, 0.3574, 0.5768, 0.3457, 0.6029, 0.3418, 0.6290, 0.3477, 0.6841,
    0.3604, 0.7217, 0.4004, 0.7681, 0.4082, 0.7971, 0.4092, 0.8290, 0.4053, 0.8551, 0.3945, 0.8783,
    0.3770, 0.8899, 0.3662, 0.8957, 0.3496, 0.8928, 0.3311, 0.8812, 0.2842, 0.8290, 0.2549, 0.8261,
    0.2334, 0.8464, 0.1953, 0.9072, 0.1738, 0.9333, 0.1289, 0.9681, 0.0889, 0.9652, 0.0566, 0.9362,
    0.0479, 0.9159, 0.0254, 0.8319, 0.0137, 0.7304, 0.0088, 0.5942, 0.0078, 0.4435, 0.0107, 0.2696,
    0.0205, 0.1652, 0.0312, 0.1130, 0.0547, 0.0522,
];
const PICKGUARD_PTS: &[f32] = &[
    0.2148, 0.2696, 0.2230, 0.2520, 0.2471, 0.2435, 0.2871, 0.2493, 0.3311, 0.2812, 0.3545, 0.3130,
    0.3682, 0.3449, 0.3760, 0.3740, 0.3809, 0.4087, 0.3350, 0.4087, 0.3350, 0.5710, 0.3430, 0.5780,
    0.3340, 0.6116, 0.3350, 0.6754, 0.3428, 0.7159, 0.3525, 0.7449, 0.3711, 0.7739, 0.3896, 0.7855,
    0.3994, 0.8087, 0.4004, 0.8290, 0.3955, 0.8493, 0.3867, 0.8638, 0.3740, 0.8696, 0.3379, 0.8638,
    0.2969, 0.8203, 0.2578, 0.8029, 0.2334, 0.8203, 0.2175, 0.8380, 0.2175, 0.8050, 0.2320, 0.7850,
    0.2320, 0.7150, 0.2158, 0.7043, 0.2158, 0.6348, 0.2275, 0.6319, 0.2275, 0.3760,
];
const HEADSTOCK_PTS: &[f32] = &[
    0.8037, 0.4310, 0.8130, 0.4220, 0.8252, 0.3855, 0.8400, 0.3960, 0.8818, 0.4360, 0.9229, 0.4740,
    0.9580, 0.5043, 0.9678, 0.5188, 0.9727, 0.5391, 0.9717, 0.5797, 0.9619, 0.6116, 0.9512, 0.6174,
    0.9414, 0.6087, 0.9326, 0.5884, 0.9199, 0.5884, 0.9033, 0.6058, 0.8887, 0.6087, 0.8750, 0.6000,
    0.8467, 0.5652, 0.8223, 0.5536, 0.8037, 0.5536,
];

fn stroke_closed(c: &mut Canvas, pts: &[(f32, f32)], width: f32, color: Color) {
    let mut v = pts.to_vec();
    if let Some(&p) = pts.first() {
        v.push(p);
    }
    c.polyline(&v, width, color);
}

fn contour(g: &Geo, pts: &[f32]) -> Vec<(f32, f32)> {
    pts.chunks_exact(2).map(|p| (g.gx(p[0]), g.gy(p[1]))).collect()
}

fn draw_body(c: &mut Canvas, g: &Geo, legacy: bool) {
    let body = contour(g, BODY_PTS);
    let mut shadow = body.clone();
    for p in &mut shadow {
        p.0 += 1.5;
        p.1 += 4.0;
    }
    c.fill_polygon(&shadow, Color::rgb(WOOD_BLACK).with_alpha(30));
    let (light, edge) = if legacy { (CYAN_LIGHT, CYAN_EDGE) } else { (BODY_LIGHT, BODY_SHADE) };
    c.fill_polygon(&body, col(light));
    c.fill_polygon(&body, col(if legacy { CYAN_MID } else { BODY_MID }).with_alpha(70));
    stroke_closed(c, &body, 1.1, col(edge));
    // the strap button
    let (bx, by) = (g.gx(0.4175), g.gy(0.2280));
    c.fill_circle(bx, by, 2.4, col(CHROME_MID));
}

fn draw_pickguard(c: &mut Canvas, g: &Geo, legacy: bool) {
    let pg = contour(g, PICKGUARD_PTS);
    if legacy {
        c.fill_polygon(&pg, col(PG_LIGHT));
        stroke_closed(c, &pg, 0.9, col(PG_SHADE));
    } else {
        c.fill_polygon(&pg, col(0xff380804));
        stroke_closed(c, &pg, 0.9, col(0xff200503));
    }
}

fn draw_headstock(c: &mut Canvas, g: &Geo) {
    let hs = contour(g, HEADSTOCK_PTS);
    let mut shadow = hs.clone();
    for p in &mut shadow {
        p.0 += 1.0;
        p.1 += 3.0;
    }
    c.fill_polygon(&shadow, Color::rgb(WOOD_BLACK).with_alpha(24));
    c.fill_polygon(&hs, col(MAPLE_LIGHT));
    stroke_closed(c, &hs, 1.0, col(MAPLE_EDGE));
    for s in 0..6 {
        let t = s as f32 / 5.0;
        let (px, py) = (g.gx(0.841 + t * 0.110), g.gy(0.432 + t * 0.102));
        c.fill_circle(px, py, 2.6, col(CHROME_MID));
        c.fill_circle(px, py, 1.0, col(CHROME_LIGHT));
    }
    let (tx, ty) = (g.gx(0.90), g.gy(0.545));
    c.text_center(Font::new(11).bold().italic(), Rect::new(tx - 22.0, ty - 8.0, 44.0, 16.0), col(0x493020), "Facet");
}

fn draw_fretboard(c: &mut Canvas, g: &Geo, m: &dyn Model) {
    let (nx, ncx) = (g.nut_x(), g.neck_end_x());
    let cy = g.neck_cy();
    let pts = [
        (ncx, cy - g.end_half()),
        (nx, cy - g.nut_half()),
        (nx, cy + g.nut_half()),
        (ncx, cy + g.end_half()),
    ];
    let mut shadow = pts;
    for p in &mut shadow {
        p.1 += 2.5;
    }
    c.fill_polygon(&shadow, Color::rgb(WOOD_BLACK).with_alpha(28));
    c.fill_polygon(&pts, col(ROSEWOOD));
    for i in 0..8 {
        let y = cy - g.end_half() + (i as f32 + 0.5) * (g.end_half() * 2.0) / 8.0;
        c.line(nx, y, ncx, y, 0.6, Color::rgb(WOOD_BLACK).with_alpha(40));
    }
    for f in 1..=FRETS {
        let x = g.fret_x(f);
        let half = g.half_h(x);
        c.line(x, cy - half, x, cy + half, if f == 12 { 1.6 } else { 1.1 }, col(CHROME_MID));
        c.line(x - 0.8, cy - half, x - 0.8, cy + half, 0.6, Color::rgb(WOOD_BLACK).with_alpha(110));
    }
    // the nut
    c.fill_rrect(Rect::new(nx - 1.3, cy - g.nut_half(), 2.6, g.nut_half() * 2.0), 1.0, col(NUT_IVORY));
    // the capo's dead zone (the frets below the capo are darker)
    let capo = capo_fret(m);
    if capo > 0 {
        let x = g.fret_x(capo);
        let half = g.half_h(x);
        let zone = [(x, cy - half), (nx, cy - g.nut_half()), (nx, cy + g.nut_half()), (x, cy + half)];
        c.fill_polygon(&zone, Color::rgb(WOOD_BLACK).with_alpha(64));
    }
}

fn capo_fret(m: &dyn Model) -> i32 {
    if m.plain("capoOn") >= 0.5 {
        m.plain("capoFret").round().clamp(1.0, 12.0) as i32
    } else {
        0
    }
}

fn is_marked(f: i32) -> bool {
    matches!(f, 3 | 5 | 7 | 9 | 12 | 15 | 17 | 19 | 21 | 24)
}

fn draw_inlays(c: &mut Canvas, g: &Geo, st: &ViewState) {
    for f in 1..=FRETS {
        if !is_marked(f) {
            continue;
        }
        let cx = g.fret_cx(f);
        let half = g.half_h(cx);
        let r = if f >= 15 { 1.8 } else { 2.3 };
        if f == 12 || f == 24 {
            c.fill_circle(cx, g.neck_cy() - half * 0.44, r, col(INLAY));
            c.fill_circle(cx, g.neck_cy() + half * 0.44, r, col(INLAY));
        } else {
            c.fill_circle(cx, g.neck_cy(), r, col(INLAY));
        }
    }
    if let Some((s, f)) = st.active {
        if f > 0 && f <= FRETS {
            let (x0, x1) = (g.fret_x(f), g.fret_x(f - 1));
            let half = g.half_h(0.5 * (x0 + x1));
            c.fill_rect(
                Rect::new(x0.min(x1), g.neck_cy() - half * 0.25, (x1 - x0).abs(), half * 0.5),
                col(AMBER_BRIGHT).with_alpha(40),
            );
            let _ = s;
        }
    }
}

fn draw_hardware(c: &mut Canvas, g: &Geo, legacy: bool, m: &dyn Model, hits: &mut Vec<(Target, Rect)>) {
    // the bridge plate and the two pickups
    let bx = g.gx(0.1450);
    let (y0, y1) = (g.gy(0.6260), g.gy(0.3770));
    let bridge = Rect::new(g.gx(0.2275), y0.min(y1), bx - g.gx(0.2275), (y1 - y0).abs());
    c.fill_rrect(bridge, 3.0, col(CHROME_LIGHT));
    c.stroke_rrect(bridge, 3.0, 0.8, col(CHROME_DARK));
    for s in 0..6 {
        c.fill_circle(g.saddle_x(), g.string_y(s, g.saddle_x()), 1.6, col(CHROME_DARK));
    }
    for px in [g.gx(0.2015), g.gx(0.3175)] {
        let half = g.half_h(px) * 1.12;
        let r = Rect::new(px - 8.0, g.neck_cy() - half, 16.0, half * 2.0);
        c.fill_rrect(r, 4.0, col(if legacy { PG_LIGHT } else { 0x1c1c20 }));
        c.stroke_rrect(r, 4.0, 0.8, col(CHROME_DARK));
        for s in 0..6 {
            c.fill_circle(px, g.string_y(s, px), 1.6, col(CHROME_LIGHT));
        }
    }
    // the control plate: the tone and volume knobs and the pickup switch
    let cp = g.control_plate();
    c.fill_rrect(cp, 4.0, col(CHROME_LIGHT));
    c.stroke_rrect(cp, 4.0, 0.8, col(CHROME_DARK));
    let vol = g.volume_knob();
    let tone = g.tone_knob();
    c.fill_circle(vol.cx(), vol.cy(), vol.w * 0.5, col(CHROME_MID));
    c.stroke_circle(vol.cx(), vol.cy(), vol.w * 0.5, 0.8, col(CHROME_DARK));
    c.fill_circle(vol.cx(), vol.cy(), vol.w * 0.42, col(CARD));
    c.fill_circle(tone.cx(), tone.cy(), tone.w * 0.5, col(CHROME_MID));
    c.stroke_circle(tone.cx(), tone.cy(), tone.w * 0.5, 0.8, col(CHROME_DARK));
    c.fill_circle(tone.cx(), tone.cy(), tone.w * 0.42, col(CARD));
    let vol_v = m.plain("volume").clamp(0.0, 1.0);
    let tone_v = m.plain("tone").clamp(0.0, 1.0);
    let knob_tick = |c: &mut Canvas, r: Rect, v: f32| {
        let a = std::f32::consts::PI * 0.75 + std::f32::consts::PI * 1.5 * v;
        let (cx, cy) = (r.cx(), r.cy());
        c.line(cx, cy, cx + r.w * 0.36 * a.cos(), cy + r.w * 0.36 * a.sin(), 1.4, col(INK_2));
    };
    knob_tick(c, vol, vol_v);
    knob_tick(c, tone, tone_v);
    c.text_center(F_TINY, Rect::new(vol.x - 6.0, vol.y - 9.0, vol.w + 12.0, 8.0), col(INK_3), "音量");
    c.text_center(F_TINY, Rect::new(tone.x - 6.0, tone.y - 9.0, tone.w + 12.0, 8.0), col(INK_3), "音色");
    let slot = g.switch_slot();
    c.fill_rrect(slot, 2.0, col(CHROME_DARK));
    let pick = m.plain("pickup").clamp(0.0, 1.0);
    let sx = slot.x + slot.w * (1.0 - pick);
    c.fill_rrect(Rect::new(sx - 3.0, slot.y - 1.0, 6.0, slot.h + 2.0), 2.0, col(CARD));
    c.stroke_rrect(Rect::new(sx - 3.0, slot.y - 1.0, 6.0, slot.h + 2.0), 2.0, 0.8, col(AMBER));
    hits.push((Target::Volume, vol.outset(2.0)));
    hits.push((Target::Tone, tone.outset(2.0)));
    hits.push((Target::Pickup, slot.outset(4.0)));
}

fn draw_ruler(c: &mut Canvas, g: &Geo, st: &ViewState) {
    let y = g.neck_cy() - g.end_half() - 14.0;
    let active_fret = st.active.map(|(_, f)| f);
    for f in 0..=FRETS {
        let major = f == 0 || is_marked(f) || f == 1;
        if !major && active_fret != Some(f) && f > 12 {
            continue;
        }
        let cx = g.fret_cx(f);
        let lit = active_fret == Some(f);
        if f >= 23 {
            c.fill_rrect(Rect::new(cx - 6.0, y - 1.0, 12.0, 10.0), 2.5, col(CARD).with_alpha(220));
        }
        let color = if lit { AMBER } else if major { INK } else { INK_3 };
        c.text_center(if major || lit { F_SMALL.bold() } else { F_TINY }, Rect::new(cx - 8.0, y, 16.0, 10.0), col(color), &f.to_string());
    }
}

fn hand_window(m: &dyn Model) -> (i32, i32) {
    let capo = capo_fret(m);
    let hand = m.plain("handPos").round().clamp(0.0, 20.0) as i32;
    let start = if hand == 0 { capo } else { hand.max(capo) };
    let end = (start + 4).min(FRETS);
    (start, end)
}

fn draw_hand_bracket(c: &mut Canvas, g: &Geo, m: &dyn Model, hits: &mut Vec<(Target, Rect)>) {
    let (start, end) = hand_window(m);
    let x0 = if start == 0 { g.nut_x() - 3.0 } else { g.fret_x(start - 1) };
    let x1 = g.fret_x(end);
    let (xl, xr) = (x0.min(x1), x0.max(x1));
    let top = g.neck_cy() - g.end_half() - 24.0;
    let bot = g.neck_cy() + g.end_half() + 10.0;
    for y in [top, bot] {
        c.line(xl, y, xr, y, 1.6, col(SKY));
        c.line(xl, y - 4.0, xl, y + 4.0, 1.6, col(SKY));
        c.line(xr, y - 4.0, xr, y + 4.0, 1.6, col(SKY));
    }
    let label = format!("空弦把位 ({start}-{end})");
    c.text_center(F_TINY, Rect::new((xl + xr) * 0.5 - 40.0, top - 11.0, 80.0, 9.0), col(SKY), &label);
    hits.push((Target::HandPos, Rect::new(xl, top - 6.0, xr - xl, 12.0)));
    hits.push((Target::HandPos, Rect::new(xl, bot - 6.0, xr - xl, 12.0)));
}

fn draw_strings(c: &mut Canvas, g: &Geo, st: &ViewState, m: &dyn Model) {
    let gauges = [1.6f32, 1.4, 1.2, 1.0, 0.85, 0.7];
    let capo = capo_fret(m);
    let anchor_x = if capo > 0 { g.fret_x(capo) } else { g.nut_x() };
    for s in 0..6 {
        let active = st.active.is_some_and(|(a, _)| a == s);
        let wound = s < 3;
        let base = col(if wound { 0x9f9486 } else { 0xbcc3ce });
        let thick = gauges[s];
        // from the tuner post to the nut, then to the saddle
        let t = s as f32 / 5.0;
        let post = (g.gx(0.841 + t * 0.110), g.gy(0.432 + t * 0.102));
        let y_nut = g.string_y(s, g.nut_x());
        c.line(g.nut_x() - 1.0, y_nut, post.0, post.1, (thick * 0.7).max(0.6), base.with_alpha(210));
        let y_anchor = g.string_y(s, anchor_x);
        let y_saddle = g.string_y(s, g.saddle_x());
        c.line(anchor_x, y_anchor, g.saddle_x(), y_saddle, thick, base.with_alpha(if active { 160 } else { 225 }));
        if active {
            let (_, f) = st.active.unwrap_or((s, 0));
            let fx = if f > 0 { g.fret_cx(f) } else { g.nut_x() - 4.0 };
            let fy = g.string_y(s, fx);
            c.fill_circle(fx, fy, 4.2, col(AMBER_BRIGHT));
            c.stroke_circle(fx, fy, 4.2, 0.8, col(CARD));
        }
    }
}

fn draw_capo(c: &mut Canvas, g: &Geo, m: &dyn Model) {
    let capo = capo_fret(m);
    if capo <= 0 {
        return;
    }
    let x = g.fret_x(capo);
    let half = g.half_h(x);
    let r = Rect::new(x - 2.5, g.neck_cy() - half - 4.0, 5.0, half * 2.0 + 8.0);
    c.fill_rrect(r, 2.0, col(AMBER));
    c.stroke_rrect(r, 2.0, 0.7, col(0x8a4d10));
}

fn open_midi(m: &dyn Model, s: usize) -> i32 {
    OPEN_DEFAULT[s] + m.plain(&format!("tune{s}")).round() as i32
}

fn note_name(note: i32) -> String {
    const NAMES: [&str; 12] = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];
    let octave = note / 12 - 2;
    format!("{}{}", NAMES[(note % 12) as usize], octave)
}

fn draw_active(c: &mut Canvas, g: &Geo, st: &ViewState, m: &dyn Model) {
    let Some((s, f)) = st.active else { return };
    let fx = if f > 0 { g.fret_cx(f) } else { g.nut_x() - 4.0 };
    let fy = g.string_y(s, fx);
    let color = if m.plain("mute") > 0.5 { ROSE } else { AMBER_BRIGHT };
    c.fill_circle(fx, fy, 6.5, col(color).with_alpha(70));
    c.fill_circle(fx, fy, 4.6, col(color));
    let label = if st.show_names { note_name(open_midi(m, s) + f) } else { f.to_string() };
    c.text_center(F_TINY.bold(), Rect::new(fx - 10.0, fy - 6.0, 20.0, 12.0), col(CARD), &label);
}

// ---------------------------------------------------------------------------------------------------------------------
// The player controls

fn draw_controls(c: &mut Canvas, m: &dyn Model, st: &ViewState, hits: &mut Vec<(Target, Rect)>) {
    let y = CONTROLS_Y;
    // the capo button
    let capo = Rect::new(10.0, y, 92.0, 24.0);
    let capo_on = m.plain("capoOn") >= 0.5;
    c.fill_rrect(capo, 5.0, col(if capo_on { AMBER_SOFT } else { CARD }));
    c.stroke_rrect(capo, 5.0, 1.0, col(if capo_on { AMBER } else { BORDER }));
    let cf = m.plain("capoFret").round() as i32;
    c.text_center(
        F_LABEL,
        capo,
        if capo_on { col(AMBER) } else { col(INK_2) },
        &format!("变调夹：{}", if capo_on { format!("{cf} 品") } else { "关".to_owned() }),
    );
    hits.push((Target::Capo, capo));

    // the note-name / fret label toggle
    let labels = Rect::new(108.0, y, 92.0, 24.0);
    c.fill_rrect(labels, 5.0, col(if st.show_names { AMBER_SOFT } else { CARD }));
    c.stroke_rrect(labels, 5.0, 1.0, col(if st.show_names { AMBER } else { BORDER }));
    c.text_center(F_LABEL, labels, if st.show_names { col(AMBER) } else { col(INK_2) }, if st.show_names { "标记：音名" } else { "标记：品位" });
    hits.push((Target::Labels, labels));

    // the velocity slider
    let vel = m.plain("velocity").clamp(0.0, 1.0);
    let vel_cell = Rect::new(206.0, y, 100.0, 24.0);
    c.text_mid(F_SMALL, 210.0, y + 12.0, col(INK_2), "力度");
    let track = Rect::new(232.0, y + 10.0, 62.0, 4.0);
    c.fill_rrect(track, 2.0, col(BORDER));
    if vel > 0.005 {
        c.fill_rrect(Rect::new(track.x, track.y, track.w * vel, 4.0), 2.0, col(SKY));
    }
    c.fill_circle(track.x + track.w * vel, track.y + 2.0, 4.5, col(CARD));
    c.stroke_circle(track.x + track.w * vel, track.y + 2.0, 4.5, 1.2, col(SKY));
    c.text_right(F_SMALL, 300.0, y + 7.0, col(INK_3), &format!("{}", (vel * 100.0).round() as i32));
    hits.push((Target::Velocity, vel_cell));

    // the guitar model swatch
    let legacy = m.plain("guitarModel") >= 0.5;
    let sw = Rect::new(310.0, y + 2.0, 20.0, 20.0);
    c.fill_rrect(sw, 4.0, col(if legacy { CYAN_SHADE } else { MAPLE_MID }));
    c.stroke_rrect(sw, 4.0, 1.0, col(if legacy { CYAN_EDGE } else { MAPLE_EDGE }));
    c.text_mid(F_SMALL, 336.0, y + 12.0, col(INK_3), if legacy { "吉他 2" } else { "吉他 1" });
    hits.push((Target::Model, Rect::new(306.0, y, 78.0, 24.0)));

    // panic
    let panic = Rect::new(W - 78.0, y, 68.0, 24.0);
    c.fill_rrect(panic, 5.0, col(CARD));
    c.stroke_rrect(panic, 5.0, 1.0, col(ROSE));
    c.text_center(F_LABEL, panic, col(ROSE), "一键消音");
    hits.push((Target::Panic, panic));
}

// ---------------------------------------------------------------------------------------------------------------------
// The on-screen keyboard (the original's BrightGuitarKeyboard: the playable range and the key switches)

fn is_white(note: u8) -> bool {
    matches!(note % 12, 0 | 2 | 4 | 5 | 7 | 9 | 11)
}

/// The key switch's label for MIDI note `note`, in the default mapping (`FacetKeyswitchMap::defaults`).
pub fn keyswitch_label(note: u8, strum: bool) -> Option<&'static str> {
    Some(match note {
        12 => if strum { "DN" } else { "HP*" },
        13 => if strum { "UP" } else { "SL*" },
        21 => "DN",
        22 => "UP",
        23 => "OF",
        24 => "HP",
        25 => "SL",
        26 => "SU",
        27 => "PM",
        28 => "TP",
        29 => "AU",
        30 => "S6",
        31 => "S5",
        32 => "S4",
        33 => "S3",
        34 => "S2",
        35 => "S1",
        _ => return None,
    })
}

fn keyswitch_color(note: u8) -> u32 {
    match note {
        12 | 13 | 21 | 22 => EMERALD,
        23 => INK_2,
        24 | 25 => SKY,
        26 => AMBER,
        27 => ROSE,
        28 => EMERALD_BRIGHT,
        _ => AMBER,
    }
}

fn key_rects(st: &ViewState) -> Vec<(u8, Rect, bool)> {
    let (lo, hi) = (st.key_low, st.key_high);
    let count = (lo..=hi).filter(|n| is_white(*n)).count().max(1);
    let w = KEYS_W / count as f32;
    let mut out = Vec::new();
    let mut wi = 0usize;
    for n in lo..=hi {
        if is_white(n) {
            out.push((n, Rect::new(KEYS_X + wi as f32 * w, KEYS_Y, w, KEYS_H), true));
            wi += 1;
        }
    }
    // the black keys sit over the white keys' seams
    let mut wj = 0usize;
    for n in lo..=hi {
        if is_white(n) {
            wj += 1;
        } else {
            let bw = w * 0.62;
            out.push((n, Rect::new(KEYS_X + wj as f32 * w - bw * 0.5, KEYS_Y, bw, KEYS_H * 0.60), false));
        }
    }
    out
}

/// The MIDI note a press at (x, y) lands on, if any.
pub fn key_at(st: &ViewState, x: f32, y: f32) -> Option<u8> {
    let rects = key_rects(st);
    // the black keys first (they are on top)
    rects.iter().rev().find(|(_, r, _)| r.contains(x, y)).map(|(n, _, _)| *n)
}

/// The centre of `note`'s key in the visible keyboard, if it is shown.
pub fn key_center(st: &ViewState, note: u8) -> Option<(f32, f32)> {
    key_rects(st).iter().find(|(n, _, _)| *n == note).map(|(_, r, _)| (r.cx(), r.y + r.h * 0.75))
}

fn draw_keyboard(c: &mut Canvas, m: &dyn Model, st: &ViewState, hits: &mut Vec<(Target, Rect)>) {
    let strum = m.plain("strum") >= 0.5;
    // the octave buttons at the left
    for (i, (label, t)) in [("◀", Target::KeyShift(-12)), ("适配", Target::KeyFit), ("▶", Target::KeyShift(12))]
        .into_iter()
        .enumerate()
    {
        let r = Rect::new(8.0, KEYS_Y + i as f32 * (KEYS_H / 3.0), 40.0, KEYS_H / 3.0 - 2.0);
        c.fill_rrect(r, 4.0, col(CARD));
        c.stroke_rrect(r, 4.0, 1.0, col(BORDER));
        c.text_center(F_SMALL, r, col(INK_2), label);
        hits.push((t, r));
    }
    let rects = key_rects(st);
    let (lo, hi) = (st.key_low, st.key_high);
    // the white keys
    for (n, r, white) in rects.iter().filter(|(_, _, w)| *w) {
        let playable = (36..=88).contains(n);
        c.fill_rect(*r, col(if playable { WHITE_KEY } else { KEY_OFF }));
        if let Some(label) = keyswitch_label(*n, strum) {
            c.fill_rect(*r, col(keyswitch_color(*n)).with_alpha(70));
            c.text_center(F_TINY.bold(), Rect::new(r.x, r.y + r.h - 11.0, r.w, 10.0), col(INK), label);
        } else if n % 12 == 0 {
            c.text_center(F_TINY, Rect::new(r.x - 4.0, r.y + r.h - 11.0, r.w + 8.0, 10.0), col(INK_3), &note_name(*n as i32));
        }
        c.stroke_rrect(*r, 0.5, 0.6, col(BORDER));
        hits.push((Target::Key(*n), *r));
    }
    // the black keys (on top, with no key switch: the low keyswitches are all white-key notes but 27/29 are black)
    for (n, r, white) in rects.iter().filter(|(_, _, w)| !*w) {
        let playable = (36..=88).contains(n);
        c.fill_rect(*r, col(if playable { BLACK_KEY } else { KEY_GREY }));
        if let Some(label) = keyswitch_label(*n, strum) {
            c.fill_rect(*r, col(keyswitch_color(*n)).with_alpha(90));
            c.text_center(F_TINY.bold(), Rect::new(r.x, r.y + r.h - 10.0, r.w + 6.0, 9.0), col(CARD), label);
        }
        c.stroke_rrect(*r, 1.0, 0.6, col(0x1e222a));
        hits.push((Target::Key(*n), *r));
    }
    let _ = (lo, hi);
}

fn draw_status(c: &mut Canvas) {
    c.text_mid(F_TINY, 10.0, STATUS_Y + 6.0, col(INK_3), "SONFORM: Facet  |  24 品  |  音频空闲");
}

// ---------------------------------------------------------------------------------------------------------------------
// The settings page (every parameter as a slider)

fn draw_settings(c: &mut Canvas, m: &dyn Model, hits: &mut Vec<(Target, Rect)>) {
    let card = Rect::new(8.0, 30.0, W - 16.0, 322.0);
    c.fill_rrect(card, 8.0, col(CARD));
    c.stroke_rrect(card, 8.0, 1.0, col(BORDER));
    let cols = 3usize;
    let cell_w = 202.0;
    let row_h = 27.0;
    for (i, id) in SETTINGS_PARAMS.iter().enumerate() {
        let col_i = (i % cols) as f32;
        let row_i = (i / cols) as f32;
        let x = 16.0 + col_i * cell_w;
        let y = 38.0 + row_i * row_h;
        let cell = Rect::new(x, y, cell_w - 8.0, row_h - 3.0);
        let title = m.name(id);
        c.text_clip(F_SMALL, x, y, 110.0, col(INK_2), &title);
        let value = m.text(id);
        c.text_right(F_SMALL, x + cell.w - 2.0, y, col(INK_3), &value);
        let track = Rect::new(x, y + 12.0, cell.w - 4.0, 4.0);
        c.fill_rrect(track, 2.0, col(BORDER));
        let v = m.norm(id).clamp(0.0, 1.0);
        if v > 0.002 {
            c.fill_rrect(Rect::new(track.x, track.y, track.w * v, 4.0), 2.0, col(SKY));
        }
        c.fill_circle(track.x + track.w * v, track.y + 2.0, 4.0, col(CARD));
        c.stroke_circle(track.x + track.w * v, track.y + 2.0, 4.0, 1.1, col(SKY));
        hits.push((Target::Param(*id), cell));
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// Hit testing on the guitar itself (the fingerboard, the body's strings)

fn geo() -> Geo {
    Geo::from_stage()
}

/// The strings of the fingerboard (string 0 = the lowest, 6th) and the fret at (x, y), if a press plucks one. A
/// press on the body's strings plucks the string's open/capo note.
pub fn hit_fret(x: f32, y: f32) -> Option<(usize, i32)> {
    let g = geo();
    let min_x = g.saddle_x().min(g.nut_x() - 6.0);
    let max_x = g.saddle_x().max(g.nut_x() + 6.0);
    if x < min_x || x > max_x {
        return None;
    }
    let on_body = x > g.neck_end_x();
    let half = if on_body { g.end_half() + 5.0 } else { g.half_h(x) + 4.0 };
    if (y - g.neck_cy()).abs() > half {
        return None;
    }
    let mut best_s = 0usize;
    let mut best_d = f32::INFINITY;
    for s in 0..6 {
        let d = (y - g.string_y(s, x)).abs();
        if d < best_d {
            best_d = d;
            best_s = s;
        }
    }
    if on_body {
        return Some((best_s, 0));
    }
    if x <= g.nut_x() + 2.0 {
        return Some((best_s, 0));
    }
    for f in 1..=FRETS {
        if x <= g.fret_x(f) {
            return Some((best_s, f));
        }
    }
    Some((best_s, FRETS))
}

/// Whether (x, y) is on the fingerboard/strings.
pub fn on_fingerboard(p: (f32, f32)) -> bool {
    let g = geo();
    let (min_x, max_x) = (g.saddle_x().min(g.nut_x() - 6.0), g.saddle_x().max(g.nut_x() + 6.0));
    p.0 >= min_x && p.0 <= max_x && (p.1 - g.neck_cy()).abs() <= g.end_half() + 5.0
}

/// The hand position a drag at `x` over the neck names (0..20), the original's `updateHandPosFromX`.
pub fn hand_pos_at(x: f32) -> i32 {
    let g = geo();
    let mut best = 0;
    let mut best_d = f32::INFINITY;
    for p in 0..=20 {
        let end = (p + 4).min(FRETS);
        let x_right = if p == 0 { g.nut_x() } else { g.fret_x(p - 1) };
        let x_left = g.fret_x(end);
        let cx = 0.5 * (x_left + x_right);
        let d = (x - cx).abs();
        if d < best_d {
            best_d = d;
            best = p;
        }
    }
    best
}

/// The capo fret a drag at `x` over the neck names (1..12).
pub fn capo_at(x: f32) -> i32 {
    let g = geo();
    let mut best = 1;
    let mut best_d = f32::INFINITY;
    for f in 1..=12 {
        let cx = g.fret_cx(f);
        let d = (x - cx).abs();
        if d < best_d {
            best_d = d;
            best = f;
        }
    }
    best
}

// The tests read the geometry through these.
pub fn fret_y(fret: i32) -> f32 {
    geo().fret_x(fret)
}

pub fn string_x(s: usize, x: f32) -> f32 {
    geo().string_y(s, x)
}
