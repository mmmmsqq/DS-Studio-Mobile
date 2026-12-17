// DS offscreen editor: renders Gridline's own plugin editor (Dear ImGui) into an
// RGBA image on a worker thread with its own EGL/GLES3 context, so the app can
// show the original page inside a rack card without a window system.
//
// API (C ABI, looked up by the host with dlsym on this plugin file):
//   ds_ui_create(type)                one editor for plugin type "gl.<name>"
//   ds_ui_destroy(h)
//   ds_ui_set_params(h, norm, n)      normalized host params (0..1)
//   ds_ui_render(h, w, h, rgba)       one frame, top-left origin, RGBA8
//   ds_ui_size(h, &cw, &ch)           measured content size (logical px)
//   ds_ui_get_params(h, out, max)     read back normalized params (editor edits)
//   ds_ui_pointer(h, kind, x, y)      0 move, 1 left down, 2 left up, 3 wheel? no, 4 leave, 5 right down, 6 right up (logical px)
//   ds_ui_wheel(h, dy)
//   ds_ui_take_automate(h, out, max)  parameter indexes whose knob menu picked "Create automation clip" since the
//                                     last call; ds_ui_automate_item is what Gridline's parameter menu calls for it.
#include <EGL/egl.h>
#include <GLES3/gl3.h>

#include <condition_variable>
#include <cstring>
#include <memory>
#include <mutex>
#include <string>
#include <thread>
#include <vector>

#include "imgui.h"
#include "imgui_internal.h"
#include "core/Params.h"
#include "core/PluginInfo.h"
#include "plugin/PluginCore.h"
#include "plugin/PluginView.h"

namespace {

void dsSetDspData(const std::string& d);

using namespace gl;

// The plugin param count of the editor whose frame is being drawn on this thread, which ParamId index its plugin
// parameters start at (kChannelPluginBase for an instrument, kSlotBase for an effect), and the parameters whose knob
// menu picked "Create automation clip" during it.
thread_local int tl_nParams = 0;
thread_local int tl_paramBase = kChannelPluginBase;
thread_local std::vector<int> tl_automate;

// The host app's parameter values are linear over each parameter's range (CLAP: min_value..max_value, as the host
// normalizes it), while Gridline's own `hostNorm_` is `ParamDesc::toNormalized` (log / curve for some params). These
// convert between the two: a log Time knob dragged in the editor must reach the DSP as the time shown on the knob,
// not as the linearly mapped one.
double rangeMin(const ParamDesc& d) {
  return d.kind == ParamKind::Choice ? 0.0 : d.min;
}
double rangeMax(const ParamDesc& d) {
  return (d.kind == ParamKind::Choice && !d.choices.empty()) ? static_cast<double>(d.choices.size() - 1) : d.max;
}

// Host-normalized (linear over min..max) -> Gridline's normalized (what `Instance::setParamValue` takes).
double toHostNorm(const ParamDesc& d, double norm) {
  const double lo = rangeMin(d), hi = rangeMax(d);
  const double plain = lo + std::clamp(norm, 0.0, 1.0) * (hi - lo);
  return d.toNormalized(d.clamp(plain));
}

// Gridline's normalized (what `Instance::paramValue` returns) -> host-normalized (linear over min..max).
double fromHostNorm(const ParamDesc& d, double gridNorm) {
  const double plain = d.clamp(d.fromNormalized(std::clamp(gridNorm, 0.0, 1.0)));
  const double lo = rangeMin(d), hi = rangeMax(d);
  return hi > lo ? std::clamp((plain - lo) / (hi - lo), 0.0, 1.0) : 0.0;
}

struct Event {
  int type = 0;  // 0 move, 1 left down, 2 left up, 3 wheel, 4 leave, 5 right down, 6 right up
  float x = 0, y = 0;
  float dy = 0;
};

struct Ui {
  std::mutex m;
  std::condition_variable cv;
  bool quit = false;
  bool want_render = false;
  bool frame_done = false;
  bool ready = false;
  bool failed = false;
  std::string error;

  // requests
  std::vector<float> params;
  bool params_dirty = false;
  std::string data_set;
  bool data_dirty = false;
  std::vector<Event> events;
  int rw = 0, rh = 0;

