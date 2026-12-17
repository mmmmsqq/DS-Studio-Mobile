// SONFORM Facet's C++ engine behind a plain C ABI (DS Studio Mobile port).
// The engine headers (src/facet/, WTdusk, AGPL-3.0) are pure standard C++; this shim carries the parameter
// handling, the note/CC routing and the tone/level post-filter that the original's JUCE shell (Plugin.cpp) did.
#ifndef FACET_C_H
#define FACET_C_H

#ifdef __cplusplus
extern "C" {
#endif

typedef struct FacetShim FacetShim;

/// The parameters, in this order (the original's saved order; see src/lib.rs for the names and ranges).
enum {
    FACET_PICKUP = 0,
    FACET_MIDI_GUITAR,
    FACET_LOW_FIRST,
    FACET_BEND_RANGE,
    FACET_SLIDE_TIME,
    FACET_STRUM,
    FACET_STRUM_TIME,
    FACET_MUTE,
    FACET_VOLUME,
    FACET_TONE,
    FACET_HAND_POS,
    FACET_CAPO_ON,
    FACET_CAPO_FRET,
    FACET_TUNE0,
    FACET_TUNE1,
    FACET_TUNE2,
    FACET_TUNE3,
    FACET_TUNE4,
    FACET_TUNE5,
    FACET_CC_HAND,
    FACET_CC_MUTE,
    FACET_CC_VOLUME,
    FACET_CC_TONE,
    FACET_STRING_INTENT,
    FACET_STRUM_RANGE,
    FACET_MPE,
    FACET_MPE_BEND_RANGE,
    FACET_MPE_BY_STRING,
    FACET_GUITAR_ORIENTATION,
    FACET_UI_LANGUAGE,
    FACET_GUITAR_MODEL,
    FACET_PARAM_COUNT
};

FacetShim *facet_new(float sample_rate);
void facet_free(FacetShim *f);
/// A new sample rate (prepare): the engine and the smoothers, from the values last set.
void facet_prepare(FacetShim *f, float sample_rate);
/// Silence: voices, strum holds and the tone filter's memory.
void facet_reset(FacetShim *f);
/// The parameter values (FACET_PARAM_COUNT floats, the order above). Applied on the next block.
void facet_set_params(FacetShim *f, const float *values, int count);

/// MIDI (channel 1..16, velocity 0..1, CC 0..127, pitch bend 0..16383).
void facet_note_on(FacetShim *f, int channel, int note, float velocity);
void facet_note_off(FacetShim *f, int channel, int note, float velocity);
void facet_cc(FacetShim *f, int channel, int cc, int value);

/// A key switch note (the editor's on-screen HP / SL / SU / PM / TP / AU / S6…S1 keys): the engine's own key
/// switches act on `note` at this channel as the original's MIDI note would; no note sounds.
void facet_key_on(FacetShim *f, int channel, int note, float velocity);
void facet_key_off(FacetShim *f, int channel, int note, float velocity);
void facet_pitch_bend(FacetShim *f, int channel, int value);
void facet_all_notes_off(FacetShim *f, int channel);
void facet_all_sound_off(FacetShim *f, int channel);

/// The fretboard's own plucks (the editor's): string 0..6 (0 = the lowest, 6th), fret 0..24, velocity 0..1.
/// These address the string directly (the original's onFretPluck / onFretRelease), bypassing keyswitches.
void facet_fret_on(FacetShim *f, int string, int fret, float velocity);
void facet_fret_off(FacetShim *f, int string, int fret);

/// A note's pitch offset in semitones (the host's slide notes, a per-note tuning): every voice playing `note` bends
/// by it, 0 returns it to its own pitch (the original's `setMpeZoneExpression`/`updateMpeExpression` bend).
void facet_tune(FacetShim *f, int note, float semitones);

/// Renders `frames` samples of the mono DI signal into `left` and `right` (both; an output with one channel
/// passes `right` null).
void facet_process(FacetShim *f, float *left, float *right, int frames);

#ifdef __cplusplus
}
#endif

#endif
