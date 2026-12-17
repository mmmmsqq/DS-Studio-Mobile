//! DS Studio Mobile: DSP building blocks ported from Gridline's mini pack
//! (`src/packs/mini/mini_curves.h`, `mini_rt.h`, `src/engine/Dsp.h`), same maths.

/// PI, as Gridline's `gl::packs::mini::curve::kPi`.
pub const PI: f64 = 3.141_592_653_589_793;
pub const TWO_PI: f64 = 2.0 * PI;

/// Gridline's `curve::burn(type, x)` — one saturation per type (input already driven and biased).
pub fn burn(kind: i32, x: f64) -> f64 {
    match kind {
        1 => {
            if x >= 0.0 { x.tanh() } else { (1.6 * x).tanh() / 1.6 * 1.25 }
        }
        2 => x.clamp(-1.0, 1.0),
        3 => {
            let t = (x.abs() + 1.0) % 4.0;
            let y = if t < 2.0 { t - 1.0 } else { 3.0 - t };
            if x >= 0.0 { y } else { -y }
        }
        4 => x.sin(),
        5 => (x.tanh() * 4.0).round() / 4.0,
        _ => x.tanh(),
    }
}

/// About 10 ms per-sample parameter smoother; snaps on the first value (Gridline's `rt::Smooth`).
#[derive(Clone, Copy, Debug)]
pub struct Smooth {
    v: f64,
    a: f64,
    init: bool,
}

impl Default for Smooth {
    fn default() -> Self {
        Self { v: 0.0, a: 0.995, init: false }
    }
}

impl Smooth {
    pub fn set_rate(&mut self, sr: f64) {
        self.set_rate_ms(sr, 10.0);
    }

    pub fn set_rate_ms(&mut self, sr: f64, ms: f64) {
        self.a = (-1.0 / (ms * 0.001 * sr).max(1.0)).exp();
    }

    pub fn snap(&mut self, x: f64) {
        self.v = x;
        self.init = true;
    }

    pub fn next(&mut self, target: f64) -> f64 {
        if !self.init {
            self.snap(target);
        }
        self.v = target + (self.v - target) * self.a;
        self.v
    }

    pub fn value(&self) -> f64 {
        self.v
    }
}

/// Gridline's `engine::dsp::OnePole`.
#[derive(Clone, Copy, Debug, Default)]
pub struct OnePole {
    pub z: f64,
    a: f64,
}

impl OnePole {
    pub fn set_freq(&mut self, sr: f64, hz: f64) {
        self.a = (-TWO_PI * hz.clamp(1.0, sr * 0.49) / sr).exp();
    }

    pub fn set_time(&mut self, sr: f64, seconds: f64) {
        self.a = (-1.0 / (seconds * sr).max(1.0)).exp();
    }

    pub fn process(&mut self, x: f64) -> f64 {
        self.z = x + (self.z - x) * self.a;
        self.z
    }

    pub fn reset(&mut self) {
        self.z = 0.0;
    }
}

/// Gridline's `engine::dsp::DcBlock` (one-zero / one-pole high-pass, ~5 Hz).
#[derive(Clone, Copy, Debug)]
pub struct DcBlock {
    x1: f64,
    y1: f64,
    r: f64,
}

impl Default for DcBlock {
    fn default() -> Self {
        Self { x1: 0.0, y1: 0.0, r: 0.9993 }
    }
}

impl DcBlock {
    pub fn set_freq(&mut self, sr: f64, hz: f64) {
        self.r = (-TWO_PI * hz / sr).exp();
    }

    pub fn process(&mut self, x: f64) -> f64 {
        let y = x - self.x1 + self.r * self.y1;
        self.x1 = x;
        self.y1 = if y.abs() < 1e-20 { 0.0 } else { y };
        y
    }

    pub fn reset(&mut self) {
        self.x1 = 0.0;
        self.y1 = 0.0;
    }
}

/// Gridline's `rt::Ring`: circular delay line, power-of-two capacity, cubic Hermite read.
#[derive(Clone, Debug, Default)]
pub struct Ring {
    b: Vec<f32>,
    mask: usize,
    w: usize,
}

impl Ring {
    pub fn init(&mut self, min_size: usize) {
        let mut n = 16;
        while n < min_size {
            n <<= 1;
        }
        self.b = vec![0.0; n];
        self.mask = n - 1;
        self.w = 0;
    }

