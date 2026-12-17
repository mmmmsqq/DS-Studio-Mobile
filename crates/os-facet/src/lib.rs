//! SONFORM Facet (WTdusk, https://github.com/WTdusk/sonform-facet, AGPL-3.0-only) as a DS Studio plugin.
//!
//! A physically modelled six-string electric guitar: damped modal string synthesis, no samples. The original is a
//! Windows VST3/standalone JUCE plugin; its DSP engine (`FacetEngine.h`, `FacetModes.h`, `FacetSustain.h`,
//! `FacetSlideRub.h`, `FretboardState.h` in `src/facet/`) is standard C++ and is compiled here unchanged behind the
//! C ABI of [`facet_c.h`], `src/facet_c.cpp` carrying the parameter, note, controller and tone/level handling the
//! original's JUCE shell (`Plugin.cpp`) did. The editor is ported to os-ui ([`view`], [`editor`]): the upright
//! fingerboard you can pluck, its strings, and the original's light palette, in the host's card.
//!
//! Key switches are the engine's own (interpreted inside `FacetEngine::inputNote` / `on`): C-1/C#-1 hold legato,
//! B-1/C0/C#0 legato off/hammer/slide, D0/D#0/E0 sustain/palm mute/tapping, F0 auto string and F#0–B0 lock a
//! string, A-1/A#-1 strum down/up in strum mode.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use nih_plug::prelude::*;

#[cfg(feature = "editor")]
mod editor;
#[cfg(feature = "editor")]
mod view;

/// The engine (see `src/facet_c.h`).
#[repr(C)]
struct FacetShim {
    _private: [u8; 0],
}

unsafe extern "C" {
    fn facet_new(sample_rate: f32) -> *mut FacetShim;
    fn facet_free(f: *mut FacetShim);
    fn facet_prepare(f: *mut FacetShim, sample_rate: f32);
    fn facet_reset(f: *mut FacetShim);
    fn facet_set_params(f: *mut FacetShim, values: *const f32, count: i32);
    fn facet_note_on(f: *mut FacetShim, channel: i32, note: i32, velocity: f32);
    fn facet_note_off(f: *mut FacetShim, channel: i32, note: i32, velocity: f32);
    fn facet_cc(f: *mut FacetShim, channel: i32, cc: i32, value: i32);
    fn facet_pitch_bend(f: *mut FacetShim, channel: i32, value: i32);
    fn facet_all_sound_off(f: *mut FacetShim, channel: i32);
    fn facet_fret_on(f: *mut FacetShim, string: i32, fret: i32, velocity: f32);
    fn facet_fret_off(f: *mut FacetShim, string: i32, fret: i32);
    fn facet_tune(f: *mut FacetShim, note: i32, semitones: f32);
    fn facet_key_on(f: *mut FacetShim, channel: i32, note: i32, velocity: f32);
    fn facet_key_off(f: *mut FacetShim, channel: i32, note: i32, velocity: f32);
    fn facet_process(f: *mut FacetShim, left: *mut f32, right: *mut f32, frames: i32);
}

/// A fretboard pluck the editor asked for (drained on the audio thread).
#[derive(Clone, Copy, Debug)]
pub struct Pluck {
    pub string: i32,
    pub fret: i32,
    pub velocity: f32,
    pub down: bool,
}

/// What the editor and the audio thread share.
/// A keyboard note the editor pressed (drained on the audio thread).
#[derive(Clone, Copy, Debug)]
pub struct Note {
    pub note: i32,
    pub velocity: f32,
    pub down: bool,
    /// Honeydew change (DS Studio Mobile): a key switch key (HP / SL / SU / PM / TP / AU / S6…S1) rather than a
    /// note of the C1 … C9 range.
    pub keyswitch: bool,
}

pub struct Shared {
    pub rate: AtomicU32,
    plucks: Mutex<Vec<Pluck>>,
    notes: Mutex<Vec<Note>>,
    panic: AtomicBool,
}

impl Default for Shared {
    fn default() -> Self {
        Self {
            rate: AtomicU32::new(44_100),
            plucks: Mutex::new(Vec::new()),
            notes: Mutex::new(Vec::new()),
            panic: AtomicBool::new(false),
        }
    }
}

