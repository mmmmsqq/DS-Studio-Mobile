// The Facet engine behind facet_c.h: the parameter handling, note/CC routing and tone/level post-filter of
// WTdusk's Plugin.cpp, without JUCE. See src/facet/ for the original engine headers (AGPL-3.0).
#include "facet_c.h"

#include <algorithm>
#include <cmath>
#include <cstring>

#include "facet/FacetEngine.h"

namespace {

/// A linear ramp, as JUCE's SmoothedValue (DS Studio's own: a handful of lines).
struct Smoothed {
    double current = 0.0, target = 0.0, step = 0.0;
    int remaining = 0, ramp = 1;
    void reset(double sample_rate, double seconds, double initial)
    {
        ramp = std::max(1, static_cast<int>(std::lround(sample_rate * seconds)));
        current = target = initial;
        remaining = 0;
        step = 0.0;
    }
    void set_target(double value)
    {
        if (value == target) return;
        target = value;
        remaining = ramp;
        step = (value - current) / ramp;
    }
    double next()
    {
        if (remaining <= 0) {
            current = target;
            return current;
        }
        current += step;
        if (--remaining <= 0) {
            current = target;
            remaining = 0;
        }
        return current;
    }
};

int rounded(float value) { return static_cast<int>(std::lround(value)); }

}  // namespace

struct FacetShim {
    FacetEngine guitar;
    double sample_rate = 44100.0;
    float p[FACET_PARAM_COUNT] = {};
    float applied[FACET_PARAM_COUNT] = {};
    bool have_applied = false;
    Smoothed volume, tone, pickup;
    double tone_state = 0.0, tone_alpha = 0.0;
    float last_tone = -1.f;
    // The configurable CCs' last values (-1 = none; the host's parameter takes over while a CC is unmapped or
    // has not arrived). CC 121 resets them.
    float cc_hand = -1.f, cc_mute = -1.f, cc_volume = -1.f, cc_tone = -1.f;
};