    pub fn clear(&mut self) {
        self.b.fill(0.0);
        self.w = 0;
    }

    pub fn push(&mut self, x: f32) {
        self.b[self.w & self.mask] = x;
        self.w += 1;
    }

    pub fn at(&self, d: usize) -> f32 {
        self.b[(self.w.wrapping_sub(d)) & self.mask]
    }

    pub fn max_delay(&self) -> f64 {
        self.b.len() as f64 - 4.0
    }

    /// Fractional read (cubic Hermite), `d` clamped to `[1, size - 4]`.
    pub fn read(&self, d: f64) -> f32 {
        let d = d.clamp(1.0, self.max_delay());
        let i = d as usize;
        let f = (d - i as f64) as f32;
        let xm1 = self.at(if i > 1 { i - 1 } else { 1 });
        let x0 = self.at(i);
        let x1 = self.at(i + 1);
        let x2 = self.at(i + 2);
        let c1 = 0.5 * (x1 - xm1);
        let c2 = xm1 - 2.5 * x0 + 2.0 * x1 - 0.5 * x2;
        let c3 = 0.5 * (x2 - xm1) + 1.5 * (x0 - x1);
        ((c3 * f + c2) * f + c1) * f + x0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn burn_matches_the_reference_curves() {
        // Tube is asymmetric; Hard clips; Fold mirrors; Sine is a sine; Step quantises.
        assert!((burn(0, 0.5) - 0.5f64.tanh()).abs() < 1e-12);
        assert_eq!(burn(2, 3.0), 1.0);
        assert_eq!(burn(2, -3.0), -1.0);
        assert!((burn(1, -2.0) - ((-3.2f64).tanh() / 1.6 * 1.25)).abs() < 1e-12);
        let folded = burn(3, 1.5);
        assert!((-1.0..=1.0).contains(&folded));
        assert!((burn(4, 0.25) - 0.25f64.sin()).abs() < 1e-12);
        assert_eq!(burn(5, 0.1), 0.0);
    }

    #[test]
    fn smoother_snaps_on_first_value() {
        let mut s = Smooth::default();
        s.set_rate(48000.0);
        assert_eq!(s.next(1.0), 1.0);
        let mid = s.next(0.0);
        assert!(mid > 0.0 && mid < 1.0);
    }

    #[test]
    fn dc_block_settles_to_zero() {
        let mut d = DcBlock::default();
        d.set_freq(48000.0, 5.0);
        let mut last = 0.0;
        for _ in 0..200_000 {
            last = d.process(1.0);
        }
        assert!(last.abs() < 1e-3, "{last}");
    }

    #[test]
    fn ring_reads_what_was_pushed() {
        let mut r = Ring::default();
        r.init(64);
        for i in 0..10 {
            r.push(i as f32);
        }
        assert_eq!(r.at(1), 9.0);
        assert_eq!(r.at(10), 0.0);
        assert!((r.read(1.0) - 9.0).abs() < 1e-3);
    }
}

/// Gridline's `engine::dsp::Halfband`: 31-tap half-band FIR, built at compile-use time.
#[derive(Clone, Debug)]
pub struct Halfband {
    pub h: [f64; 31],
}

impl Default for Halfband {
    fn default() -> Self {
        let l = 31;
        let mut h = [0.0; 31];
        for (i, slot) in h.iter_mut().enumerate() {
            let k = i as f64 - (l as f64 - 1.0) / 2.0;
            let sinc = if k == 0.0 { 0.5 } else { (PI * k * 0.5).sin() / (PI * k) };
            let w = 0.42 - 0.5 * (TWO_PI * i as f64 / (l as f64 - 1.0)).cos()
                + 0.08 * (2.0 * TWO_PI * i as f64 / (l as f64 - 1.0)).cos();
            *slot = sinc * w;
        }
        let s: f64 = h.iter().sum();
        for v in &mut h {
            *v /= s;
        }
        Self { h }
    }
}

/// Gridline's `HalfbandState`: the FIR's delay line, one per stage and direction.
#[derive(Clone, Debug, Default)]
pub struct HalfbandState {
    z: [f64; 31],
    pos: usize,
}

impl HalfbandState {
    pub fn push(&mut self, hb: &Halfband, x: f64) -> f64 {
        self.z[self.pos] = x;
        let mut acc = 0.0;
        let mut j = self.pos;
        for i in 0..31 {
            acc += hb.h[i] * self.z[j];
            j = if j == 0 { 30 } else { j - 1 };
        }
        self.pos = (self.pos + 1) % 31;
        acc
    }