impl Shared {
    /// The editor's fretboard: a press or a release on a string/fret.
    pub fn push_pluck(&self, string: i32, fret: i32, velocity: f32, down: bool) {
        if let Ok(mut q) = self.plucks.lock() {
            q.push(Pluck { string, fret, velocity, down });
        }
    }

    /// The editor's on-screen keyboard: a note press or release (a note of the C1 … C9 range).
    pub fn push_note(&self, note: i32, velocity: f32, down: bool) {
        if let Ok(mut q) = self.notes.lock() {
            q.push(Note { note, velocity, down, keyswitch: false });
        }
    }

    /// The editor's on-screen keyboard: a key switch key (the engine's own key switches act on it; no note sounds).
    pub fn push_keyswitch(&self, note: i32, velocity: f32, down: bool) {
        if let Ok(mut q) = self.notes.lock() {
            q.push(Note { note, velocity, down, keyswitch: true });
        }
    }

    pub fn panic_pressed(&self) {
        self.panic.store(true, Ordering::Relaxed);
    }

    #[cfg(test)]
    pub(crate) fn take_notes(&self) -> Vec<Note> {
        self.notes.lock().map(|mut q| std::mem::take(&mut *q)).unwrap_or_default()
    }

    #[cfg(test)]
    pub(crate) fn take_plucks(&self) -> Vec<Pluck> {
        self.plucks.lock().map(|mut q| std::mem::take(&mut *q)).unwrap_or_default()
    }
}

/// The C parameter order (src/facet_c.h; FACET_PARAM_COUNT = 31).
const PARAMS: usize = 31;

fn f_param(name: &str, default: f32, min: f32, max: f32) -> FloatParam {
    FloatParam::new(name, default, FloatRange::Linear { min, max })
}

fn i_param(name: &str, default: i32, min: i32, max: i32) -> IntParam {
    IntParam::new(name, default, IntRange::Linear { min, max })
}

fn b_param(name: &str, default: bool) -> BoolParam {
    BoolParam::new(name, default)
}

/// The original's parameters (`Plugin.cpp`'s `parameters()`), ids and ranges kept.
#[derive(Params)]
pub struct FacetParams {
    #[id = "pickup"]
    pub pickup: FloatParam,
    #[id = "midiGuitar"]
    pub midi_guitar: BoolParam,
    #[id = "lowFirst"]
    pub low_first: BoolParam,
    #[id = "bendRange"]
    pub bend_range: IntParam,
    #[id = "slideTime"]
    pub slide_time: FloatParam,
    #[id = "strum"]
    pub strum: BoolParam,
    #[id = "strumTime"]
    pub strum_time: FloatParam,
    #[id = "mute"]
    pub mute: FloatParam,
    #[id = "volume"]
    pub volume: FloatParam,
    #[id = "tone"]
    pub tone: FloatParam,
    #[id = "handPos"]
    pub hand_pos: IntParam,
    #[id = "capoOn"]
    pub capo_on: BoolParam,
    #[id = "capoFret"]
    pub capo_fret: IntParam,
    #[id = "tune0"]
    pub tune0: IntParam,
    #[id = "tune1"]
    pub tune1: IntParam,
    #[id = "tune2"]
    pub tune2: IntParam,
    #[id = "tune3"]
    pub tune3: IntParam,
    #[id = "tune4"]
    pub tune4: IntParam,
    #[id = "tune5"]
    pub tune5: IntParam,
    #[id = "ccHandPos"]
    pub cc_hand_pos: IntParam,
    #[id = "ccMute"]
    pub cc_mute: IntParam,
    #[id = "ccVolume"]
    pub cc_volume: IntParam,
    #[id = "ccTone"]
    pub cc_tone: IntParam,
    #[id = "stringIntent"]
    pub string_intent: IntParam,
    #[id = "strumRange"]
    pub strum_range: IntParam,
    #[id = "mpe"]
    pub mpe: BoolParam,
    #[id = "mpeBendRange"]
    pub mpe_bend_range: IntParam,
    #[id = "mpeByString"]
    pub mpe_by_string: BoolParam,
    #[id = "guitarOrientation"]
    pub guitar_orientation: IntParam,
    #[id = "uiLanguage"]
    pub ui_language: IntParam,
    #[id = "guitarModel"]
    pub guitar_model: IntParam,
    /// The editor's pluck / keyboard velocity (DS Studio Mobile's addition: the original had none).
    #[id = "velocity"]
    pub velocity: FloatParam,
}

