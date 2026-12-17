// DS Studio Mobile — AAP (Audio Plugins For Android) hosting bridge.
//
// A thin C ABI over aap-core's C++ host API (libandroidaudioplugin.so): the Rust host loads this
// library with libloading (like the Gridline editor bridge) and calls the functions below. AAP
// plugins are separate Android apps; aap-core binds their AudioPluginService over Binder and
// passes audio/MIDI through shared memory. The Java side of aap-core (AudioPluginServiceConnector
// & co.) must be in the app's dex and `AudioPluginNatives.initializeAAPJni(context)` called first.
//
// No C++ exceptions cross the boundary (every entry point catches its own errors).

#include <algorithm>
#include <chrono>
#include <dirent.h>
#include <dlfcn.h>
#include <condition_variable>
#include <cstdint>
#include <ucontext.h>
#include <setjmp.h>
#include <cstdio>
#include <csignal>
#include <fcntl.h>
#include <unistd.h>
#include <cstdlib>
#include <cstring>
#include <mutex>
#include <string>
#include <vector>

#include <aap/core/host/plugin-host.h>
#include <aap/core/host/plugin-client-system.h>
#include <aap/core/host/android/audio-plugin-host-android.h>
#include <aap/core/host/shared-memory-store.h>

// Declared here instead of including <android/sharedmem.h>: the wrapper's sysroot targets API 24 and the header
// marks this API 26 function unavailable. The bridge only runs on Android 10+ anyway.
extern "C" int ASharedMemory_create(const char* name, size_t size);
#include <aap/ext/midi.h>
#include <aap/ext/parameters.h>