  // results
  unsigned char* out = nullptr;
  int pw = 0, ph = 0;
  int cw = 0, ch = 0;
  int iw = 0, ih = 0;  // ImGui's logical display size of the last frame
  std::vector<float> out_params;
  std::string data;     // the editor's PluginState::data (a sample path / zone map)
  std::string shared_data;  // last data pushed to the audio side
  // Text fields: the editor's ImGui input boxes have no keyboard of their own — the host's native
  // text dialog reads `wants_text`/`text` and writes `text_set` into the active box.
  bool wants_text = false;   // an ImGui text field is active (io.WantTextInput)
  std::string text;          // the active field's text (UTF-8), after a frame
  std::string text_set;      // text to put into the active field
  bool text_dirty = false;
  /// Plugin param indexes whose menu picked "Create automation clip" (drained by the host).
  std::vector<int> automated;

  std::thread thread;
};

void pushFrame(Ui* u, EGLDisplay dpy, EGLSurface surf) {
  (void)dpy;
  (void)surf;
}

// Worker: own EGL context, one Gridline Instance + Frame, render on request.
void worker(Ui* u, std::string type) {
  // Make sure the catalogue (params/presets) is initialised before findPlugin.
  pluginCatalog();
  const PluginInfo* info = findPlugin(type);
  if (!info) {
    std::lock_guard<std::mutex> lk(u->m);
    u->failed = true;
    u->error = "unknown plugin type";
    u->frame_done = true;
    u->cv.notify_all();
    return;
  }

  EGLDisplay dpy = eglGetDisplay(EGL_DEFAULT_DISPLAY);
  EGLint maj = 0, min = 0;
  if (dpy == EGL_NO_DISPLAY || !eglInitialize(dpy, &maj, &min)) {
    std::lock_guard<std::mutex> lk(u->m);
    u->failed = true;
    u->error = "eglInitialize failed";
    u->frame_done = true;
    u->cv.notify_all();
    return;
  }
  EGLConfig cfg = nullptr;
  EGLint ncfg = 0;
  const EGLint attrs[] = {EGL_SURFACE_TYPE, EGL_PBUFFER_BIT,
                          EGL_RENDERABLE_TYPE, EGL_OPENGL_ES3_BIT,
                          EGL_RED_SIZE, 8, EGL_GREEN_SIZE, 8,
                          EGL_BLUE_SIZE, 8, EGL_ALPHA_SIZE, 8,
                          EGL_NONE};
  if (!eglChooseConfig(dpy, attrs, &cfg, 1, &ncfg) || ncfg < 1) {
    std::lock_guard<std::mutex> lk(u->m);
    u->failed = true;
    u->error = "no EGL config";
    u->frame_done = true;
    u->cv.notify_all();
    return;
  }
  EGLint cattr[] = {EGL_CONTEXT_CLIENT_VERSION, 3, EGL_NONE};
  EGLContext ctx = eglCreateContext(dpy, cfg, EGL_NO_CONTEXT, cattr);
  EGLint pattrs[] = {EGL_WIDTH, 16, EGL_HEIGHT, 16, EGL_NONE};
  EGLSurface surf = eglCreatePbufferSurface(dpy, cfg, pattrs);
  if (ctx == EGL_NO_CONTEXT || surf == EGL_NO_SURFACE || !eglMakeCurrent(dpy, surf, surf, ctx)) {
    std::lock_guard<std::mutex> lk(u->m);
    u->failed = true;
    u->error = "EGL context/surface failed";
    u->frame_done = true;
    u->cv.notify_all();
    return;
  }

  std::unique_ptr<plugin::Instance> inst;
  std::unique_ptr<plugin::Frame> frame;
  auto trace = [](const char* s) {
    FILE* f = ::fopen("/sdcard/Download/DSH-Go/ds-trace.log", "a");
    if (f) { ::fprintf(f, "%s\n", s); ::fclose(f); }
  };
  try {
    trace("before Instance");
    inst = std::make_unique<plugin::Instance>(
        info->kind == PluginKind::Generator ? plugin::Variant::Instrument : plugin::Variant::Effect, type);
    trace("before activate");
    inst->activate(48000.0, 512);
    trace("after activate");
    frame = std::make_unique<plugin::Frame>(*inst);
    trace("before frame init");
    if (!frame->init("#version 300 es")) {
      trace("frame init failed");
      std::lock_guard<std::mutex> lk(u->m);
      u->failed = true;
      u->error = "editor init failed";
      u->frame_done = true;
      u->cv.notify_all();
      return;
    }
    trace("after frame init");
  } catch (...) {
    trace("caught exception in editor creation");
    std::lock_guard<std::mutex> lk(u->m);
    u->failed = true;
    u->error = "editor creation failed";
    u->frame_done = true;
    u->cv.notify_all();
    return;
  }

  ImGuiContext* imgui = static_cast<ImGuiContext*>(frame->imguiContext());
  {
    std::lock_guard<std::mutex> lk(u->m);
    u->ready = true;
    u->cv.notify_all();
  }
  int surf_w = 16, surf_h = 16;

  while (true) {
    std::vector<float> params;
    std::vector<Event> events;
    std::string pendingData;
    bool haveData = false;
    std::string textSet;
    bool haveText = false;
    bool render = false;
    int rw = 0, rh = 0;
    {
      std::unique_lock<std::mutex> lk(u->m);
      u->cv.wait(lk, [&] { return u->quit || u->params_dirty || u->data_dirty || u->text_dirty || !u->events.empty() || u->want_render; });
      if (u->quit) break;
      if (u->params_dirty) {
        params = u->params;
        u->params_dirty = false;
      }
      if (u->data_dirty) {
        pendingData = u->data_set;
        u->data_dirty = false;
      }
      if (u->text_dirty) {
        textSet = u->text_set;
        u->text_dirty = false;
        haveText = true;
      }
      if (!u->events.empty()) {
        events.swap(u->events);
      }
      if (u->want_render) {
        u->want_render = false;
        render = true;
        rw = u->rw;
        rh = u->rh;
      }
    }

    if (!params.empty()) {
      const int n = static_cast<int>(info->params.size());
      for (int i = 0; i < static_cast<int>(params.size()); ++i) {
        const double v = params[static_cast<size_t>(i)];
        inst->setParamValue(i, i < n ? toHostNorm(info->params[static_cast<size_t>(i)], v) : v);
      }
    }
    if (haveData) {
      inst->setData(pendingData);
      dsSetDspData(pendingData);
      haveData = false;
    }

    // Apply input to the editor's ImGui context (this thread owns it).
    ImGui::SetCurrentContext(imgui);
    ImGuiIO& io = ImGui::GetIO();
    if (haveText) {
      // The host's text dialog returned: put its text into the active ImGui input box. ImGui keeps
      // the edited text in the field's state (TextA), which it applies to the widget's buffer.
      if (ImGuiContext* g = ImGui::GetCurrentContext()) {
        ImGuiInputTextState& st = g->InputTextState;
        if (st.ID != 0 && st.TextA.Data) {
          const int len = static_cast<int>(textSet.size());
          if (st.TextA.Size < len + 1) st.TextA.resize(len + 1);
          if (len > 0) std::memcpy(st.TextA.Data, textSet.data(), static_cast<size_t>(len));
          st.TextA.Data[len] = 0;
          st.TextLen = len;
          st.SetSelection(len, len);
          st.CursorFollow = true;
          st.CursorAnimReset();
          st.EditedBefore = st.EditedThisFrame = true;
          // A single-line box takes Enter as "done": it validates the text (a plugin that applies
          // the text on Enter gets it now).
          if (!(st.Flags & ImGuiInputTextFlags_Multiline)) {
            io.AddKeyEvent(ImGuiKey_Enter, true);
            io.AddKeyEvent(ImGuiKey_Enter, false);
          }
        }
      }
    }
    if (!events.empty() && !io.WantCaptureMouse) {
      // (events are applied regardless; WantCaptureMouse is only read by the app's own mouse code)
    }
    for (const Event& e : events) {
      switch (e.type) {
        case 0: io.AddMousePosEvent(e.x, e.y); break;
        case 1: io.AddMousePosEvent(e.x, e.y); io.AddMouseButtonEvent(0, true); break;
        case 2: io.AddMousePosEvent(e.x, e.y); io.AddMouseButtonEvent(0, false); break;
        case 3: io.AddMouseWheelEvent(0.0f, e.dy); break;
        case 4: io.AddMousePosEvent(-FLT_MAX, -FLT_MAX); break;
        case 5: io.AddMousePosEvent(e.x, e.y); io.AddMouseButtonEvent(1, true); break;
        case 6: io.AddMousePosEvent(e.x, e.y); io.AddMouseButtonEvent(1, false); break;
        default: break;
      }
    }

    if (!render) continue;

    // Resize the pbuffer to the requested pixel size.
    if (rw != surf_w || rh != surf_h) {
      eglDestroySurface(dpy, surf);
      EGLint pa[] = {EGL_WIDTH, rw, EGL_HEIGHT, rh, EGL_NONE};
      surf = eglCreatePbufferSurface(dpy, cfg, pa);
      if (surf == EGL_NO_SURFACE || !eglMakeCurrent(dpy, surf, surf, ctx)) {
        std::lock_guard<std::mutex> lk(u->m);
        u->failed = true;
        u->error = "pbuffer resize failed";
        u->frame_done = true;
        u->cv.notify_all();
        break;
      }
      surf_w = rw;
      surf_h = rh;
    }

    inst->idle();
    tl_nParams = static_cast<int>(info->params.size());
    tl_paramBase = info->kind == PluginKind::Generator ? static_cast<int>(kChannelPluginBase) : static_cast<int>(kSlotBase);
    tl_automate.clear();
    frame->draw(rw, rh, rw, rh);
    {
      std::lock_guard<std::mutex> lk(u->m);
      for (int k : tl_automate) u->automated.push_back(k);
      tl_automate.clear();
    }
    glFinish();
    glViewport(0, 0, rw, rh);

    int cw = 0, ch = 0;
    inst->editorContent(cw, ch);
    int iw = 0, ih = 0;
    {
      ImGuiIO& dio = ImGui::GetIO();
      iw = static_cast<int>(dio.DisplaySize.x + 0.5f);
      ih = static_cast<int>(dio.DisplaySize.y + 0.5f);
    }

    std::vector<unsigned char> buf(static_cast<size_t>(rw) * rh * 4);
    glReadPixels(0, 0, rw, rh, GL_RGBA, GL_UNSIGNED_BYTE, buf.data());

    // Read back the parameters after the frame (editor edits are synced in drawSingle).
    int np = inst->paramCount();
    std::vector<float> out_params(static_cast<size_t>(np));
    const int npar = static_cast<int>(info->params.size());
    for (int i = 0; i < np; ++i) {
      const double v = inst->paramValue(i);
      out_params[static_cast<size_t>(i)] =
          static_cast<float>(i < npar ? fromHostNorm(info->params[static_cast<size_t>(i)], v) : v);
    }

    bool wantsText = false;
    std::string activeText;
    {
      ImGuiIO& dio = ImGui::GetIO();
      wantsText = dio.WantTextInput;
      if (wantsText) {
        if (ImGuiContext* g = ImGui::GetCurrentContext()) {
          ImGuiInputTextState& st = g->InputTextState;
          if (st.TextA.Data && st.TextLen > 0)
            activeText.assign(st.TextA.Data, static_cast<size_t>(st.TextLen));
        }
      }
    }
    {
      std::lock_guard<std::mutex> lk(u->m);
      u->wants_text = wantsText;
      u->text = activeText;
      u->pw = rw;
      u->ph = rh;
      u->cw = cw;
      u->ch = ch;
      u->iw = iw;
      u->ih = ih;
      // Flip rows: GL origin is bottom-left, the host's image is top-left.
      if (u->out) {
        for (int y = 0; y < rh; ++y) {
          std::memcpy(u->out + static_cast<size_t>(y) * rw * 4, buf.data() + static_cast<size_t>(rh - 1 - y) * rw * 4,
                      static_cast<size_t>(rw) * 4);
        }
      }
      u->out_params = std::move(out_params);
      u->data = inst->data();
      if (u->data != u->shared_data) {
        u->shared_data = u->data;
        dsSetDspData(u->data);
      }
      u->frame_done = true;
      u->cv.notify_all();
    }
  }

  // Teardown on the worker thread (owns the GL context).
  ImGui::SetCurrentContext(imgui);
  frame.reset();
  inst.reset();
  eglMakeCurrent(dpy, EGL_NO_SURFACE, EGL_NO_SURFACE, EGL_NO_CONTEXT);
  eglDestroySurface(dpy, surf);
  eglDestroyContext(dpy, ctx);
  // No eglTerminate: the display is the process's (the app's own EGL context shares it).
}

bool waitFrame(Ui* u) {
  std::unique_lock<std::mutex> lk(u->m);
  u->cv.wait(lk, [&] { return u->frame_done; });
  u->frame_done = false;
  return !u->failed;
}


// Shared sample path / zone map: the editor (this file) writes it, and the CLAP shell
// (ds_clap.cpp) reads it in pluginProcess, so a loaded SFZ/SF2 reaches the audio thread.
// Function-local statics: the CLAP's .init_array is empty under --gc-sections, so a global
// std::string/std::mutex would never be constructed here.
std::mutex& dspDataMu() {
  static std::mutex m;
  return m;
}
std::string& dspData() {
  static std::string s;
  return s;
}
void dsSetDspData(const std::string& d) {
  std::lock_guard<std::mutex> lk(dspDataMu());
  dspData() = d;
}

}  // namespace