impl Default for FacetParams {
    fn default() -> Self {
        let tune = |n: i32| i_param(&format!("第 {n} 弦调弦"), 0, -5, 5);
        Self {
            pickup: f_param("拾音器", 0.0, 0.0, 1.0),
            midi_guitar: b_param("MIDI 吉他", false),
            low_first: b_param("MIDI 吉他：低弦优先", false),
            bend_range: i_param("弯音范围（半音）", 2, 1, 24),
            slide_time: f_param("滑音时间（毫秒）", 140.0, 40.0, 320.0),
            strum: b_param("扫弦模式", false),
            strum_time: f_param("扫弦时间（毫秒）", 32.0, 10.0, 90.0),
            mute: f_param("掌根闷音", 0.0, 0.0, 1.0),
            volume: f_param("吉他音量", 0.85, 0.0, 1.0),
            tone: f_param("吉他音色", 1.0, 0.0, 1.0),
            hand_pos: i_param("手位", 0, 0, 20),
            capo_on: b_param("实体变调夹", false),
            capo_fret: i_param("变调夹品位", 2, 1, 12),
            tune0: tune(6),
            tune1: tune(5),
            tune2: tune(4),
            tune3: tune(3),
            tune4: tune(2),
            tune5: tune(1),
            cc_hand_pos: i_param("手位 CC", 20, 0, 119),
            cc_mute: i_param("掌根闷音 CC", 1, 0, 119),
            cc_volume: i_param("音量 CC", 7, 0, 119),
            cc_tone: i_param("音色 CC", 74, 0, 119),
            string_intent: i_param("选弦方式（0 自动，1 优先旋律）", 0, 0, 1),
            strum_range: i_param("扫弦范围", 0, 0, 7),
            mpe: b_param("MPE", false),
            mpe_bend_range: i_param("MPE 弯音范围（半音）", 48, 1, 96),
            mpe_by_string: b_param("MPE 每弦独立", false),
            guitar_orientation: i_param("吉他朝向", 0, 0, 1),
            ui_language: i_param("界面语言", 0, 0, 1),
            guitar_model: i_param("吉他型号", 0, 0, 1),
            velocity: f_param("力度", 0.8, 0.0, 1.0),
        }
    }
}

impl FacetParams {
    /// The values in the C parameter order.
    fn values(&self) -> [f32; PARAMS] {
        let b = |v: bool| if v { 1.0 } else { 0.0 };
        [
            self.pickup.value(),
            b(self.midi_guitar.value()),
            b(self.low_first.value()),
            self.bend_range.value() as f32,
            self.slide_time.value(),
            b(self.strum.value()),
            self.strum_time.value(),
            self.mute.value(),
            self.volume.value(),
            self.tone.value(),
            self.hand_pos.value() as f32,
            b(self.capo_on.value()),
            self.capo_fret.value() as f32,
            self.tune0.value() as f32,
            self.tune1.value() as f32,
            self.tune2.value() as f32,
            self.tune3.value() as f32,
            self.tune4.value() as f32,
            self.tune5.value() as f32,
            self.cc_hand_pos.value() as f32,
            self.cc_mute.value() as f32,
            self.cc_volume.value() as f32,
            self.cc_tone.value() as f32,
            self.string_intent.value() as f32,
            self.strum_range.value() as f32,
            b(self.mpe.value()),
            self.mpe_bend_range.value() as f32,
            b(self.mpe_by_string.value()),
            self.guitar_orientation.value() as f32,
            self.ui_language.value() as f32,
            self.guitar_model.value() as f32,
        ]
    }
}

/// The engine behind an `unsafe impl Send` wrapper (the plugin must be Send; the engine is only touched on the
/// audio thread).
struct Shim(*mut FacetShim);
unsafe impl Send for Shim {}
impl Drop for Shim {
    fn drop(&mut self) {
        unsafe { facet_free(self.0) };
    }
}