namespace {

std::string jsonEsc(const std::string& s) {
  std::string o;
  o.reserve(s.size() + 8);
  for (unsigned char ch : s) {
    switch (ch) {
      case '"': o += "\\\""; break;
      case '\\': o += "\\\\"; break;
      case '\n': o += "\\n"; break;
      case '\r': o += "\\r"; break;
      case '\t': o += "\\t"; break;
      default:
        if (ch < 0x20) {
          char b[8];
          std::snprintf(b, sizeof b, "\\u%04x", ch);
          o += b;
        } else {
          o += static_cast<char>(ch);
        }
    }
  }
  return o;
}

void setErr(char* buf, int cap, const std::string& s) {
  if (buf && cap > 0) {
    std::snprintf(buf, static_cast<size_t>(cap), "%s", s.c_str());
  }
}

aap::PluginListSnapshot& globalSnapshot() {
  static aap::PluginListSnapshot* s = new aap::PluginListSnapshot();
  return *s;
}

aap::PluginClientConnectionList* connections() {
  static aap::PluginClientConnectionList* c = aap::getPluginConnectionListByConnectorInstanceId(0, true);
  return c;
}

aap::PluginClient* client() {
  static aap::PluginClient* c = nullptr;
  if (!c) c = new aap::PluginClient(connections(), &globalSnapshot());
  return c;
}

struct ParamMeta {
  int32_t id = 0;
  std::string name;
  double minv = 0, maxv = 0, def = 0;
};

struct Instance {
  std::string pluginId;
  std::string packageName;
  std::string localName;
  bool instrument = false;
  aap::PluginInstance* inst = nullptr;
  // set for in-process (local) instances: the descriptor we own, and the host that made the instance
  aap::PluginInformation* ownedInfo = nullptr;
  bool local = false;
  bool crashed = false;
  int32_t instanceId = -1;
  int sampleRate = 48000;
  int maxFrames = 0;
  std::vector<ParamMeta> params;
  std::vector<double> values;  // plain (un-normalized) host-side values
};

// Base address of the loaded plugin library, so a crash handler can report the offset inside it.
static uintptr_t g_plugin_base = 0;
// Crash recovery for the plugin's audio process (a crash inside the in-process JUCE plugin must not kill the app):
// aap_bridge_process sets up this jump target; the crash handler logs and jumps back there.
static sigjmp_buf g_recover;
static volatile sig_atomic_t g_recover_active = 0;

static void crashHandler(int sig, siginfo_t* info, void* uctx) {
  // async-signal-safe: raw write only
  int fd = ::open("/sdcard/Download/DSH-Go/dw-aap-bridge.log", O_WRONLY | O_CREAT | O_APPEND, 0666);
  if (fd < 0) fd = ::open("/sdcard/Download/dw-aap-bridge.log", O_WRONLY | O_CREAT | O_APPEND, 0666);
  if (fd >= 0) {
    char b[768];
    int n = std::snprintf(b, sizeof b, "CRASH signal=%d addr=%p", sig,
                          info ? info->si_addr : nullptr);
#if defined(__aarch64__)
    if (uctx) {
      auto* uc = static_cast<ucontext_t*>(uctx);
      uintptr_t pc = static_cast<uintptr_t>(uc->uc_mcontext.pc);
      uintptr_t lr = static_cast<uintptr_t>(uc->uc_mcontext.regs[30]);
      uintptr_t sp = static_cast<uintptr_t>(uc->uc_mcontext.sp);
      n += std::snprintf(b + n, sizeof b - static_cast<size_t>(n),
                         " pc=0x%lx pc_plugin_off=0x%lx lr=0x%lx lr_plugin_off=0x%lx sp=0x%lx plugin_base=0x%lx",
                         (unsigned long)pc, (unsigned long)(pc - g_plugin_base), (unsigned long)lr,
                         (unsigned long)(lr - g_plugin_base), (unsigned long)sp, (unsigned long)g_plugin_base);
    }
#endif
    n += std::snprintf(b + n, sizeof b - static_cast<size_t>(n), "\n");
    if (n > 0) (void)!::write(fd, b, static_cast<size_t>(n));
    ::close(fd);
  }
  if (g_recover_active) {
    g_recover_active = 0;
    siglongjmp(g_recover, sig);
  }
  ::signal(sig, SIG_DFL);
  ::raise(sig);
}

static void installCrashHandler() {
  static bool done = false;
  if (done) return;
  done = true;
  struct sigaction sa;
  std::memset(&sa, 0, sizeof sa);
  sa.sa_sigaction = crashHandler;
  sa.sa_flags = SA_SIGINFO;
  ::sigemptyset(&sa.sa_mask);
  ::sigaction(SIGSEGV, &sa, nullptr);
  ::sigaction(SIGBUS, &sa, nullptr);
  ::sigaction(SIGABRT, &sa, nullptr);
  ::sigaction(SIGILL, &sa, nullptr);
  ::sigaction(SIGFPE, &sa, nullptr);
}

// Hosts in-process (local) AAP plugins, the way FCL/ZL2 load a renderer APK: the plugin's native library is
// dlopen'ed into this process and aap-core's LocalPluginInstance hosts it (no Android service or Binder).
class LocalHost : public aap::PluginClient {
public:
  LocalHost() : aap::PluginClient(nullptr, &globalSnapshot()) {}
  aap::PluginInstance* createLocal(const aap::PluginInformation* info) { return instantiateLocalPlugin(info); }

  // Builds the instance from a factory we loaded ourselves (so each step can be logged before it crashes).
  aap::LocalPluginInstance* makeLocal(const aap::PluginInformation* info, AndroidAudioPluginFactory* factory,
                                      int32_t id) {
    auto* inst = new aap::LocalPluginInstance(this, aapxs_definition_registry, id, info, factory,
                                              aap::DEFAULT_EVENT_MIDI2_INPUT_BUFFER_SIZE);
    instances.push_back(inst);
    return inst;
  }
};

static int32_t nextLocalInstanceId() {
  static int32_t serial = 100000;
  return serial++;
}

LocalHost* localHost() {
  static LocalHost* h = new LocalHost();
  return h;
}

// The instance's current parameter metadata, as stored by aap-core after its parameter scan.
std::vector<ParamMeta> currentParams(aap::PluginInstance* inst) {
  std::vector<ParamMeta> out;
  if (!inst) return out;
  const int np = inst->getNumParameters();
  for (int p = 0; p < np; ++p) {
    const aap::ParameterInformation* pi = inst->getParameter(p);
    if (!pi) continue;
    ParamMeta m;
    m.id = pi->getId();
    m.name = pi->getName();
    m.minv = pi->getMinimumValue();
    m.maxv = pi->getMaximumValue();
    m.def = pi->getDefaultValue();
    out.push_back(m);
  }
  return out;
}

std::string jsonParams(const std::vector<ParamMeta>& ps) {
  std::string j = "[";
  for (size_t i = 0; i < ps.size(); ++i) {
    const auto& p = ps[i];
    if (i) j += ",";
    char b[512];
    std::snprintf(b, sizeof b, "{\"index\":%zu,\"id\":%d,\"name\":\"%s\",\"min\":%.9g,\"max\":%.9g,\"default\":%.9g}", i,
                  p.id, jsonEsc(p.name).c_str(), p.minv, p.maxv, p.def);
    j += b;
  }
  j += "]";
  return j;
}

bool waitFlag(std::mutex& m, std::condition_variable& cv, bool& done, int seconds) {
  std::unique_lock<std::mutex> lk(m);
  cv.wait_for(lk, std::chrono::seconds(seconds), [&] { return done; });
  return done;
}

}  // namespace