extern "C" const char* ds_peek_data() {
  std::lock_guard<std::mutex> lk(dspDataMu());
  static thread_local std::string s;
  s = dspData();
  return s.c_str();
}

// Called by Gridline's parameter menu (in the editor's ImGui frame, on the worker thread): the plugin parameter index
// (0-based) behind ParamId index `pidIndex`, or -1 when that is not a plugin parameter of the editor shown.
extern "C" int ds_ui_hosted_param(int pidIndex) {
  const int k = pidIndex - tl_paramBase;
  if (k < 0 || k >= tl_nParams) return -1;
  return k;
}

// The hosted menu's `Create automation clip` picked plugin parameter `k`.
extern "C" void ds_ui_param_automated(int k) {
  if (k >= 0 && k < tl_nParams) tl_automate.push_back(k);
}

extern "C" {

void* ds_ui_create(const char* type) {
  if (!type) return nullptr;
  Ui* u = new Ui;
  u->thread = std::thread(worker, u, std::string(type));
  // Wait until the worker either finished init (first frame requestable) or failed.
  {
    std::unique_lock<std::mutex> lk(u->m);
    u->cv.wait(lk, [&] { return u->failed || u->ready; });
    if (u->failed) {
      lk.unlock();
      u->thread.join();
      delete u;
      return nullptr;
    }
  }
  return u;
}

void ds_ui_destroy(void* h) {
  if (!h) return;
  Ui* u = static_cast<Ui*>(h);
  {
    std::lock_guard<std::mutex> lk(u->m);
    u->quit = true;
  }
  u->cv.notify_all();
  if (u->thread.joinable()) u->thread.join();
  delete u;
}

void ds_ui_set_params(void* h, const float* normalized, int count) {
  if (!h || !normalized || count <= 0) return;
  Ui* u = static_cast<Ui*>(h);
  std::lock_guard<std::mutex> lk(u->m);
  u->params.assign(normalized, normalized + count);
  u->params_dirty = true;
  u->cv.notify_all();
}

int ds_ui_render(void* h, int width, int height, unsigned char* rgba) {
  if (!h || width <= 0 || height <= 0 || !rgba) return 0;
  Ui* u = static_cast<Ui*>(h);
  {
    std::lock_guard<std::mutex> lk(u->m);
    if (u->failed) return 0;
    u->rw = width;
    u->rh = height;
    u->out = rgba;
    u->want_render = true;
    u->cv.notify_all();
  }
  return waitFrame(u) ? 1 : 0;
}

int ds_ui_size(void* h, int* cw, int* ch) {
  if (!h) return 0;
  Ui* u = static_cast<Ui*>(h);
  std::lock_guard<std::mutex> lk(u->m);
  if (cw) *cw = u->cw;
  if (ch) *ch = u->ch;
  return u->cw > 0 && u->ch > 0;
}

int ds_ui_get_params(void* h, float* out, int max) {
  if (!h || !out || max <= 0) return 0;
  Ui* u = static_cast<Ui*>(h);
  std::lock_guard<std::mutex> lk(u->m);
  int n = static_cast<int>(u->out_params.size());
  if (n > max) n = max;
  for (int i = 0; i < n; ++i) out[i] = u->out_params[static_cast<size_t>(i)];
  return n;
}

// The editor's PluginState::data (a sample path / zone map), copied out; returns its length.
int ds_ui_get_data(void* h, char* out, int max) {
  if (!h || !out || max <= 0) return 0;
  Ui* u = static_cast<Ui*>(h);
  std::lock_guard<std::mutex> lk(u->m);
  int n = static_cast<int>(u->data.size());
  if (n > max - 1) n = max - 1;
  if (n > 0) std::memcpy(out, u->data.data(), static_cast<size_t>(n));
  out[n] = 0;
  return n;
}

// Sets the editor's PluginState::data (loads a sample / zone map into the plugin).
void ds_ui_set_data(void* h, const char* data) {
  if (!h || !data) return;
  Ui* u = static_cast<Ui*>(h);
  std::lock_guard<std::mutex> lk(u->m);
  u->data_set = data;
  u->data_dirty = true;
  u->cv.notify_all();
}

// The editor's ImGui text field state: 1 while an input box is being edited.
int ds_ui_wants_text(void* h) {
  if (!h) return 0;
  Ui* u = static_cast<Ui*>(h);
  std::lock_guard<std::mutex> lk(u->m);
  return u->wants_text ? 1 : 0;
}

// The active text field's text (UTF-8); returns its length.
int ds_ui_get_text(void* h, char* out, int max) {
  if (!h || !out || max <= 0) return 0;
  Ui* u = static_cast<Ui*>(h);
  std::lock_guard<std::mutex> lk(u->m);
  int n = static_cast<int>(u->text.size());
  if (n > max - 1) n = max - 1;
  if (n > 0) std::memcpy(out, u->text.data(), static_cast<size_t>(n));
  out[n] = 0;
  return n;
}

// Puts `text` into the active text field (the host's native text dialog's result).
void ds_ui_set_text(void* h, const char* text) {
  if (!h || !text) return;
  Ui* u = static_cast<Ui*>(h);
  std::lock_guard<std::mutex> lk(u->m);
  u->text_set = text;
  u->text_dirty = true;
  u->cv.notify_all();
}

int ds_ui_display(void* h, int* w, int* hgt) {
  if (!h) return 0;
  Ui* u = static_cast<Ui*>(h);
  std::lock_guard<std::mutex> lk(u->m);
  if (w) *w = u->iw;
  if (hgt) *hgt = u->ih;
  return u->iw > 0 && u->ih > 0;
}

int ds_ui_param_count(void* h) {
  if (!h) return 0;
  Ui* u = static_cast<Ui*>(h);
  std::lock_guard<std::mutex> lk(u->m);
  return static_cast<int>(u->out_params.size());
}

void ds_ui_pointer(void* h, int kind, float x, float y) {
  if (!h) return;
  Ui* u = static_cast<Ui*>(h);
  std::lock_guard<std::mutex> lk(u->m);
  Event e;
  e.type = kind;
  e.x = x;
  e.y = y;
  u->events.push_back(e);
  u->cv.notify_all();
}

void ds_ui_wheel(void* h, float dy) {
  if (!h) return;
  Ui* u = static_cast<Ui*>(h);
  std::lock_guard<std::mutex> lk(u->m);
  Event e;
  e.type = 3;
  e.dy = dy;
  u->events.push_back(e);
  u->cv.notify_all();
}

int ds_ui_take_automate(void* h, int* out, int max) {
  if (!h || !out || max <= 0) return 0;
  Ui* u = static_cast<Ui*>(h);
  std::lock_guard<std::mutex> lk(u->m);
  int n = static_cast<int>(u->automated.size());
  if (n > max) n = max;
  for (int i = 0; i < n; ++i) out[i] = u->automated[static_cast<size_t>(i)];
  u->automated.erase(u->automated.begin(), u->automated.begin() + n);
  return n;
}

int ds_ui_failed(void* h) {
  if (!h) return 1;
  Ui* u = static_cast<Ui*>(h);
  std::lock_guard<std::mutex> lk(u->m);
  return u->failed ? 1 : 0;
}

}  // extern "C"