pub struct Facet {
    params: Arc<FacetParams>,
    shared: Arc<Shared>,
    shim: Shim,
}

impl Default for Facet {
    fn default() -> Self {
        Self {
            params: Arc::new(FacetParams::default()),
            shared: Arc::new(Shared::default()),
            shim: Shim(unsafe { facet_new(44_100.0) }),
        }
    }
}

impl Facet {
    fn render(&self, out: &mut [&mut [f32]], from: usize, to: usize) {
        if to <= from || out.len() < 2 {
            return;
        }
        let (left, right) = out.split_at_mut(1);
        let frames = (to - from) as i32;
        unsafe {
            facet_process(
                self.shim.0,
                left[0][from..to].as_mut_ptr(),
                right[0][from..to].as_mut_ptr(),
                frames,
            );
        }
    }
}

impl Plugin for Facet {
    const NAME: &'static str = "Facet";
    const VENDOR: &'static str = "WTdusk";
    const URL: &'static str = "https://github.com/WTdusk/sonform-facet";
    const EMAIL: &'static str = "";
    const VERSION: &'static str = env!("CARGO_PKG_VERSION");

    const AUDIO_IO_LAYOUTS: &'static [AudioIOLayout] = &[AudioIOLayout {
        main_input_channels: None,
        main_output_channels: std::num::NonZeroU32::new(2),
        ..AudioIOLayout::const_default()
    }];
    const MIDI_INPUT: MidiConfig = MidiConfig::MidiCCs;
    const SAMPLE_ACCURATE_AUTOMATION: bool = false;

    type SysExMessage = ();
    type BackgroundTask = ();

    fn params(&self) -> Arc<dyn Params> {
        self.params.clone()
    }

    fn initialize(
        &mut self,
        _layout: &AudioIOLayout,
        config: &BufferConfig,
        _ctx: &mut impl InitContext<Self>,
    ) -> bool {
        self.shared.rate.store(config.sample_rate.round() as u32, Ordering::Relaxed);
        let values = self.params.values();
        unsafe {
            facet_set_params(self.shim.0, values.as_ptr(), values.len() as i32);
            facet_prepare(self.shim.0, config.sample_rate);
        }
        true
    }

    #[cfg(feature = "editor")]
    fn editor(&mut self, _async_executor: AsyncExecutor<Self>) -> Option<Box<dyn Editor>> {
        Some(Box::new(editor::FacetEditor::new(self.params.clone(), self.shared.clone())))
    }

    fn reset(&mut self) {
        unsafe { facet_reset(self.shim.0) };
    }

    fn process(
        &mut self,
        buffer: &mut Buffer,
        _aux: &mut AuxiliaryBuffers,
        ctx: &mut impl ProcessContext<Self>,
    ) -> ProcessStatus {
        let values = self.params.values();
        unsafe { facet_set_params(self.shim.0, values.as_ptr(), values.len() as i32) };
        let len = buffer.samples();
        let out = buffer.as_slice();
        for ch in out.iter_mut() {
            ch.fill(0.0);
        }
        if out.len() < 2 {
            return ProcessStatus::Normal;
        }
        let f = self.shim.0;
        if self.shared.panic.swap(false, Ordering::Relaxed) {
            for ch in 1..=16 {
                unsafe { facet_all_sound_off(f, ch) };
            }
        }
        if let Ok(mut q) = self.shared.plucks.try_lock() {
            for p in q.drain(..) {
                if p.down {
                    unsafe { facet_fret_on(f, p.string, p.fret, p.velocity) };
                } else {
                    unsafe { facet_fret_off(f, p.string, p.fret) };
                }
            }
        }
        if let Ok(mut q) = self.shared.notes.try_lock() {
            for n in q.drain(..) {
                match (n.keyswitch, n.down) {
                    (true, true) => unsafe { facet_key_on(f, 1, n.note, n.velocity) },
                    (true, false) => unsafe { facet_key_off(f, 1, n.note, n.velocity) },
                    (false, true) => unsafe { facet_note_on(f, 1, n.note, n.velocity) },
                    (false, false) => unsafe { facet_note_off(f, 1, n.note, n.velocity) },
                }
            }
        }
        let mut at = 0usize;
        while let Some(ev) = ctx.next_event() {
            let t = (ev.timing() as usize).min(len);
            if t > at {
                self.render(out, at, t);
                at = t;
            }
            match ev {
                NoteEvent::NoteOn { channel, note, velocity, .. } => unsafe {
                    facet_note_on(f, i32::from(channel) + 1, i32::from(note), velocity);
                },
                NoteEvent::NoteOff { channel, note, velocity, .. } => unsafe {
                    facet_note_off(f, i32::from(channel) + 1, i32::from(note), velocity);
                },
                NoteEvent::MidiPitchBend { channel, value, .. } => unsafe {
                    let v = (f64::from(value) * 16383.0).round().clamp(0.0, 16383.0) as i32;
                    facet_pitch_bend(f, i32::from(channel) + 1, v);
                },
                NoteEvent::MidiCC { channel, cc, value, .. } => {
                    let raw = (value * 127.0).round().clamp(0.0, 127.0) as i32;
                    unsafe { facet_cc(f, i32::from(channel) + 1, i32::from(cc), raw) };
                }
                // The host's slide notes come as a per-note tuning in semitones (CLAP note expression tuning).
                NoteEvent::PolyTuning { note, tuning, .. } => unsafe {
                    facet_tune(f, i32::from(note), tuning);
                },
                _ => {}
            }
        }
        if at < len {
            self.render(out, at, len);
        }
        ProcessStatus::Normal
    }
}