    pub fn reset(&mut self) {
        self.z = [0.0; 31];
        self.pos = 0;
    }
}

/// Gridline's `engine::dsp::Oversampler`: recursive half-band up/down sampling, 0..3 stages.
#[derive(Clone, Debug, Default)]
pub struct Oversampler {
    up: [HalfbandState; 3],
    down: [HalfbandState; 3],
}

impl Oversampler {
    pub fn latency(stages: i32) -> i32 {
        match stages {
            s if s <= 0 => 0,
            1 => 15,
            2 => 22,
            _ => 26,
        }
    }

    pub fn reset(&mut self) {
        for s in &mut self.up {
            s.reset();
        }
        for s in &mut self.down {
            s.reset();
        }
    }

    /// Runs `f` on the oversampled signal: `stages` half-band steps up, `f`, then the same down.
    pub fn run<F: Fn(f64) -> f64>(&mut self, x: f64, stages: i32, f: &F) -> f64 {
        let hb = halfband();
        let mut me = self;
        step(&mut me, hb, x, 0, stages.clamp(0, 3), f)
    }
}

fn halfband() -> &'static Halfband {
    static HB: std::sync::OnceLock<Halfband> = std::sync::OnceLock::new();
    HB.get_or_init(Halfband::default)
}

fn step<F: Fn(f64) -> f64>(
    me: &mut Oversampler,
    hb: &Halfband,
    x: f64,
    level: i32,
    stages: i32,
    f: &F,
) -> f64 {
    if level >= stages || level >= 3 {
        return f(x);
    }
    let a = me.up[level as usize].push(hb, x * 2.0);
    let b = me.up[level as usize].push(hb, 0.0);
    let ya = step(me, hb, a, level + 1, stages, f);
    let yb = step(me, hb, b, level + 1, stages, f);
    me.down[level as usize].push(hb, ya);
    me.down[level as usize].push(hb, yb)
}

#[cfg(test)]
mod oversampler_tests {
    use super::*;

    #[test]
    fn passes_a_linear_signal_with_the_documented_latency() {
        for stages in 1..=2 {
            let mut os = Oversampler::default();
            let lat = Oversampler::latency(stages) as usize;
            let mut out = Vec::new();
            for i in 0..40 {
                let x = if i == 0 { 1.0 } else { 0.0 };
                out.push(os.run(x, stages, &|v| v));
            }
            let peak = out.iter().cloned().fold(0.0f64, f64::max);
            let at = out.iter().position(|v| *v == peak).unwrap();
            assert!(peak > 0.2, "peak {peak} stages {stages}");
            assert!(at.abs_diff(lat) <= 2, "latency {at} vs {lat} (stages {stages})");
        }
    }
}

/// Gridline's `mini` pack "Burn" (Mini Drive): 4x oversampled saturation, eight-char tone tilt.
#[derive(Clone, Debug)]
pub struct Burn {
    os: [Oversampler; 2],
    dc: [DcBlock; 2],
    tone: [OnePole; 2],
    dry: [Ring; 2],
    dr: Smooth,
    out: Smooth,
    mix: Smooth,
    sr: f64,
    lat: i32,
}

impl Default for Burn {
    fn default() -> Self {
        Self {
            os: Default::default(),
            dc: Default::default(),
            tone: [OnePole::default(); 2],
            dry: [Ring::default(), Ring::default()],
            dr: Smooth::default(),
            out: Smooth::default(),
            mix: Smooth::default(),
            sr: 48000.0,
            lat: Oversampler::latency(2),
        }
    }
}

impl Burn {
    /// `stages` is fixed at 2 (4x) as in Gridline's `kOsStages`.
    pub fn set_sample_rate(&mut self, sr: f64) {
        self.sr = sr;
        for c in 0..2 {
            self.dc[c].set_freq(sr, 5.0);
            self.tone[c].reset();
            self.dry[c].init(64);
            self.dry[c].clear();
        }
        self.dr.set_rate(sr);
        self.out.set_rate(sr);
        self.mix.set_rate(sr);
        self.dr = Smooth::default();
        self.out = Smooth::default();
        self.mix = Smooth::default();
        self.dr.set_rate(sr);
        self.out.set_rate(sr);
        self.mix.set_rate(sr);
        self.lat = Oversampler::latency(2);
    }