extern "C" {

// ABI marker so the Rust side can tell an incompatible build apart.
const char* aap_bridge_abi(void) { return "ds-aap-bridge-1"; }

// Installs the crash handler (which logs the signal and the faulting PC to dw-aap-bridge.log; a crash inside the
// plugin's process is recovered and reported as an error instead of killing the app).
void aap_bridge_install_handlers(void) { installCrashHandler(); }

// Lists the installed AAP plugins (from the services' metadata; nothing is instantiated). JSON array:
// [{id,name,developer,package,category,instrument,params:[{id,name,min,max,default}]}]
char* aap_bridge_list(void) {
  try {
    aap::PluginListSnapshot snap = aap::PluginListSnapshot::queryServices();
    globalSnapshot() = snap;
    std::string j = "[";
    const size_t n = snap.getNumPluginInformation();
    for (size_t i = 0; i < n; ++i) {
      const aap::PluginInformation* info = snap.getPluginInformation(static_cast<int32_t>(i));
      if (!info) continue;
      if (j.size() > 1) j += ",";
      const std::string cat = info->getPrimaryCategory();
      const bool inst = cat.find("Instrument") != std::string::npos;
      j += "{\"id\":\"" + jsonEsc(info->getPluginID()) + "\"";
      j += ",\"name\":\"" + jsonEsc(info->getDisplayName()) + "\"";
      j += ",\"developer\":\"" + jsonEsc(info->getDeveloperName()) + "\"";
      j += ",\"package\":\"" + jsonEsc(info->getPluginPackageName()) + "\"";
      j += ",\"version\":\"" + jsonEsc(info->getVersion()) + "\"";
      j += ",\"category\":\"" + jsonEsc(cat) + "\"";
      j += std::string(",\"instrument\":") + (inst ? "true" : "false");
      j += ",\"params\":[";
      const int np = info->getNumDeclaredParameters();
      for (int p = 0; p < np; ++p) {
        const aap::ParameterInformation* pi = info->getDeclaredParameter(p);
        if (!pi) continue;
        if (p) j += ",";
        char b[512];
        std::snprintf(b, sizeof b, "{\"index\":%d,\"id\":%d,\"name\":\"%s\",\"min\":%.9g,\"max\":%.9g,\"default\":%.9g}", p,
                      pi->getId(), jsonEsc(pi->getName()).c_str(), pi->getMinimumValue(), pi->getMaximumValue(),
                      pi->getDefaultValue());
        j += b;
      }
      j += "]}";
    }
    j += "]";
    return strdup(j.c_str());
  } catch (...) {
    return nullptr;
  }
}

void aap_bridge_free(void* p) { std::free(p); }

// Creates an instance of plugin `pluginId` (the AAP unique id) at `sampleRate`. Returns its handle,
// or null with an error in errBuf. Binds the plugin's service (its process is started by Android).
void* aap_bridge_create(const char* pluginId, int sampleRate, char* errBuf, int errCap) {
  try {
    if (!pluginId || !*pluginId) {
      setErr(errBuf, errCap, "empty plugin id");
      return nullptr;
    }
    aap::PluginClient* cl = client();
    globalSnapshot() = aap::PluginListSnapshot::queryServices();
    const aap::PluginInformation* info = globalSnapshot().getPluginInformation(std::string(pluginId));
    if (!info) {
      setErr(errBuf, errCap, std::string("plugin not installed: ") + pluginId);
      return nullptr;
    }
    const std::string pkg = info->getPluginPackageName();
    const std::string cls = info->getPluginLocalName();

    // 1. the plugin service must be connected (bindService on the Java side; aap-core does it)
    void* service = cl->getConnections()->getServiceHandleForConnectedPlugin(pkg, cls);
    if (!service) {
      std::mutex m;
      std::condition_variable cv;
      bool done = false;
      std::string error;
      aap::PluginClientSystem::getInstance()->ensurePluginServiceConnected(
          cl->getConnections(), pkg, [&](std::string& e) {
            std::lock_guard<std::mutex> lk(m);
            error = e;
            done = true;
            cv.notify_all();
          });
      if (!waitFlag(m, cv, done, 12)) {
        setErr(errBuf, errCap,
               "connecting the plugin service timed out\n如果手机是小米/澎湃：设置→应用设置→授权管理→自启动管理 打开该插件 app 的自启动，关联启动/链式启动管理 允许 DS Studio");
        return nullptr;
      }
      if (!error.empty()) {
        setErr(errBuf, errCap,
               "plugin service connection failed: " + error +
               "\n如果手机是小米/澎湃：设置→应用设置→授权管理→自启动管理 打开该插件 app 的自启动，关联启动/链式启动管理 允许 DS Studio");
        return nullptr;
      }
    }

    // 2. instantiate and find the instance aap-core created
    const size_t prev = cl->getInstanceCount();
    aap::Result<int32_t> res = cl->createInstance(std::string(pluginId), true);
    if (!res.isOk()) {
      setErr(errBuf, errCap, "createInstance failed: " + res.error);
      return nullptr;
    }
    aap::PluginInstance* inst = nullptr;
    if (cl->getInstanceCount() > prev) {
      aap::PluginInstance* c = cl->getInstanceByIndex(static_cast<int32_t>(prev));
      if (c && c->getInstanceId() == res.value && c->getPluginInformation() &&
          c->getPluginInformation()->getPluginID() == pluginId) {
        inst = c;
      }
    }
    if (!inst) inst = cl->getInstance(pluginId, res.value);
    if (!inst) {
      setErr(errBuf, errCap, "the created instance was not found");
      return nullptr;
    }
    auto* remote = dynamic_cast<aap::RemotePluginInstance*>(inst);
    if (!remote) {
      setErr(errBuf, errCap, "not a remote (out-of-process) instance");
      return nullptr;
    }

    auto* in = new Instance();
    in->pluginId = pluginId;
    in->packageName = pkg;
    in->localName = cls;
    in->instrument = info->getPrimaryCategory().find("Instrument") != std::string::npos;
    in->inst = inst;
    in->instanceId = res.value;
    in->sampleRate = sampleRate > 0 ? sampleRate : 48000;
    // parameter metadata (declared metadata, the same list the host UI shows)
    const int np = inst->getNumParameters();
    for (int p = 0; p < np; ++p) {
      const aap::ParameterInformation* pi = inst->getParameter(p);
      if (!pi) continue;
      ParamMeta m;
      m.id = pi->getId();
      m.name = pi->getName();
      m.minv = pi->getMinimumValue();
      m.maxv = pi->getMaximumValue();
      m.def = pi->getDefaultValue();
      in->params.push_back(m);
      in->values.push_back(m.def);
    }
    return in;
  } catch (const std::exception& e) {
    setErr(errBuf, errCap, std::string("exception: ") + e.what());
    return nullptr;
  } catch (...) {
    setErr(errBuf, errCap, "unknown exception");
    return nullptr;
  }
}

// The instance's parameters as JSON (same shape as aap_bridge_list's params).
char* aap_bridge_params(void* h) {
  auto* in = static_cast<Instance*>(h);
  if (!in || !in->inst) return nullptr;
  try {
    auto ps = currentParams(in->inst);
    if (!ps.empty()) {
      in->params = ps;
      in->values.resize(ps.size());
      for (size_t i = 0; i < ps.size(); ++i) {
        if (i >= in->values.size() || !(in->values[i] >= 0)) in->values[i] = ps[i].def;
        else in->values[i] = ps[i].def;
      }
    }
    return strdup(jsonParams(in->params).c_str());
  } catch (...) {
    return nullptr;
  }
}

// prepare + state; returns 0 when the instance is ready (INACTIVE)
int aap_bridge_prepare(void* h, int maxFrames, int sampleRate, char* errBuf, int errCap) {
  auto* in = static_cast<Instance*>(h);
  if (!in || !in->inst || in->crashed) {
    setErr(errBuf, errCap, "no instance");
    return -1;
  }
  try {
    const int frames = maxFrames > 0 ? maxFrames : 2048;
    in->sampleRate = sampleRate > 0 ? sampleRate : in->sampleRate;
    if (in->local) {
      auto* local = dynamic_cast<aap::LocalPluginInstance*>(in->inst);
      if (!local) {
        setErr(errBuf, errCap, "not a local instance");
        return -1;
      }
      std::string e = local->beginPrepare();
      if (!e.empty()) {
        setErr(errBuf, errCap, "beginPrepare: " + e);
        return -1;
      }
      in->inst->scanParametersAndBuildList();
      // The local (in-process) instance uses aap-core's service-side buffer store, which expects one shared
      // memory fd per port from a Binder client. We have no client here, so create the port buffers ourselves:
      // without this the buffer has zero ports and the plugin's get_buffer() returns null (it crashed in
      // its MIDI processing on the first block).
      if (auto* store = dynamic_cast<aap::ServicePluginSharedMemoryStore*>(in->inst->getSharedMemoryStore())) {
        const int nports = in->inst->getNumPorts();
        store->resizePortBufferByCount(static_cast<size_t>(nports));
        for (int i = 0; i < nports; ++i) {
          const auto* port = in->inst->getPort(i);
          size_t size = port && port->getContentType() == AAP_CONTENT_TYPE_AUDIO
                            ? static_cast<size_t>(frames) * sizeof(float)
                            : static_cast<size_t>(DEFAULT_CONTROL_BUFFER_SIZE);
          char name[64];
          std::snprintf(name, sizeof name, "aap-port-%d-%d", static_cast<int>(in->inst->getInstanceId()), i);
          int fd = ASharedMemory_create(name, size);
          if (fd < 0) {
            setErr(errBuf, errCap, "port buffer shm create failed");
            return -1;
          }
          store->setPortBufferFD(static_cast<size_t>(i), fd);
          // The fd stays open: the store owns the mapping and keeps the fd numbers for its teardown.
        }
      } else {
        setErr(errBuf, errCap, "no service shared memory store for the local instance");
        return -1;
      }
      e = local->setupPortBuffers(frames);
      if (!e.empty()) {
        setErr(errBuf, errCap, "setupPortBuffers: " + e);
        return -1;
      }
      in->inst->prepare(frames, in->sampleRate);
    } else {
      in->inst->prepare(frames, in->sampleRate);
    }
    in->maxFrames = frames;
    if (in->inst->getInstanceState() != aap::PLUGIN_INSTANTIATION_STATE_INACTIVE) {
      setErr(errBuf, errCap, "prepare did not reach INACTIVE");
      return -1;
    }
    return 0;
  } catch (const std::exception& e) {
    setErr(errBuf, errCap, std::string("prepare exception: ") + e.what());
    return -1;
  } catch (...) {
    setErr(errBuf, errCap, "prepare exception");
    return -1;
  }
}

int aap_bridge_activate(void* h, char* errBuf, int errCap) {
  auto* in = static_cast<Instance*>(h);
  if (!in || !in->inst || in->crashed) {
    setErr(errBuf, errCap, "no instance");
    return -1;
  }
  try {
    in->inst->activate();
    if (in->inst->getInstanceState() != aap::PLUGIN_INSTANTIATION_STATE_ACTIVE) {
      setErr(errBuf, errCap, "activate did not reach ACTIVE");
      return -1;
    }
    return 0;
  } catch (const std::exception& e) {
    setErr(errBuf, errCap, std::string("activate exception: ") + e.what());
    return -1;
  } catch (...) {
    setErr(errBuf, errCap, "activate exception");
    return -1;
  }
}

void aap_bridge_deactivate(void* h) {
  auto* in = static_cast<Instance*>(h);
  if (!in || !in->inst) return;
  try {
    if (in->inst->getInstanceState() == aap::PLUGIN_INSTANTIATION_STATE_ACTIVE) in->inst->deactivate();
  } catch (...) {
  }
}

int aap_bridge_max_frames(void* h) {
  auto* in = static_cast<Instance*>(h);
  if (!in || !in->inst) return 0;
  try {
    auto* buf = in->inst->getAudioPluginBuffer();
    return buf ? buf->num_frames(buf) : 0;
  } catch (...) {
    return 0;
  }
}

int aap_bridge_bus_count(void* h, int kind, int dir) {
  auto* in = static_cast<Instance*>(h);
  if (!in || !in->inst) return 0;
  try {
    auto* buf = in->inst->getAudioPluginBuffer();
    if (!buf) return 0;
    return buf->get_bus_count(buf, kind == 0 ? AAP_BUS_KIND_AUDIO : AAP_BUS_KIND_EVENT,
                              dir == 0 ? AAP_PORT_DIRECTION_INPUT : AAP_PORT_DIRECTION_OUTPUT);
  } catch (...) {
    return 0;
  }
}

int aap_bridge_audio_channel_count(void* h, int dir, int bus) {
  auto* in = static_cast<Instance*>(h);
  if (!in || !in->inst) return 0;
  try {
    auto* buf = in->inst->getAudioPluginBuffer();
    if (!buf) return 0;
    return buf->get_audio_channel_count(buf, dir == 0 ? AAP_PORT_DIRECTION_INPUT : AAP_PORT_DIRECTION_OUTPUT, bus);
  } catch (...) {
    return 0;
  }
}

// The channel buffers of an audio bus (float**), or null when disabled.
float** aap_bridge_audio_channels(void* h, int dir, int bus) {
  auto* in = static_cast<Instance*>(h);
  if (!in || !in->inst) return nullptr;
  try {
    auto* buf = in->inst->getAudioPluginBuffer();
    if (!buf) return nullptr;
    return buf->get_audio_channels(buf, dir == 0 ? AAP_PORT_DIRECTION_INPUT : AAP_PORT_DIRECTION_OUTPUT, bus);
  } catch (...) {
    return nullptr;
  }
}

// Processes `frames` (<= aap_bridge_max_frames). Returns the frames processed, or -1 on failure.
int aap_bridge_process(void* h, int frames) {
  auto* in = static_cast<Instance*>(h);
  if (!in || !in->inst || in->crashed) return -1;
  try {
    auto* buf = in->inst->getAudioPluginBuffer();
    if (!buf) return -1;
    int n = buf->num_frames(buf);
    if (frames > 0 && frames < n) n = frames;
    if (n <= 0) return -1;
    static bool processLogged = false;
    if (!processLogged) {
      processLogged = true;
    }
    // Recover (and report) a crash inside the plugin's processing instead of taking the whole app down.
    int sig = sigsetjmp(g_recover, 1);
    if (sig != 0) {
      in->crashed = true;
      g_recover_active = 0;
      return -1;
    }
    g_recover_active = 1;
    in->inst->process(n, 0);
    g_recover_active = 0;
    return n;
  } catch (...) {
    g_recover_active = 0;
    return -1;
  }
}

// Sends raw UMP words (e.g. a MIDI 1.0 note on/off) to the instance's event input.
int aap_bridge_add_ump(void* h, const uint32_t* words, int byteLen) {
  auto* in = static_cast<Instance*>(h);
  if (!in || !in->inst || !words || byteLen <= 0) return -1;
  try {
    static bool umpLogged = false;
    if (!umpLogged) {
      umpLogged = true;
    }
    in->inst->addEventUmpInput(const_cast<uint32_t*>(words), byteLen);
    return 0;
  } catch (...) {
    return -1;
  }
}

// Reads (and clears) the instance's UMP event output buffer. Returns the number of bytes copied.
int aap_bridge_take_ump(void* h, uint32_t* out, int maxBytes) {
  auto* in = static_cast<Instance*>(h);
  if (!in || !in->inst) return -1;
  try {
    auto* buf = in->inst->getAudioPluginBuffer();
    if (!buf || buf->get_bus_count(buf, AAP_BUS_KIND_EVENT, AAP_PORT_DIRECTION_OUTPUT) <= 0) return 0;
    auto* src = buf->get_event_buffer(buf, AAP_PORT_DIRECTION_OUTPUT, 0);
    const int32_t cap = buf->get_event_buffer_capacity(buf, AAP_PORT_DIRECTION_OUTPUT, 0);
    if (!src || cap <= static_cast<int32_t>(sizeof(AAPMidiBufferHeader))) return 0;
    auto* header = reinterpret_cast<AAPMidiBufferHeader*>(src);
    auto* payload = reinterpret_cast<uint8_t*>(header + 1);
    const size_t available = std::min<size_t>(header->length, static_cast<size_t>(cap) - sizeof(AAPMidiBufferHeader));
    const size_t n = std::min<size_t>(available, static_cast<size_t>(maxBytes));
    if (n > 0 && out) std::memcpy(out, payload, n);
    header->length = 0;
    return static_cast<int>(n);
  } catch (...) {
    return -1;
  }
}

// Sets parameter `index` (0-based, the instance's parameter list order) to normalized 0..1.
int aap_bridge_set_param(void* h, int index, double normalized) {
  auto* in = static_cast<Instance*>(h);
  if (!in || !in->inst) return -1;
  if (index < 0 || static_cast<size_t>(index) >= in->params.size()) return -1;
  try {
    const double n = std::clamp(normalized, 0.0, 1.0);
    const auto& p = in->params[static_cast<size_t>(index)];
    in->values[static_cast<size_t>(index)] = p.minv + n * (p.maxv - p.minv);
    const uint32_t data =
        static_cast<uint32_t>(n * static_cast<double>(UINT32_MAX) + 0.5);
    uint32_t words[4] = {0, 0, 0, 0};
    aapMidi2ParameterSysex8(words, words + 1, words + 2, words + 3, 0, 0, 0, 0, static_cast<uint16_t>(index), data);
    in->inst->addEventUmpInput(static_cast<void*>(words), sizeof(words));
    return 0;
  } catch (...) {
    return -1;
  }
}

// In-process (local) instance: dlopen the plugin's native library (and its siblings), dlsym the AAP factory
// entry point and host it with aap-core's LocalPluginInstance. No Android service / Binder involved.
// `libDir` holds the plugin's other .so files for the soname lookups; `libPath` is the plugin library itself.
void* aap_bridge_create_local(const char* pluginId, const char* libDir, const char* libPath, const char* entryPoint,
                              int sampleRate, char* errBuf, int errCap) {
  try {
    if (!pluginId || !*pluginId || !libPath || !*libPath) {
      setErr(errBuf, errCap, "bad arguments");
      return nullptr;
    }
    globalSnapshot() = aap::PluginListSnapshot::queryServices();
    const aap::PluginInformation* info = globalSnapshot().getPluginInformation(std::string(pluginId));
    if (!info) {
      setErr(errBuf, errCap, std::string("plugin not installed: ") + pluginId);
      return nullptr;
    }
    // Preload the plugin's libraries by absolute path so the plugin library's DT_NEEDED sonames resolve.
    std::string preloadErrors;
    if (libDir && *libDir) {
      DIR* d = opendir(libDir);
      if (d) {
        struct dirent* de;
        while ((de = readdir(d)) != nullptr) {
          std::string name = de->d_name;
          if (name.size() < 4 || name.compare(name.size() - 3, 3, ".so") != 0) continue;
          std::string p = std::string(libDir) + "/" + name;
          if (p == libPath) continue;
          // Skip aap-core's own libraries and the engine pieces: our process already has its own copies (loading
          // a second copy from the plugin's directory would be wrong), and JUCE plugins do not need them.
          static const char* skip[] = {"libandroidaudioplugin.so", "libandroidaudioplugin-manager.so",
                                       "libaapmidideviceservice.so", "libandroidaudioplugin-js-controller.so",
                                       "libandroidx.graphics.path.so", "liboboe.so", "libc++_shared.so"};
          bool blocked = false;
          for (const char* sname : skip) {
            if (name == sname) {
              blocked = true;
              break;
            }
          }
          if (blocked) continue;
          void* h = dlopen(p.c_str(), RTLD_LAZY | RTLD_GLOBAL);
          if (!h) {
            preloadErrors += name;
            preloadErrors += ": ";
            const char* e = dlerror();
            preloadErrors += e ? e : "?";
            preloadErrors += "; ";
          }
        }
        closedir(d);
      }
    }
    installCrashHandler();
    auto* localInfo = new aap::PluginInformation(
        false, info->getPluginPackageName().c_str(), info->getPluginLocalName().c_str(), info->getDisplayName().c_str(),
        info->getDeveloperName().c_str(), info->getVersion().c_str(), info->getPluginID().c_str(), libPath,
        entryPoint ? entryPoint : "", "", info->getPrimaryCategory().c_str(), info->getUiViewFactory().c_str(),
        info->getUiActivity().c_str(), info->getUiWeb().c_str());
    // Load the factory ourselves, one logged step at a time (a crash in JUCE's native library is likely here).
    dlerror();
    void* handle = dlopen(libPath, RTLD_LAZY | RTLD_GLOBAL);
    if (!handle) {
      const char* e = dlerror();
      std::string msg = std::string("dlopen failed: ") + (e ? e : "?");
      delete localInfo;
      setErr(errBuf, errCap, msg);
      return nullptr;
    }
    const char* ep = entryPoint && *entryPoint ? entryPoint : "GetAndroidAudioPluginFactory";
    dlerror();
    void* fn = dlsym(handle, ep);
    if (!fn) {
      const char* e = dlerror();
      std::string msg = std::string("dlsym(") + ep + ") failed: " + (e ? e : "?");
      delete localInfo;
      setErr(errBuf, errCap, msg);
      return nullptr;
    }
    {
      Dl_info di{};
      if (dladdr(fn, &di) && di.dli_fbase) g_plugin_base = reinterpret_cast<uintptr_t>(di.dli_fbase);
    }
    using FactoryGetter = AndroidAudioPluginFactory* (*)();
    auto getter = reinterpret_cast<FactoryGetter>(fn);
    AndroidAudioPluginFactory* factory = getter();
    if (!factory) {
      delete localInfo;
      setErr(errBuf, errCap, "factory getter returned null");
      return nullptr;
    }
    aap::LocalPluginInstance* localInst = localHost()->makeLocal(localInfo, factory, nextLocalInstanceId());
    aap::PluginInstance* inst = localInst;
    // The service-side sequence (AudioPluginInterfaceImpl::endCreate):
    // setupAAPXSInstances -> completeInstantiation -> setupAAPXS -> startPortConfiguration.
    if (!localInst->setupAAPXSInstances()) {
      localHost()->destroyInstance(inst);
      delete localInfo;
      setErr(errBuf, errCap, "setupAAPXSInstances failed");
      return nullptr;
    }
    inst->completeInstantiation();
    if (inst->getInstanceState() != aap::PLUGIN_INSTANTIATION_STATE_UNPREPARED) {
      localHost()->destroyInstance(inst);
      delete localInfo;
      setErr(errBuf, errCap, "completeInstantiation failed (plugin factory returned no backend)");
      return nullptr;
    }
    inst->setupAAPXS();
    inst->startPortConfiguration();
    auto* in = new Instance();
    in->pluginId = pluginId;
    in->packageName = info->getPluginPackageName();
    in->localName = info->getPluginLocalName();
    in->instrument = info->getPrimaryCategory().find("Instrument") != std::string::npos;
    in->inst = inst;
    in->local = true;
    in->ownedInfo = localInfo;
    in->sampleRate = sampleRate > 0 ? sampleRate : 48000;
    in->params = currentParams(inst);
    in->values.assign(in->params.size(), 0.0);
    for (size_t i = 0; i < in->params.size(); ++i) in->values[i] = in->params[i].def;
    return in;
  } catch (const std::exception& e) {
    setErr(errBuf, errCap, std::string("local create exception: ") + e.what());
    return nullptr;
  } catch (...) {
    setErr(errBuf, errCap, "local create: unknown exception");
    return nullptr;
  }
}

void aap_bridge_destroy(void* h) {
  auto* in = static_cast<Instance*>(h);
  if (!in) return;
  if (in->crashed) {
    // A crashed instance's aap-core state may be half-updated: do not run its teardown (it would hang or crash);
    // leak it instead (one plugin instance for the rest of the process).
    delete in;
    return;
  }
  try {
    if (in->inst) {
      if (in->inst->getInstanceState() == aap::PLUGIN_INSTANTIATION_STATE_ACTIVE) in->inst->deactivate();
      if (in->local)
        localHost()->destroyInstance(in->inst);
      else if (aap::PluginClient* cl = client())
        cl->destroyInstance(in->inst);
    }
  } catch (...) {
  }
  delete in->ownedInfo;
  delete in;
}

}  // extern "C"