impl ClapPlugin for Facet {
    const CLAP_ID: &'static str = "org.wtdusk.facet";
    const CLAP_DESCRIPTION: Option<&'static str> = Some("SONFORM Facet: physically modelled electric guitar");
    const CLAP_MANUAL_URL: Option<&'static str> = None;
    const CLAP_SUPPORT_URL: Option<&'static str> = None;
    const CLAP_FEATURES: &'static [ClapFeature] =
        &[ClapFeature::Instrument, ClapFeature::Synthesizer, ClapFeature::Stereo];
}

impl Vst3Plugin for Facet {
    const VST3_CLASS_ID: [u8; 16] = *b"WTduskFacet00000";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] =
        &[Vst3SubCategory::Instrument, Vst3SubCategory::Generator];
}

#[cfg(not(feature = "linked"))]
nih_export_clap!(Facet);
os_plugkit::linked_clap_entry!(Facet);

#[cfg(test)]
mod tests {
    use super::*;

    /// The player page paints, carries its controls, and a press on the fingerboard names its string and fret.
    #[test]
    fn the_player_page_paints_and_names_its_hits() {
        use crate::view::{self, Model, Target, ViewState};
        struct Defaults;
        impl Model for Defaults {
            fn plain(&self, id: &str) -> f32 {
                match id {
                    "volume" => 0.85,
                    "tone" => 1.0,
                    "capoFret" => 2.0,
                    _ => 0.0,
                }
            }
            fn norm(&self, id: &str) -> f32 {
                self.plain(id).clamp(0.0, 1.0)
            }
            fn name(&self, id: &str) -> String {
                id.to_owned()
            }
            fn text(&self, id: &str) -> String {
                format!("{}", self.plain(id))
            }
        }
        let mut c = os_ui::Canvas::new(view::W as u32, view::H as u32, 1.0).unwrap();
        let st = ViewState::default();
        let hits = view::paint(&mut c, &Defaults, &st);
        for want in [
            Target::Pickup,
            Target::Volume,
            Target::Tone,
            Target::Capo,
            Target::Model,
            Target::Panic,
            Target::Velocity,
            Target::Labels,
        ] {
            assert!(hits.iter().any(|(t, _)| *t == want), "{want:?} is missing");
        }
        // The keyboard spans the key switches (the low notes) and the playable range: note 27 is PM, 28 is TP.
        assert_eq!(view::keyswitch_label(27, false), Some("PM"));
        assert_eq!(view::keyswitch_label(28, false), Some("TP"));
        assert_eq!(view::keyswitch_label(12, false), Some("HP*"));
        assert_eq!(view::keyswitch_label(12, true), Some("DN"));
        for note in 12..=35u8 {
            let (x, y) = view::key_center(&st, note).expect("a key for the key switch");
            assert_eq!(view::key_at(&st, x, y), Some(note), "note {note}");
        }
        // A press on the fingerboard names its string and fret.
        let x = (view::fret_y(2) + view::fret_y(3)) * 0.5;
        let y = view::string_x(0, x);
        assert_eq!(view::hit_fret(x, y), Some((0, 3)));
        assert!(view::on_fingerboard((x, y)));

        // The settings page lists every parameter as a slider, and both tabs are pressable.
        let mut st = ViewState { page: view::SETTINGS, ..ViewState::default() };
        st.page = view::SETTINGS;
        let mut c = os_ui::Canvas::new(view::W as u32, view::H as u32, 1.0).unwrap();
        let hits = view::paint(&mut c, &Defaults, &st);
        for id in view::SETTINGS_PARAMS {
            assert!(
                hits.iter().any(|(t, _)| *t == Target::Param(id)),
                "no slider for {id}"
            );
        }
        assert!(hits.iter().any(|(t, _)| *t == Target::Tab(view::PLAYER)));
        assert!(hits.iter().any(|(t, _)| *t == Target::Tab(view::SETTINGS)));
    }