    pub fn reset(&mut self) {
        for c in 0..2 {
            self.os[c].reset();
            self.dc[c].reset();
            self.tone[c].reset();
            self.dry[c].clear();
        }
        self.dr = Smooth::default();
        self.out = Smooth::default();
        self.mix = Smooth::default();
        self.dr.set_rate(self.sr);
        self.out.set_rate(self.sr);
        self.mix.set_rate(self.sr);
    }

    pub fn latency(&self) -> i32 {
        self.lat
    }

    /// `kind` 0..5, `bias` 0..1, `tone` -1..1, `drive_db`/`out_db` in dB, `mix` 0..1.
    #[allow(clippy::too_many_arguments)]
    pub fn process(
        &mut self,
        l: &mut [f32],
        r: &mut [f32],
        kind: i32,
        bias: f64,
        tone: f64,
        drive_db: f64,
        out_db: f64,
        mix: f64,
    ) {
        let kind = kind.clamp(0, 5);
        let bias = 0.5 * bias;
        let tone = tone.clamp(-1.0, 1.0);
        let d_t = 10f64.powf(drive_db / 20.0);
        let o_t = 10f64.powf(out_db / 20.0);
        let m_t = mix;
        for c in 0..2 {
            self.tone[c].set_freq(self.sr, 1200.0);
        }
        let lat = self.lat;
        let f = |v: f64| burn(kind, v + bias) - burn(kind, bias);
        for i in 0..l.len() {
            let d = self.dr.next(d_t);
            let o = self.out.next(o_t);
            let wet = self.mix.next(m_t);
            for c in 0..2 {
                let io = if c == 0 { &mut *l } else { &mut *r };
                let x = io[i] as f64;
                let mut y = self.dc[c].process(self.os[c].run(x * d, 2, &f));
                let lp = self.tone[c].process(y);
                let hi = y - lp;
                y = if tone >= 0.0 { y + tone * hi } else { lp + (1.0 + tone) * hi };
                // Dry path delayed to match the oversampler, so Mix never combs.
                let dry = {
                    self.dry[c].push(x as f32);
                    if lat <= 0 { x as f32 } else { self.dry[c].at((lat + 1) as usize) }
                };
                io[i] = (dry as f64 * (1.0 - wet) + y * o * wet) as f32;
            }
        }
    }
}

#[cfg(test)]
mod burn_tests {
    use super::*;

    #[test]
    fn drive_saturates_and_mix_is_a_blend() {
        let mut b = Burn::default();
        b.set_sample_rate(48000.0);
        let mut l = vec![0.5f32; 64];
        let mut r = vec![-0.5f32; 64];
        b.process(&mut l, &mut r, 2, 0.0, 0.0, 12.0, 0.0, 1.0);
        // A hard clipper in the 4x domain overshoots a little once the half-band decimates.
        assert!(l.iter().all(|v| v.abs() < 1.35), "clipped: {l:?}");
        assert!(l[40].abs() > 0.5, "still passes signal: {}", l[40]);

        let mut b = Burn::default();
        b.set_sample_rate(48000.0);
        let mut l = vec![0.25f32; 64];
        let mut r = vec![0.25f32; 64];
        b.process(&mut l, &mut r, 0, 0.0, 0.0, 0.0, 0.0, 0.0);
        // mix 0: dry only (after the smoother settles, the value is the input)
        assert!((l[63] - 0.25).abs() < 0.02, "{}", l[63]);
    }
}

/// A stereo-linked peak compressor with a soft knee (DS Studio's own).
#[derive(Clone, Debug)]
pub struct Compressor {
    env: f64,
    atk: f64,
    rel: f64,
    sr: f64,
}

impl Default for Compressor {
    fn default() -> Self {
        Self { env: 0.0, atk: 0.995, rel: 0.9999, sr: 48000.0 }
    }
}

impl Compressor {
    pub fn set_sample_rate(&mut self, sr: f64) {
        self.sr = sr;
        self.set_times(10.0, 100.0);
        self.reset();
    }

    pub fn set_times(&mut self, attack_ms: f64, release_ms: f64) {
        self.atk = (-1.0 / (attack_ms * 0.001 * self.sr).max(1.0)).exp();
        self.rel = (-1.0 / (release_ms * 0.001 * self.sr).max(1.0)).exp();
    }

