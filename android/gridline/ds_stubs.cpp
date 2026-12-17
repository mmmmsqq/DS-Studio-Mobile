// Android shims for the DS CLAP build: the desktop-only parts (VST3/VST2 hosting,
// child processes, crash reporting) are not used by the pack DSP; they get stubs
// so the plugin links and every pack effect/instrument runs.
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <string>
#include <vector>

#include <pthread.h>
#include <filesystem>
#include <fstream>
#include <chrono>
#include "core/DataFolder.h"
#include <sys/mman.h>
#include <unistd.h>

#include "core/Platform.h"
#include "core/ThreadName.h"
#include "core/CrashInternal.h"
#include "host/HostedPlugins.h"
#include "host/PluginGroups.h"
#include "host/PluginPrefs.h"
#include "host/Backend.h"
#include "host/PluginScan.h"
#include "host/PluginIdentity.h"
#include "host/CrossFormat.h"
#include "host/sandbox/NetBlock.h"
#include "core/UpdateVerify.h"

namespace gl::threads {
std::atomic<bool> gCountWakes{false};
void setName(const char* name) noexcept { pthread_setname_np(pthread_self(), name); }
void wokeSlow() noexcept {}
}  // namespace gl::threads

namespace gl::platform {
double parseDouble(const char* s, char** end) { return std::strtod(s, end); }
std::string formatDouble(const char* fmt, double v) {
  char b[96];
  std::snprintf(b, sizeof b, fmt, v);
  return b;
}
std::string executablePath() {
  char b[1024];
  ssize_t n = readlink("/proc/self/exe", b, sizeof b - 1);
  if (n <= 0) return {};
  b[n] = 0;
  return b;
}
void Process::kill() {}
bool Process::wait(double) { return true; }
bool Process::start(const std::string&, const std::vector<std::string>&, unsigned, const std::vector<std::intptr_t>&) {
  return false;
}
Process::~Process() {}
const char* homeEnv() {
  const char* h = std::getenv("HOME");
  return h ? h : "";
}
std::string dataRoot() {
  const char* d = std::getenv("DS_DATA_ROOT");
  return d ? d : "";
}
std::string cacheRoot() {
  const char* c = std::getenv("DS_CACHE_ROOT");
  return c ? c : "";
}
int processId() { return static_cast<int>(::getpid()); }
void* zeroedPages(std::size_t bytes) {
  void* p = ::mmap(nullptr, bytes, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANON, -1, 0);
  return p == MAP_FAILED ? nullptr : p;
}
void releasePages(void* p, std::size_t bytes) {
  if (p) ::munmap(p, bytes);
}
std::string configRoot() {
  const char* c = std::getenv("DS_CONFIG_ROOT");
  return c ? c : "";
}
void lowerThisThreadPriority() {}
void lowerThisThreadPriorityOnTime() {}
bool writable(const std::string&) { return true; }
bool replaceFile(const std::string& from, const std::string& to, std::string* err) {
  std::error_code ec;
  std::filesystem::rename(from, to, ec);
  if (ec) {
    if (err) *err = ec.message();
    return false;
  }
  return true;
}
}  // namespace gl::platform

namespace gl::crash::detail::plat {
const char* threadRole() noexcept { return "main"; }
}  // namespace gl::crash::detail::plat

namespace gl::host {
















bool networkBlockAvailable() { return false; }

}  // namespace gl::host


// ---- more platform/host stubs for the offscreen editor build ----
namespace gl::platform {
std::string getEnv(const char* name) {
  const char* v = std::getenv(name);
  return v ? v : "";
}
std::string homeDir() {
  const char* h = homeEnv();
  return h ? h : ".";
}
std::string defaultConfigRoot() { return configRoot(); }
const datafolder::Info& dataFolder() {
  static datafolder::Info info;
  return info;
}
bool writePrivateFile(const std::string& path, const std::string& data) {
  std::ofstream f(path, std::ios::binary);
  if (!f) return false;
  f.write(data.data(), static_cast<std::streamsize>(data.size()));
  return static_cast<bool>(f);
}
std::int64_t fileTimeSeconds(std::filesystem::file_time_type t) {
  auto s = std::chrono::time_point_cast<std::chrono::seconds>(
      t - std::filesystem::file_time_type::clock::now() + std::chrono::system_clock::now());
  return s.time_since_epoch().count();
}
double cpuSeconds() { return 0; }
double peakRssMb() { return 0; }
std::uint64_t physicalMemoryBytes() { return 0; }
std::uint64_t availableMemoryBytes() { return 0; }
bool backgroundThisThread() { return false; }
void normalThisThread() {}
ThreadLift::ThreadLift(std::thread&) {}
ThreadLift::~ThreadLift() {}
bool FileLock::tryLock(const std::string&, Mode) { return true; }
void FileLock::unlock() {}
void Process::killTree() {}
std::string ExitStatus::describe() const { return ""; }
std::uint64_t Process::treeMemoryBytes() const { return 0; }
bool Process::treeMemoryLimitHit() const { return false; }
}  // namespace gl::platform

namespace gl::crash::detail::plat {
void installHandlers(bool) {}
void refreshModules() {}
void sampleUiStack(ReportInfo&) {}
void noteAudioThread() noexcept {}
void ignoreStackLookForTest() {}
void* mapFile(const std::string&, size_t, bool) { return nullptr; }
void unmapFile(void*, size_t) {}
void spawnSentinel(const std::string&, const std::string&, const std::string&) {}
void closeSentinelLink() {}
bool waitParent(const char*, int) { return false; }
uint32_t parentExitCode(const char*) { return 0; }
void detachSentinel() {}
void endProcess(int64_t) {}
bool alive(int64_t) { return false; }
bool spawnDetached(const std::string&, const std::vector<std::string>&) { return false; }
std::string selfPath() { return {}; }
std::string osDescription() { return {}; }
const char* archName() noexcept { return "aarch64"; }
void rescueNow() {}
void forceCrash(const std::string&) {}
void sleepMs(int) {}
void currentStack(ReportInfo&) {}
void currentThreadName(char* out, size_t cap) {
  if (out && cap) out[0] = 0;
}
bool writeFileAtomic(const char*, const char*, const ReportInfo&) noexcept { return false; }
std::int64_t unixTime() noexcept { return 0; }
std::int64_t currentPid() noexcept { return static_cast<std::int64_t>(::getpid()); }
}  // namespace gl::crash::detail::plat
