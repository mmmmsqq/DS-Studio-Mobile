// DS CLAP shell: exposes Gridline's packs as CLAP plugins, no editor (host draws
// the generic parameter view). One plugin per catalogue entry, id "org.openstudio.ds-<type>".
#include "clap/clap.h"
#include <algorithm>
#include <cstring>
#include <memory>
#include <string>
#include <vector>
#include <cstdio>
#include <fcntl.h>
#include <signal.h>
#include <unistd.h>
#include <unwind.h>
#include <dlfcn.h>
#include "core/PluginInfo.h"
#include "engine/Effects.h"
#include "engine/Sample.h"
#include "engine/Generators.h"
#include "engine/Program.h"
#include "packs/Packs.h"

using namespace gl;

// The editor (ds_ui.cpp, same .so) shares the loaded sample path / zone map with the audio side.
extern "C" const char* ds_peek_data();

namespace {

// ---- crash logging (temporary, for diagnosing the add-plugin crash) ----
// Writes the faulting signal, address and an unwound backtrace to a file the
// proot host can read, then re-raises the signal. Async-signal-safe enough for a
// crash path (snprintf is the only non-trivial call, accepted at crash time).
struct BtState {
  void** cur;
  void** end;
};
static _Unwind_Reason_Code btCb(struct _Unwind_Context* ctx, void* arg) {
  BtState* st = static_cast<BtState*>(arg);
  uintptr_t pc = _Unwind_GetIP(ctx);
  if (pc && st->cur != st->end) *st->cur++ = reinterpret_cast<void*>(pc);
  return _URC_NO_REASON;
}
static void dsCrash(int sig, siginfo_t* info, void* ctx) {
  int fd = ::open("/sdcard/Download/DSH-Go/ds-crash.log", O_WRONLY | O_CREAT | O_APPEND, 0666);
  if (fd >= 0) {
    char buf[16384];
    int n = snprintf(buf, sizeof(buf), "=== ds_gridline crash ===\nsignal=%d addr=%p\n", sig, info->si_addr);
    // 1. The unwind path (the exception propagation frames leading to abort).
    void* stack[64];
    BtState st = {stack, stack + 64};
    _Unwind_Backtrace(btCb, &st);
    n += snprintf(buf + n, sizeof(buf) - n, "--- unwind ---\n");
    for (size_t i = 0; i < static_cast<size_t>(st.cur - stack) && n < static_cast<int>(sizeof(buf)) - 96; ++i) {
      const char* base_name = "";
      const char* sym = "";
      void* off = stack[i];
      Dl_info di{};
      if (::dladdr(stack[i], &di)) {
        base_name = di.dli_fname ? di.dli_fname : "";
        sym = di.dli_sname ? di.dli_sname : "";
        if (di.dli_fbase) off = reinterpret_cast<void*>(reinterpret_cast<uintptr_t>(stack[i]) - reinterpret_cast<uintptr_t>(di.dli_fbase));
      }
      n += snprintf(buf + n, sizeof(buf) - n, "  #%02zu %p %s+%p %s\n", i, stack[i], base_name, off, sym);
    }
    // 2. The raw frame-pointer chain (aarch64 x29), which also reaches the throw
    //    site and its caller that the exception unwinder has already unwound past.
    n += snprintf(buf + n, sizeof(buf) - n, "--- fp chain ---\n");
    if (ctx) {
      ucontext_t* uc = static_cast<ucontext_t*>(ctx);
      uintptr_t* fp = reinterpret_cast<uintptr_t*>(uc->uc_mcontext.regs[29]);  // x29 = frame pointer
      for (int i = 0; i < 64 && fp && n < static_cast<int>(sizeof(buf)) - 96; ++i) {
        uintptr_t pc = fp[1];       // saved LR (return address)
        uintptr_t next = fp[0];     // caller's frame pointer
        if (pc) n += snprintf(buf + n, sizeof(buf) - n, "  #%02d %p\n", i, reinterpret_cast<void*>(pc));
        if (next <= reinterpret_cast<uintptr_t>(fp) || next & 7) break;  // invalid / cycles
        fp = reinterpret_cast<uintptr_t*>(next);
      }
    }
    (void)!::write(fd, buf, static_cast<size_t>(n));
    ::close(fd);
  }
  ::signal(sig, SIG_DFL);
  ::raise(sig);
  ::_exit(1);
}
static void installCrashHandler() {
  static bool done = false;
  if (done) return;
  done = true;
  struct sigaction sa{};
  sa.sa_sigaction = dsCrash;
  sa.sa_flags = SA_SIGINFO;
  ::sigaction(SIGSEGV, &sa, nullptr);
  ::sigaction(SIGABRT, &sa, nullptr);
  ::sigaction(SIGBUS, &sa, nullptr);
  ::sigaction(SIGFPE, &sa, nullptr);
}

// Gridline's mini pack gives its 35 compact effects one category ("Gridline Suite Mini"); its own
// source groups them (utility / tone / dynamics / drive / pitch / motion / time) — use those group
// names, which is what a browser needs to tell them apart.
const char* miniGroup(const std::string& type) {
  static const struct {
    const char* t;
    const char* g;
  } k[] = {
      {"minitrim", "Utility"},   {"minibreadth", "Utility"}, {"miniskew", "Utility"},
      {"miniweave", "Utility"},  {"minibands", "Filter"},      {"minisieve", "Filter"},
      {"minirungs", "Filter"},     {"miniscorch", "Filter"},     {"minivowel", "Filter"},
      {"minitines", "Filter"},     {"minichime", "Filter"},      {"minipress", "Dynamics"},
      {"miniceiling", "Dynamics"}, {"minishear", "Dynamics"}, {"minipack", "Dynamics"},
      {"minispan", "Dynamics"},  {"minilatch", "Dynamics"},  {"minipunch", "Dynamics"},
      {"miniburn", "Distortion"},     {"minibend", "Distortion"},      {"miniwarp", "Distortion"},
      {"minicrumble", "Distortion"},  {"miniclang", "Distortion"},     {"minislide", "Pitch"},
      {"miniinterval", "Pitch"}, {"minidouble", "Modulation"},   {"minicrowd", "Modulation"},
      {"minijet", "Modulation"},     {"miniorbit", "Modulation"},    {"miniecho", "Delay & reverb"},
      {"minivolley", "Delay & reverb"},    {"minivault", "Delay & reverb"},      {"minirewind", "Delay & reverb"},
      {"minihalt", "Delay & reverb"},      {"minipulse", "Delay & reverb"},
  };
  for (const auto& e : k)
    if (type == std::string("gl.") + e.t) return e.g;
  return nullptr;
}

const std::vector<PluginInfo>& catalog() { return pluginCatalog(); }

struct Desc {
  size_t catalogIndex = 0;
  std::string id;
  std::string name;
  std::string category;
  std::vector<const char*> features;
  clap_plugin_descriptor_t d{};
};

const std::vector<Desc>& descs() {
  static std::vector<Desc> v = [] {
    std::vector<Desc> v;
    v.reserve(catalog().size());
    for (size_t idx = 0; idx < catalog().size(); ++idx) {
      const PluginInfo& info = catalog()[idx];
      if (info.hidden) continue;
      if (info.kind == PluginKind::NoteFx) continue;
      Desc d;
      d.catalogIndex = idx;
      std::string t = info.type;
      if (t.rfind("gl.", 0) == 0) t = t.substr(3);
      d.id = "org.openstudio.ds-" + t;
      d.name = "DS " + info.name;
      d.features.push_back(info.kind == PluginKind::Generator ? CLAP_PLUGIN_FEATURE_INSTRUMENT
                                                              : CLAP_PLUGIN_FEATURE_AUDIO_EFFECT);
      d.features.push_back(CLAP_PLUGIN_FEATURE_STEREO);
      // The module browser groups the DS plugins by function: the Gridline catalogue's category
      // ("Dynamics", "EQ", "Filter", "Delay", "Reverb", "Modulation", "Sampler", "Synth", ...).
      std::string cat = info.category;
      if (cat == "Gridline Suite Mini")
        if (const char* g = miniGroup(info.type)) cat = g;
      d.category = "ds-category:" + cat;
      d.features.push_back(d.category.c_str());
      d.features.push_back(nullptr);
      d.d = clap_plugin_descriptor_t{CLAP_VERSION_INIT, d.id.c_str(), d.name.c_str(), "DS Studio",
                                     "https://github.com/lolitemaultes/Gridline", "", "", "0.7.9",
                                     info.kind == PluginKind::Generator ? "Instrument" : "Effect",
                                     d.features.data()};
      v.push_back(std::move(d));
      // The descriptor's pointers must point at the strings' final addresses: on libc++ short
      // strings live inside the string object, so a move would leave them dangling.
      Desc& back = v.back();
      back.d.id = back.id.c_str();
      back.d.name = back.name.c_str();
      back.d.vendor = "DS Studio";
      back.d.url = "https://github.com/lolitemaultes/Gridline";
      back.d.version = "0.7.9";
      back.d.description = info.kind == PluginKind::Generator ? "Instrument" : "Effect";
      // features[2] points at `category`, which has just moved too: re-aim it at the final string.
      back.features[2] = back.category.c_str();
      back.d.features = back.features.data();
    }
    return v;
  }();
  return v;
}

struct Inst {
  const PluginInfo* info;
  PluginState state;
  std::unique_ptr<Effect> effect;
  std::unique_ptr<Generator> generator;
  ProcessContext ctx{};
  ChannelAux aux{};
  /// The pack's prepared data (`packs::prepareAux`: tables, pictures, models, impulse responses…) is stale — the
  /// state (params / data) changed since it was built.
  bool auxDirty = true;
  /// The sample cache generation the aux was built at: a background decode finishes
  /// (generation changes), the aux is rebuilt so the samples it missed now load.
  uint64_t sampleGen = 0;
  /// The Gridline note id sounding on each key (a slide's tuning expression names the key, not the note).
  int keyNote[128] = {};
  /// The steady time of the last tuning expression (seconds), for the glide time to the next one.
  double lastTune = 0.0;
  clap_plugin_t plugin{};
};

Inst* self(const clap_plugin_t* p) { return static_cast<Inst*>(p->plugin_data); }

bool pluginInit(const clap_plugin_t*) { return true; }
void pluginDestroy(const clap_plugin_t* p) { delete self(p); }
bool pluginActivate(const clap_plugin_t* p, double sr, uint32_t, uint32_t) {
  Inst* i = self(p);
  i->ctx.sampleRate = sr > 0 ? sr : 44100.0;
  if (i->effect) i->effect->prepareHost(i->state, i->ctx.sampleRate);
  if (i->generator) i->generator->prepareHost(i->state, i->ctx.sampleRate);
  // The pack's prepared data (Plasma's model, the synths' tables, images, impulse responses…). Without it Plasma
  // crashes on its first note and the synths that read it are silent.
  gl::prepareChannelAux(i->state, i->aux);  // the pack's data, else the built-in sample instruments' (sample, kit, slices)
  i->auxDirty = false;
  return true;
}
void pluginDeactivate(const clap_plugin_t*) {}
bool pluginStart(const clap_plugin_t*) { return true; }
void pluginStop(const clap_plugin_t*) {}
void pluginReset(const clap_plugin_t* p) {
  Inst* i = self(p);
  if (i->effect) i->effect->reset();
  if (i->generator) i->generator->allNotesOff(0);
}

uint32_t paramsCount(const clap_plugin_t* p) { return (uint32_t)self(p)->info->params.size(); }
bool paramsInfo(const clap_plugin_t* p, uint32_t index, clap_param_info_t* info) {
  Inst* i = self(p);
  if (index >= i->info->params.size()) return false;
  const ParamDesc& pd = i->info->params[index];
  info->id = index;
  info->flags = CLAP_PARAM_IS_AUTOMATABLE;
  if (pd.kind == ParamKind::Toggle || pd.kind == ParamKind::Choice) info->flags |= CLAP_PARAM_IS_STEPPED;
  info->cookie = nullptr;
  strncpy(info->name, pd.name.c_str(), CLAP_NAME_SIZE - 1);
  info->name[CLAP_NAME_SIZE - 1] = 0;
  info->module[0] = 0;
  info->min_value = pd.min;
  info->max_value = pd.kind == ParamKind::Choice && !pd.choices.empty() ? (double)(pd.choices.size() - 1) : pd.max;
  info->default_value = pd.def;
  return true;
}
bool paramsValue(const clap_plugin_t* p, clap_id id, double* value) {
  Inst* i = self(p);
  if (id < 0 || (size_t)id >= i->state.params.size()) return false;
  *value = i->state.params[(size_t)id];
  return true;
}
bool paramsToText(const clap_plugin_t* p, clap_id id, double value, char* out, uint32_t size) {
  Inst* i = self(p);
  if (id < 0 || (size_t)id >= i->info->params.size()) return false;
  std::string s = i->info->params[(size_t)id].format(value);
  strncpy(out, s.c_str(), size - 1);
  out[size - 1] = 0;
  return true;
}
bool paramsFromText(const clap_plugin_t* p, clap_id id, const char* text, double* value) {
  Inst* i = self(p);
  if (id < 0 || (size_t)id >= i->info->params.size()) return false;
  *value = i->info->params[(size_t)id].clamp(atof(text));
  return true;
}
void paramsFlush(const clap_plugin_t* p, const clap_input_events_t* in, const clap_output_events_t*) {
  Inst* i = self(p);
  uint32_t n = in->size(in);
  for (uint32_t k = 0; k < n; ++k) {
    const clap_event_header_t* h = in->get(in, k);
    if (h->space_id == CLAP_CORE_EVENT_SPACE_ID && h->type == CLAP_EVENT_PARAM_VALUE) {
      const auto* ev = reinterpret_cast<const clap_event_param_value_t*>(h);
      if (ev->param_id >= 0 && (size_t)ev->param_id < i->state.params.size()) {
        i->state.params[(size_t)ev->param_id] = (float)ev->value;
        i->auxDirty = true;
      }
    }
  }
}

// A CLAP note's Gridline note id: its own when the host named it (os-clap gives ids to notes that need per-note
// modulation), else one per key, so a NOTE_OFF on the same key ends it.
uint32_t noteId(const clap_event_note_t* ev) {
  return ev->note_id >= 0 ? static_cast<uint32_t>(ev->note_id) : static_cast<uint32_t>(256 + ev->key);
}

// The block's CLAP events: the host's parameter changes (edits and automation — os-clap sends these in band in
// `in_events`, not only through `paramsFlush`), notes and MIDI for a generator, and the transport.
void applyEvents(Inst* i, const clap_process_t* proc, uint32_t n) {
  if (proc->transport) {
    const clap_event_transport_t* ev = proc->transport;
    i->ctx.playing = (ev->flags & CLAP_TRANSPORT_IS_PLAYING) != 0;
    if (ev->flags & CLAP_TRANSPORT_HAS_TEMPO)
      if (ev->tempo > 0.0) i->ctx.tempo = ev->tempo;
    if (ev->flags & CLAP_TRANSPORT_HAS_BEATS_TIMELINE)
      i->ctx.tick = static_cast<double>(ev->song_pos_beats) / static_cast<double>(CLAP_BEATTIME_FACTOR) * i->ctx.ppq;
    if (ev->flags & CLAP_TRANSPORT_HAS_TIME_SIGNATURE) {
      if (ev->tsig_num > 0) i->ctx.tsNum = ev->tsig_num;
      if (ev->tsig_denom > 0) i->ctx.tsDen = ev->tsig_denom;
    }
    i->ctx.looping = (ev->flags & CLAP_TRANSPORT_IS_LOOP_ACTIVE) != 0;
    if (i->ctx.looping) {
      i->ctx.loopStart = static_cast<double>(ev->loop_start_beats) / static_cast<double>(CLAP_BEATTIME_FACTOR) * i->ctx.ppq;
      i->ctx.loopEnd = static_cast<double>(ev->loop_end_beats) / static_cast<double>(CLAP_BEATTIME_FACTOR) * i->ctx.ppq;
    }
  }
  if (!proc->in_events) return;
  const uint32_t count = proc->in_events->size(proc->in_events);
  for (uint32_t k = 0; k < count; ++k) {
    const clap_event_header_t* h = proc->in_events->get(proc->in_events, k);
    if (!h || h->space_id != CLAP_CORE_EVENT_SPACE_ID) continue;
    const int at = h->time < n ? static_cast<int>(h->time) : static_cast<int>(n);
    switch (h->type) {
      case CLAP_EVENT_PARAM_VALUE: {
        const auto* ev = reinterpret_cast<const clap_event_param_value_t*>(h);
        if (ev->param_id >= 0 && static_cast<size_t>(ev->param_id) < i->state.params.size()) {
          i->state.params[static_cast<size_t>(ev->param_id)] = static_cast<float>(ev->value);
          i->auxDirty = true;
        }
        break;
      }
      case CLAP_EVENT_NOTE_ON: {
        const auto* ev = reinterpret_cast<const clap_event_note_t*>(h);
        if (i->generator) {
          const uint32_t id = noteId(ev);
          i->generator->noteOn(id, static_cast<double>(ev->key), static_cast<float>(ev->velocity), at);
          if (ev->key >= 0 && ev->key < 128) i->keyNote[ev->key] = static_cast<int>(id);
        }
        break;
      }
      case CLAP_EVENT_NOTE_OFF:
      case CLAP_EVENT_NOTE_CHOKE: {
        const auto* ev = reinterpret_cast<const clap_event_note_t*>(h);
        if (i->generator) {
          const uint32_t id = noteId(ev);
          i->generator->noteOff(id, at);
          if (ev->key >= 0 && ev->key < 128 && i->keyNote[ev->key] == static_cast<int>(id)) i->keyNote[ev->key] = 0;
        }
        break;
      }
      case CLAP_EVENT_NOTE_EXPRESSION: {
        // The host's slides: its engine sends a tuning expression (semitones from the note's key) along the slide's
        // shape, per key. Gridline's native synths take a glide: the sounding note on that key glides to the target,
        // over the time the host takes to send the next value (its blocks), so the pitch sweeps smoothly.
        const auto* ev = reinterpret_cast<const clap_event_note_expression_t*>(h);
        if (ev->expression_id == CLAP_NOTE_EXPRESSION_TUNING && i->generator && ev->key >= 0 && ev->key < 128) {
          const int nid = i->keyNote[ev->key];
          if (nid) {
            const double now = proc->steady_time > 0 ? static_cast<double>(proc->steady_time) / i->ctx.sampleRate : 0.0;
            double secs = (i->lastTune > 0.0 && now > i->lastTune) ? now - i->lastTune : 0.02;
            secs = std::clamp(secs, 0.002, 0.25);
            i->lastTune = now;
            i->generator->glide(static_cast<uint32_t>(nid), static_cast<double>(ev->key) + ev->value, secs, at);
          }
        }
        break;
      }
      case CLAP_EVENT_MIDI: {
        const auto* ev = reinterpret_cast<const clap_event_midi_t*>(h);
        if (i->generator) i->generator->midi(ev->data[0], ev->data[1], ev->data[2], at);
        break;
      }
      default: break;
    }
  }
}

clap_process_status pluginProcess(const clap_plugin_t* p, const clap_process_t* proc) {
  Inst* i = self(p);
  const uint32_t n = proc->frames_count;
  if (proc->audio_outputs_count < 1 || proc->audio_outputs[0].channel_count < 2) return CLAP_PROCESS_ERROR;
  applyEvents(i, proc, n);
  // The editor loaded a new sample / SFZ: take its data and rebuild the sampler.
  if (const char* d = ds_peek_data()) {
    if (i->state.data != d) {
      i->state.data = d;
      i->auxDirty = true;
#ifdef DS_DEBUG_AUDIO
      std::fprintf(stderr, "[ds] peek data changed -> [%s] len=%zu\n", d, i->state.data.size());
#endif
    }
  }
  // Never wait for a sample decode on the audio thread: a miss is requested in the
  // background, and once it finishes (sampleCache().generation() changes) the aux is
  // rebuilt below so the samples that were missing now load.
  {
    const uint64_t gen = gl::sampleCache().generation();
    if (gen != i->sampleGen) {
      i->sampleGen = gen;
      i->auxDirty = true;
    }
  }
  if (i->auxDirty) {
    i->auxDirty = false;
#ifdef DS_DEBUG_AUDIO
    std::fprintf(stderr, "[ds] auxDirty type=%s data=%zu\n", i->state.type.c_str(), i->state.data.size());
#endif
    gl::SampleCache::NonBlocking nonBlocking;
    gl::prepareChannelAux(i->state, i->aux);
#ifdef DS_DEBUG_AUDIO
    std::fprintf(stderr, "[ds] after prepareAux sample0=%s\n", i->aux.sample(0) ? "yes" : "null");
#endif
  }
  float* outL = proc->audio_outputs[0].data32[0];
  float* outR = proc->audio_outputs[0].data32[1];
  const float* inL = proc->audio_inputs_count > 0 && proc->audio_inputs[0].channel_count >= 2
                         ? proc->audio_inputs[0].data32[0] : nullptr;
  const float* inR = proc->audio_inputs_count > 0 && proc->audio_inputs[0].channel_count >= 2
                         ? proc->audio_inputs[0].data32[1] : nullptr;
  if (i->effect) {
    if (inL && inR) {
      for (uint32_t k = 0; k < n; ++k) { outL[k] = inL[k]; outR[k] = inR[k]; }
    } else {
      for (uint32_t k = 0; k < n; ++k) { outL[k] = 0; outR[k] = 0; }
    }
    i->effect->processAux(i->state, i->aux, i->ctx, outL, outR, (int)n);
  } else if (i->generator) {
    for (uint32_t k = 0; k < n; ++k) { outL[k] = 0; outR[k] = 0; }
    i->generator->process(i->state, i->aux, i->ctx, outL, outR, (int)n);
  } else {
    return CLAP_PROCESS_ERROR;
  }
  return CLAP_PROCESS_CONTINUE;
}

bool stateSave(const clap_plugin_t* p, const clap_ostream_t* s) {
  Inst* i = self(p);
  uint32_t n = (uint32_t)i->state.params.size();
  if (s->write(s, &n, sizeof(n)) < 0) return false;
  if (n && s->write(s, i->state.params.data(), sizeof(float) * n) < 0) return false;
  // PluginState::data (a sample path / zone map for the samplers); versioned so older states read cleanly.
  uint32_t dl = (uint32_t)i->state.data.size();
  if (s->write(s, &dl, sizeof(dl)) < 0) return false;
  if (dl && s->write(s, i->state.data.data(), dl) < 0) return false;
  return true;
}
bool stateLoad(const clap_plugin_t* p, const clap_istream_t* s) {
  Inst* i = self(p);
  uint32_t n = 0;
  if (s->read(s, &n, sizeof(n)) < 0) return false;
  std::vector<float> params(i->info->params.size());
  for (size_t k = 0; k < params.size(); ++k) params[k] = (float)i->info->params[k].def;
  uint32_t m = std::min(n, (uint32_t)params.size());
  if (m && s->read(s, params.data(), sizeof(float) * m) < 0) return false;
  i->state.params = params;
  // data follows (older states end here): on a short read keep the data empty.
  uint32_t dl = 0;
  i->state.data.clear();
  if (s->read(s, &dl, sizeof(dl)) < 0) { i->auxDirty = true; return true; }
  if (dl > 0) {
    std::string d(static_cast<size_t>(dl), '\0');
    if (s->read(s, d.data(), dl) < 0) { i->auxDirty = true; return true; }
    i->state.data = std::move(d);
  }
  i->auxDirty = true;
  return true;
}

const void* pluginExtension(const clap_plugin_t*, const char* id) {
  static const clap_plugin_params_t kParams = {paramsCount, paramsInfo, paramsValue, paramsToText, paramsFromText, paramsFlush};
  static const clap_plugin_state_t kState = {stateSave, stateLoad};
  if (!strcmp(id, CLAP_EXT_PARAMS)) return &kParams;
  if (!strcmp(id, CLAP_EXT_STATE)) return &kState;
  return nullptr;
}
void pluginOnMainThread(const clap_plugin_t*) {}

const clap_plugin_t* makePlugin(const PluginInfo* info, const clap_plugin_descriptor_t* desc) {
  Inst* i = new Inst;
  i->info = info;
  i->state.type = info->type;
  i->state.params.resize(info->params.size());
  for (size_t k = 0; k < info->params.size(); ++k) i->state.params[k] = (float)info->params[k].def;
  i->ctx.sampleRate = 44100.0;
  if (info->kind == PluginKind::Generator) i->generator = createGenerator(info->type);
  else i->effect = createEffect(info->type);

  i->plugin.desc = desc;
  i->plugin.plugin_data = i;
  i->plugin.init = pluginInit;
  i->plugin.destroy = pluginDestroy;
  i->plugin.activate = pluginActivate;
  i->plugin.deactivate = pluginDeactivate;
  i->plugin.start_processing = pluginStart;
  i->plugin.stop_processing = pluginStop;
  i->plugin.reset = pluginReset;
  i->plugin.process = pluginProcess;
  i->plugin.get_extension = pluginExtension;
  i->plugin.on_main_thread = pluginOnMainThread;
  return &i->plugin;
}

uint32_t factoryCount(const clap_plugin_factory_t*) { return (uint32_t)descs().size(); }
const clap_plugin_descriptor_t* factoryDescriptor(const clap_plugin_factory_t*, uint32_t index) {
  return index < descs().size() ? &descs()[index].d : nullptr;
}
const clap_plugin_t* factoryCreate(const clap_plugin_factory_t*, const clap_host_t* host, const char* id) {
  if (!host || !id || !clap_version_is_compatible(host->clap_version)) return nullptr;
  for (size_t i = 0; i < descs().size(); ++i) {
    if (descs()[i].id == id) return makePlugin(&catalog()[descs()[i].catalogIndex], &descs()[i].d);
  }
  return nullptr;
}

bool entryInit(const char*) {
  installCrashHandler();
  return true;
}
void entryDeinit() {}
const void* entryFactory(const char* id) {
  static const clap_plugin_factory_t kFactory = {factoryCount, factoryDescriptor, factoryCreate};
  return !strcmp(id, CLAP_PLUGIN_FACTORY_ID) ? &kFactory : nullptr;
}

}  // namespace

extern "C" {
CLAP_EXPORT extern const clap_plugin_entry_t clap_entry;
const clap_plugin_entry_t clap_entry = {CLAP_VERSION_INIT, entryInit, entryDeinit, entryFactory};
}