    pub fn reset(&mut self) {
        self.env = 0.0;
    }

    /// `threshold_db`, `ratio`, `knee_db`, `makeup_db`; `mix` 0..1.
    #[allow(clippy::too_many_arguments)]
    pub fn process(
        &mut self,
        l: &mut [f32],
        r: &mut [f32],
        threshold_db: f64,
        ratio: f64,
        attack_ms: f64,
        release_ms: f64,
        knee_db: f64,
        makeup_db: f64,
        mix: f64,
    ) {
        self.set_times(attack_ms, release_ms);
        let ratio = ratio.max(1.0);
        let makeup = 10f64.powf(makeup_db / 20.0);
        let knee = knee_db.max(0.0);
        for i in 0..l.len() {
            let level = (l[i] as f64).abs().max((r[i] as f64).abs());
            let coef = if level > self.env { self.atk } else { self.rel };
            self.env = level + (self.env - level) * coef;
            let db = if self.env > 1e-9 { 20.0 * self.env.log10() } else { -120.0 };
            let over = db - threshold_db;
            let gr_db = if knee > 0.0 && over.abs() * 2.0 <= knee {
                (1.0 / ratio - 1.0) * over * over / (2.0 * knee)
            } else if over > knee / 2.0 {
                (1.0 / ratio - 1.0) * over
            } else {
                0.0
            };
            let g = 10f64.powf(gr_db / 20.0) * makeup;
            let (dl, dr) = (l[i] as f64, r[i] as f64);
            l[i] = (dl * (1.0 - mix) + dl * g * mix) as f32;
            r[i] = (dr * (1.0 - mix) + dr * g * mix) as f32;
        }
    }
}

#[cfg(test)]
mod compressor_tests {
    use super::*;

    #[test]
    fn quiet_signal_passes_loud_signal_is_tamed() {
        let mut c = Compressor::default();
        c.set_sample_rate(48000.0);
        let mut quiet = vec![0.05f32; 4800];
        let mut qr = quiet.clone();
        c.process(&mut quiet, &mut qr, -20.0, 4.0, 10.0, 100.0, 6.0, 0.0, 1.0);
        assert!((quiet[4799] - 0.05).abs() < 0.002, "{}", quiet[4799]);

        let mut c = Compressor::default();
        c.set_sample_rate(48000.0);
        let mut loud = vec![0.8f32; 4800];
        let mut lr = loud.clone();
        c.process(&mut loud, &mut lr, -20.0, 4.0, 10.0, 100.0, 6.0, 0.0, 1.0);
        assert!(loud[4799] < 0.5, "expected gain reduction, got {}", loud[4799]);
    }
}

/// Mid/side stereo width (DS Studio's own): 1.0 keeps the image, 0 is mono, 2 doubles the sides.
#[derive(Clone, Copy, Debug, Default)]
pub struct Width;

impl Width {
    pub fn process(&mut self, l: &mut [f32], r: &mut [f32], width: f64, mix: f64) {
        for i in 0..l.len() {
            let (a, b) = (l[i] as f64, r[i] as f64);
            let m = 0.5 * (a + b);
            let s = 0.5 * (a - b) * width;
            let (nl, nr) = (m + s, m - s);
            l[i] = (a * (1.0 - mix) + nl * mix) as f32;
            r[i] = (b * (1.0 - mix) + nr * mix) as f32;
        }
    }
}

#[cfg(test)]
mod width_tests {
    use super::*;

    #[test]
    fn width_zero_is_mono_and_two_widens() {
        let mut w = Width;
        let mut l = vec![1.0f32, 0.0];
        let mut r = vec![0.0f32, 1.0];
        w.process(&mut l, &mut r, 0.0, 1.0);
        assert!((l[0] - 0.5).abs() < 1e-6 && (r[0] - 0.5).abs() < 1e-6);

        let mut l = vec![1.0f32];
        let mut r = vec![0.0f32];
        w.process(&mut l, &mut r, 2.0, 1.0);
        assert!((l[0] - 1.5).abs() < 1e-6 && (r[0] + 0.5).abs() < 1e-6);
    }
}

/// A Freeverb-style stereo reverb (8 combs + 4 all-passes per side), DS Studio's own.
#[derive(Clone, Debug)]
pub struct Reverb {
    combs: Vec<(Vec<f32>, usize, f32)>,
    aps: Vec<(Vec<f32>, usize, f32)>,
    sr: f64,
}