extern "C" {

FacetShim *facet_new(float sample_rate)
{
    auto *f = new FacetShim();
    facet_prepare(f, sample_rate);
    return f;
}

void facet_free(FacetShim *f) { delete f; }

void facet_prepare(FacetShim *f, float sample_rate)
{
    if (!f) return;
    f->sample_rate = sample_rate > 0.f && std::isfinite(sample_rate) ? sample_rate : 44100.0;
    f->guitar.prepare(f->sample_rate);
    f->volume.reset(f->sample_rate, 0.015, f->p[FACET_VOLUME]);
    f->tone.reset(f->sample_rate, 0.02, f->p[FACET_TONE]);
    f->pickup.reset(f->sample_rate, 0.02, f->p[FACET_PICKUP]);
    f->tone_state = 0.0;
    f->tone_alpha = 0.0;
    f->last_tone = -1.f;
    f->have_applied = false;
}

void facet_reset(FacetShim *f)
{
    if (!f) return;
    f->guitar.reset();
    f->tone_state = 0.0;
    f->last_tone = -1.f;
}

void facet_set_params(FacetShim *f, const float *values, int count)
{
    if (!f || !values) return;
    const int n = std::min(count, static_cast<int>(FACET_PARAM_COUNT));
    for (int i = 0; i < n; ++i)
        f->p[i] = std::isfinite(values[i]) ? values[i] : 0.f;
}

/// Applies the parameters that changed since the last block, as Plugin.cpp's update does.
static void apply_params(FacetShim *f)
{
    FacetEngine &g = f->guitar;
    const float *p = f->p;
    float *a = f->applied;
    auto changed = [&](int i) { return !f->have_applied || p[i] != a[i]; };
    for (int s = 0; s < 6; ++s) {
        const int i = FACET_TUNE0 + s;
        if (changed(i)) g.setStringTuning(s, FacetEngine::open[s] + rounded(p[i]));
    }
    if (changed(FACET_CAPO_ON) || changed(FACET_CAPO_FRET)) {
        const int capo = p[FACET_CAPO_ON] >= 0.5f ? std::clamp(rounded(p[FACET_CAPO_FRET]), 1, 12) : 0;
        g.setCapo(capo);
    }
    if (changed(FACET_BEND_RANGE)) g.setBendRange(rounded(p[FACET_BEND_RANGE]));
    const bool guitar_mode = p[FACET_MIDI_GUITAR] >= 0.5f;
    if (changed(FACET_MIDI_GUITAR) || changed(FACET_STRING_INTENT))
        g.setMelodyFirst(!guitar_mode && p[FACET_STRING_INTENT] >= 0.5f);
    if (changed(FACET_MIDI_GUITAR) || changed(FACET_STRUM) || changed(FACET_STRUM_TIME)
        || changed(FACET_STRUM_RANGE)) {
        const bool strum = !guitar_mode && p[FACET_STRUM] >= 0.5f;
        if (strum != g.isStrumming()) {
            for (int ch = 1; ch <= 16; ++ch) g.silence(ch);
        }
        g.setStrum(strum, p[FACET_STRUM_TIME], rounded(p[FACET_STRUM_RANGE]));
    }
    if (changed(FACET_GUITAR_MODEL)) g.setLegacySustain(rounded(p[FACET_GUITAR_MODEL]) == 1);
    if (changed(FACET_SLIDE_TIME)) {
        const int base = g.baseLegatoMode();
        if (base >= 2) g.setLegatoMode(base, p[FACET_SLIDE_TIME]);
    }
    // The hand position, palm mute, volume and tone follow their CC while that CC is mapped and has arrived.
    g.setHandPosition(rounded(
        (p[FACET_CC_HAND] > 0.f && f->cc_hand >= 0.f) ? f->cc_hand * 20.f : p[FACET_HAND_POS]));
    g.setMute((p[FACET_CC_MUTE] > 0.f && f->cc_mute >= 0.f) ? f->cc_mute : p[FACET_MUTE]);
    f->volume.set_target((p[FACET_CC_VOLUME] > 0.f && f->cc_volume >= 0.f) ? f->cc_volume : p[FACET_VOLUME]);
    f->tone.set_target((p[FACET_CC_TONE] > 0.f && f->cc_tone >= 0.f) ? f->cc_tone : p[FACET_TONE]);
    f->pickup.set_target(p[FACET_PICKUP]);
    for (int i = 0; i < FACET_PARAM_COUNT; ++i) a[i] = p[i];
    f->have_applied = true;
}

void facet_note_on(FacetShim *f, int channel, int note, float velocity)
{
    if (!f) return;
    apply_params(f);
    const bool guitar_mode = f->p[FACET_MIDI_GUITAR] >= 0.5f;
    const bool low_first = f->p[FACET_LOW_FIRST] >= 0.5f;
    // Honeydew change (DS Studio Mobile): a note from the host (the piano roll) is a note of the C1 … C9 range, not
    // a key switch: the key switches (12, 13, 21 … 35, 120) are the editor's on-screen keys, `facet_key_on`.
    f->guitar.inputNote(channel, note, velocity, guitar_mode, low_first, false);
}

void facet_note_off(FacetShim *f, int channel, int note, float velocity)
{
    if (!f) return;
    f->guitar.off(channel, note, velocity, false);
}

void facet_key_on(FacetShim *f, int channel, int note, float velocity)
{
    if (!f) return;
    apply_params(f);
    const bool guitar_mode = f->p[FACET_MIDI_GUITAR] >= 0.5f;
    const bool low_first = f->p[FACET_LOW_FIRST] >= 0.5f;
    f->guitar.inputNote(channel, note, velocity, guitar_mode, low_first, true);
}

void facet_key_off(FacetShim *f, int channel, int note, float velocity)
{
    if (!f) return;
    // interpretKeyswitch: the hold-legato keys (C-1 / C#-1) release here too; other keyswitches match no voice.
    f->guitar.off(channel, note, velocity, true);
}

void facet_cc(FacetShim *f, int channel, int cc, int value)
{
    if (!f) return;
    FacetEngine &g = f->guitar;
    const float norm = static_cast<float>(value) / 127.f;
    // The configurable CCs (0 = off): map them to the hand position, palm mute, volume and tone, as the original.
    const int hand_cc = rounded(f->p[FACET_CC_HAND]);
    const int mute_cc = rounded(f->p[FACET_CC_MUTE]);
    const int vol_cc = rounded(f->p[FACET_CC_VOLUME]);
    const int tone_cc = rounded(f->p[FACET_CC_TONE]);
    if (hand_cc > 0 && cc == hand_cc) {
        f->cc_hand = norm;
        g.setHandPosition(rounded(norm * 20.f));
    } else if (mute_cc > 0 && cc == mute_cc) {
        f->cc_mute = norm;
        g.setMute(norm);
    } else if (vol_cc > 0 && cc == vol_cc) {
        f->cc_volume = norm;
        f->volume.set_target(norm);
    } else if (tone_cc > 0 && cc == tone_cc) {
        f->cc_tone = norm;
        f->tone.set_target(norm);
    } else if (cc == 120) {
        g.off(channel, -1);
        g.silence(channel);
    } else if (cc == 123) {
        g.off(channel, -1);
    } else if (cc == 121) {
        g.pitchWheel(channel, 8192);
        g.setSustainPedal(channel, false);
        g.releaseLegatoHolds(channel);
        // The host's parameter values take over again.
        f->cc_hand = f->cc_mute = f->cc_volume = f->cc_tone = -1.f;
    } else if (cc == 64) {
        g.setSustainPedal(channel, value >= 64);
    }
}

void facet_pitch_bend(FacetShim *f, int channel, int value)
{
    if (!f) return;
    f->guitar.pitchWheel(channel, std::clamp(value, 0, 16383));
}

void facet_all_notes_off(FacetShim *f, int channel)
{
    if (!f) return;
    f->guitar.off(channel, -1);
}

void facet_all_sound_off(FacetShim *f, int channel)
{
    if (!f) return;
    f->guitar.silence(channel);
}

void facet_fret_on(FacetShim *f, int string, int fret, float velocity)
{
    if (!f) return;
    apply_params(f);
    if (string < 0 || string >= 6 || fret < 0 || fret > 24) return;
    const int note = f->guitar.stringOpenMidi(string) + fret;
    f->guitar.on(1, note, velocity, string, false);
}

void facet_fret_off(FacetShim *f, int string, int fret)
{
    if (!f) return;
    if (string < 0 || string >= 6 || fret < 0 || fret > 24) return;
    const int note = f->guitar.stringOpenMidi(string) + fret;
    f->guitar.off(1, note, 0.f, false);
}

void facet_tune(FacetShim *f, int note, float semitones)
{
    if (!f) return;
    f->guitar.tuneNote(note, semitones);
}

void facet_process(FacetShim *f, float *left, float *right, int frames)
{
    if (!f || frames <= 0 || (!left && !right)) return;
    apply_params(f);
    const double sr = f->sample_rate;
    for (int i = 0; i < frames; ++i) {
        const double x = f->guitar.tick(static_cast<float>(f->pickup.next()));
        const float vol = static_cast<float>(f->volume.next());
        const float ton = static_cast<float>(f->tone.next());
        if (ton != f->last_tone) {
            const double cutoff = 650.0 * std::pow(21.5, static_cast<double>(ton));
            f->tone_alpha = 1.0 - std::exp(-6.283185307179586 * std::min(cutoff, sr * 0.44) / sr);
            f->last_tone = ton;
        }
        f->tone_state += f->tone_alpha * (x - f->tone_state);
        const float out = static_cast<float>(f->tone_state) * vol;
        if (left) left[i] = out;
        if (right) right[i] = out;
    }
}

}  // extern "C"