    /// A press on the fingerboard asks the engine for a pluck (and the release for the off).
    #[test]
    fn a_fretboard_press_asks_for_a_pluck() {
        use crate::view;
        let shared = Arc::new(Shared::default());
        let mut logic = crate::editor::Logic::new(Arc::new(FacetParams::default()), shared.clone(), None);
        let mut c = os_ui::Canvas::new(view::W as u32, view::H as u32, 1.0).unwrap();
        logic.hits = logic.paint(&mut c);
        let x = (view::fret_y(2) + view::fret_y(3)) * 0.5;
        let y = view::string_x(0, x);
        logic.press(x, y);
        let plucks = shared.take_plucks();
        assert!(plucks.iter().any(|p| p.down && p.string == 0 && p.fret == 3), "{plucks:?}");
        // Dragging to the next fret slides: the old one is released and the new one plucked.
        let x2 = (view::fret_y(3) + view::fret_y(4)) * 0.5;
        logic.drag_to(x2, y);
        let plucks = shared.take_plucks();
        assert!(plucks.iter().any(|p| !p.down && p.fret == 3), "the old fret is released: {plucks:?}");
        assert!(plucks.iter().any(|p| p.down && p.fret == 4), "the new fret is plucked: {plucks:?}");
        logic.release();
        let plucks = shared.take_plucks();
        assert!(plucks.iter().any(|p| !p.down && p.fret == 4), "{plucks:?}");
    }

    /// A press on a key switch's key (the low octaves) sends that MIDI note to the engine.
    #[test]
    fn a_keyswitch_key_presses_its_note() {
        use crate::view;
        let shared = Arc::new(Shared::default());
        let mut logic = crate::editor::Logic::new(Arc::new(FacetParams::default()), shared.clone(), None);
        let st = view::ViewState::default();
        let mut c = os_ui::Canvas::new(view::W as u32, view::H as u32, 1.0).unwrap();
        logic.hits = logic.paint(&mut c);
        let (x, y) = view::key_center(&st, 27).expect("PM's key");
        logic.press(x, y);
        let notes = shared.take_notes();
        assert!(notes.iter().any(|n| n.down && n.note == 27), "palm mute pressed: {notes:?}");
        logic.release();
        let notes = shared.take_notes();
        assert!(notes.iter().any(|n| !n.down && n.note == 27), "{notes:?}");
    }