const COMB_SIZES: [usize; 8] = [1116, 1188, 1277, 1356, 1422, 1491, 1557, 1617];
const AP_SIZES: [usize; 4] = [556, 441, 341, 225];
const SPREAD: usize = 23;

impl Default for Reverb {
    fn default() -> Self {
        Self { combs: Vec::new(), aps: Vec::new(), sr: 48000.0 }
    }
}

impl Reverb {
    pub fn set_sample_rate(&mut self, sr: f64) {
        self.sr = sr;
        let scale = sr / 44100.0;
        self.combs = COMB_SIZES
            .iter()
            .flat_map(|&n| {
                let len = ((n as f64) * scale) as usize;
                [0, SPREAD]
                    .iter()
                    .map(move |&s| (vec![0.0f32; len + s], 0usize, 0.0f32))
            })
            .collect();
        self.aps = AP_SIZES
            .iter()
            .flat_map(|&n| {
                let len = ((n as f64) * scale) as usize;
                [0, SPREAD]
                    .iter()
                    .map(move |&s| (vec![0.0f32; len + s], 0usize, 0.5f32))
            })
            .collect();
    }

    pub fn reset(&mut self) {
        for c in &mut self.combs {
            c.0.fill(0.0);
            c.1 = 0;
            c.2 = 0.0;
        }
        for a in &mut self.aps {
            a.0.fill(0.0);
            a.1 = 0;
        }
    }

    /// `room` 0..1 (comb feedback), `damp` 0..1 (damping), `width` 0..1, `mix` 0..1.
    pub fn process(&mut self, l: &mut [f32], r: &mut [f32], room: f64, damp: f64, width: f64, mix: f64) {
        if self.combs.is_empty() {
            self.set_sample_rate(self.sr);
        }
        let feedback = 0.7 + 0.28 * room.clamp(0.0, 1.0);
        let damp1 = damp.clamp(0.0, 1.0) * 0.4;
        let damp2 = 1.0 - damp1;
        let wet1 = width.clamp(0.0, 1.0);
        let wet2 = (1.0 - wet1) * 0.5;
        for i in 0..l.len() {
            let input = ((l[i] as f64) + (r[i] as f64)) * 0.015;
            for (ch, side) in [0usize, 1usize].into_iter().enumerate() {
                let base = ch;
                let mut acc = 0.0f64;
                for c in (base..self.combs.len()).step_by(2) {
                    let (buf, idx, filt) = &mut self.combs[c];
                    let y = buf[*idx];
                    *filt = (y * damp2 as f32) + (*filt * damp1 as f32);
                    buf[*idx] = input as f32 + (*filt) * feedback as f32;
                    *idx = (*idx + 1) % buf.len();
                    acc += y as f64;
                }
                for a in (side..self.aps.len()).step_by(2) {
                    let (buf, idx, fb) = &mut self.aps[a];
                    let buf_out = buf[*idx];
                    buf[*idx] = acc as f32 + buf_out * *fb;
                    *idx = (*idx + 1) % buf.len();
                    acc = buf_out as f64 - acc;
                }
                let wet = if side == 0 { acc } else { acc };
                let dry = if side == 0 { l[i] as f64 } else { r[i] as f64 };
                let out = dry * (1.0 - mix) + (wet * wet1 + wet * wet2) * mix;
                if side == 0 {
                    l[i] = out as f32;
                } else {
                    r[i] = out as f32;
                }
            }
        }
    }
}

#[cfg(test)]
mod reverb_tests {
    use super::*;

    #[test]
    fn impulse_leaves_a_tail_and_decays() {
        let mut r = Reverb::default();
        r.set_sample_rate(48000.0);
        let mut l = vec![0.0f32; 48000];
        let mut right = vec![0.0f32; 48000];
        l[0] = 1.0;
        right[0] = 1.0;
        r.process(&mut l, &mut right, 0.8, 0.5, 1.0, 1.0);
        let tail: f32 = l[2000..4000].iter().map(|v| v.abs()).sum();
        let late: f32 = l[40000..44000].iter().map(|v| v.abs()).sum();
        assert!(tail > 0.01, "tail {tail}");
        assert!(late < tail, "decays: {late} vs {tail}");
    }
}