    /// Honeydew change (DS Studio Mobile): the guitar plays C1 … C9 (MIDI 24 … 120); a host note is a note even at a
    /// key switch's number, and the editor's key switch key still switches (the palm mute, 27, damps the next note).
    #[test]
    fn the_guitar_plays_c1_to_c9_and_a_host_note_is_not_a_keyswitch() {
        let values = Facet::default().params.values();
        let energy = |note: i32, keyswitch: Option<i32>| {
            let mut plugin = Facet::default();
            let f = plugin.shim.0;
            unsafe {
                facet_set_params(f, values.as_ptr(), values.len() as i32);
                facet_prepare(f, 48_000.0);
                if let Some(key) = keyswitch {
                    let _ = key;
                    facet_key_on(f, 1, 27, 0.8);
                    facet_key_off(f, 1, 27, 0.0);
                }
                facet_note_on(f, 1, note, 0.8);
            }
            let (mut left, mut right) = (vec![0.0f32; 24_000], vec![0.0f32; 24_000]);
            unsafe { facet_process(f, left.as_mut_ptr(), right.as_mut_ptr(), 24_000) };
            left.iter().map(|s| s * s).sum::<f32>()
        };
        for note in [24, 25, 27, 35, 60, 88, 100, 120] {
            let e = energy(note, None);
            assert!(e > 0.01, "note {note} sounds: {e}");
        }
        assert!(energy(23, None) < 1e-3, "below C1 is silent");
        assert!(energy(121, None) < 1e-3, "above C9 is silent");
        let plain = energy(60, None);
        let muted = energy(60, Some(27));
        assert!(muted < plain * 0.5, "key 27 is the palm mute: {plain} -> {muted}");
    }

    /// A per-note tuning (the host's slide note) bends the sounding string: an octave up doubles the pitch.
    #[test]
    fn a_tuning_bends_the_string() {
        fn crossings(s: &[f32]) -> usize {
            s.windows(2).filter(|w| (w[0] < 0.0) != (w[1] < 0.0)).count()
        }
        let mut plugin = Facet::default();
        let f = plugin.shim.0;
        let values = plugin.params.values();
        unsafe {
            facet_set_params(f, values.as_ptr(), values.len() as i32);
            facet_prepare(f, 48_000.0);
            facet_note_on(f, 1, 60, 0.8);
        }
        let n = 12_000;
        let mut left = vec![0.0f32; n];
        let mut right = vec![0.0f32; n];
        unsafe {
            facet_process(f, left.as_mut_ptr(), right.as_mut_ptr(), n as i32);
        }
        // The second window, without the tuning, is compared with the same note a semitone family: first the plain
        // decay, then the same again tuned an octave up from a fresh note.
        let plain = crossings(&left);
        let mut tuned_plugin = Facet::default();
        let g = tuned_plugin.shim.0;
        unsafe {
            facet_set_params(g, values.as_ptr(), values.len() as i32);
            facet_prepare(g, 48_000.0);
            facet_note_on(g, 1, 60, 0.8);
            facet_process(g, left.as_mut_ptr(), right.as_mut_ptr(), n as i32);
            facet_tune(g, 60, 12.0);
            facet_process(g, left.as_mut_ptr(), right.as_mut_ptr(), n as i32);
        }
        let tuned = crossings(&left);
        assert!(plain > 50, "the plain note sounds: {plain}");
        let ratio = tuned as f32 / plain as f32;
        assert!(ratio > 1.6 && ratio < 2.4, "an octave up: {plain} -> {tuned} ({ratio})");
    }

    /// The engine renders a plucked note (a stereo DI signal) through the shim.
    #[test]
    fn a_pluck_makes_sound() {
        let mut plugin = Facet::default();
        let values = plugin.params.values();
        let f = plugin.shim.0;
        unsafe {
            facet_set_params(f, values.as_ptr(), values.len() as i32);
            facet_prepare(f, 48_000.0);
            facet_note_on(f, 1, 60, 0.8);
        }
        let (mut left, mut right) = (vec![0.0f32; 48_000], vec![0.0f32; 48_000]);
        unsafe {
            facet_process(f, left.as_mut_ptr(), right.as_mut_ptr(), 48_000);
        }
        let energy: f32 = left.iter().map(|s| s * s).sum();
        assert!(energy > 1.0, "the note sounds: {energy}");
        for (l, r) in left.iter().zip(&right) {
            assert!(l.is_finite() && (l - r).abs() < 1e-6, "a mono DI signal: {l} {r}");
        }
    }
}
