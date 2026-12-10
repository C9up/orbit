// The JS side of an orbit app without React Native: a Hermes runtime on the
// thread that calls JsHost.nativeRun, the primitives a browser's globals are
// built on (timers, microtasks, a clock, a log, vsync), orbit's module, the
// app's bytecode bundle, then the loop that runs posted tasks and due
// timers. `@c9up/orbit/hermes` builds the web APIs on these primitives.

#include "jshost.h"
#include "devtools.h"
#include "../orbit_jsi.h"

#include <android/asset_manager.h>
#include <android/asset_manager_jni.h>
#include <android/log.h>
#include <android/trace.h>
#include <fcntl.h>
#include <sys/mman.h>
#include <sys/stat.h>
#include <unistd.h>
#include <fbjni/fbjni.h>
#include <hermes/hermes.h>
#include <jni.h>

#include <chrono>
#include <condition_variable>
#include <cstring>
#include <deque>
#include <map>
#include <memory>
#include <mutex>
#include <set>
#include <string>
#include <utility>
#include <vector>

namespace jsi = facebook::jsi;

namespace jshost {

namespace {

using Clock = std::chrono::steady_clock;

constexpr const char* kTag = "OrbitJS";

// Tasks from any thread.
std::mutex gMutex;
std::condition_variable gWake;
std::deque<Task> gTasks;

// Timers: the JS thread's own, no lock.
struct Timer {
  std::shared_ptr<jsi::Function> fn;
  std::shared_ptr<std::vector<jsi::Value>> args;
  Clock::duration interval;
  bool repeat;
  Clock::time_point due;
  int nesting;
};
std::map<double, Timer> gTimers;
std::set<std::pair<Clock::time_point, double>> gDue;
double gNextTimer = 1;
Clock::time_point gOrigin = Clock::now();
// How deep the timer running now was nested in other timers: past 5 levels
// a timer waits at least 4 ms, as in a browser (HTML, timer initialisation).
int gNesting = 0;

// JsHost.requestFrame, called from the JS thread (a Java thread).
jclass gHostClass = nullptr;
jmethodID gRequestFrame = nullptr;

struct Section {
  explicit Section(const char* name) { ATrace_beginSection(name); }
  ~Section() { ATrace_endSection(); }
};

void logError(const char* where, const std::string& what) {
  __android_log_print(ANDROID_LOG_ERROR, kTag, "%s: %s", where, what.c_str());
}

// Runs `f`, logs what it throws, then runs the promise jobs it queued: what
// a browser does after each task.
template <class F>
void guarded(jsi::Runtime& rt, const char* where, F&& f) {
  try {
    f();
  } catch (const jsi::JSError& e) {
    logError(where, e.getMessage() + "\n" + e.getStack());
  } catch (const std::exception& e) {
    logError(where, e.what());
  }
  for (;;) {
    try {
      if (rt.drainMicrotasks()) {
        return;
      }
    } catch (const jsi::JSError& e) {
      logError("microtask", e.getMessage() + "\n" + e.getStack());
    } catch (const std::exception& e) {
      logError("microtask", e.what());
      return;
    }
  }
}

double addTimer(jsi::Runtime& rt, const jsi::Value* args, size_t count, bool repeat) {
  if (count == 0 || !args[0].isObject() || !args[0].asObject(rt).isFunction(rt)) {
    throw jsi::JSError(rt, "timer callback must be a function");
  }
  double ms = count > 1 && args[1].isNumber() ? args[1].getNumber() : 0;
  if (!(ms > 0)) {
    ms = 0;
  }
  if (gNesting >= 5 && ms < 4) {
    ms = 4;
  }
  auto extra = std::make_shared<std::vector<jsi::Value>>();
  for (size_t i = 2; i < count; i++) {
    extra->emplace_back(rt, args[i]);
  }
  double id = gNextTimer++;
  auto interval = std::chrono::duration_cast<Clock::duration>(std::chrono::duration<double, std::milli>(ms));
  Timer timer{
      std::make_shared<jsi::Function>(args[0].asObject(rt).asFunction(rt)), extra, interval, repeat,
      Clock::now() + interval, gNesting + 1};
  gDue.emplace(timer.due, id);
  gTimers.emplace(id, std::move(timer));
  return id;
}

jsi::Value clearTimer(jsi::Runtime&, const jsi::Value&, const jsi::Value* args, size_t count) {
  if (count > 0 && args[0].isNumber()) {
    auto it = gTimers.find(args[0].getNumber());
    if (it != gTimers.end()) {
      gDue.erase({it->second.due, it->first});
      gTimers.erase(it);
    }
  }
  return jsi::Value::undefined();
}

void setFunction(jsi::Runtime& rt, jsi::Object& target, const char* name, unsigned arity, jsi::HostFunctionType fn) {
  target.setProperty(
      rt, name, jsi::Function::createFromHostFunction(rt, jsi::PropNameID::forAscii(rt, name), arity, std::move(fn)));
}

void installGlobals(jsi::Runtime& rt, float width, float height) {
  jsi::Object global = rt.global();
  setFunction(rt, global, "setTimeout", 2, [](jsi::Runtime& rt, const jsi::Value&, const jsi::Value* a, size_t n) {
    return jsi::Value(addTimer(rt, a, n, false));
  });
  setFunction(rt, global, "setInterval", 2, [](jsi::Runtime& rt, const jsi::Value&, const jsi::Value* a, size_t n) {
    return jsi::Value(addTimer(rt, a, n, true));
  });
  setFunction(rt, global, "clearTimeout", 1, clearTimer);
  setFunction(rt, global, "clearInterval", 1, clearTimer);
  setFunction(rt, global, "queueMicrotask", 1, [](jsi::Runtime& rt, const jsi::Value&, const jsi::Value* a, size_t n) {
    if (n == 0 || !a[0].isObject() || !a[0].asObject(rt).isFunction(rt)) {
      throw jsi::JSError(rt, "queueMicrotask expects a function");
    }
    rt.queueMicrotask(a[0].asObject(rt).asFunction(rt));
    return jsi::Value::undefined();
  });
  // Milliseconds since the process's JS began, for `performance.now()` (@c9up/orbit/hermes).
  setFunction(rt, global, "__jshostNow", 0, [](jsi::Runtime&, const jsi::Value&, const jsi::Value*, size_t) {
    return jsi::Value(std::chrono::duration<double, std::milli>(Clock::now() - gOrigin).count());
  });
  // `console` (@c9up/orbit/hermes) writes through it: level 0 debug to 3 error,
  // the formatted text, then the values logged (for a debug build's DevTools).
  setFunction(rt, global, "__jshostLog", 3, [](jsi::Runtime& rt, const jsi::Value&, const jsi::Value* a, size_t n) {
    static const int kPriority[] = {ANDROID_LOG_DEBUG, ANDROID_LOG_INFO, ANDROID_LOG_WARN, ANDROID_LOG_ERROR};
    int level = n > 0 && a[0].isNumber() ? static_cast<int>(a[0].getNumber()) : 1;
    std::string text = n > 1 ? a[1].toString(rt).utf8(rt) : std::string();
    __android_log_write(kPriority[level < 0 ? 0 : level > 3 ? 3 : level], kTag, text.c_str());
    // A debug build's DevTools console: the values logged, else the text.
    if (n > 2) {
      devtools::console(rt, level, a + 2, n - 2);
    } else if (n > 1) {
      devtools::console(rt, level, a + 1, 1);
    }
    return jsi::Value::undefined();
  });
  // One vsync callback (Choreographer) for `requestAnimationFrame`: the frame
  // reaches JS as `__jshostFrame(ms)`, ms in `__jshostNow`'s clock.
  setFunction(rt, global, "__jshostRequestFrame", 0, [](jsi::Runtime&, const jsi::Value&, const jsi::Value*, size_t) {
    JNIEnv* env = facebook::jni::Environment::current();
    env->CallStaticVoidMethod(gHostClass, gRequestFrame);
    if (env->ExceptionCheck()) {
      env->ExceptionDescribe();
      env->ExceptionClear();
    }
    return jsi::Value::undefined();
  });
  jsi::Object viewport(rt);
  viewport.setProperty(rt, "width", static_cast<double>(width));
  viewport.setProperty(rt, "height", static_cast<double>(height));
  global.setProperty(rt, "__orbitViewport", viewport);
}

// The bundle, read where the APK holds it (stored uncompressed: mapped).
class AssetBuffer : public jsi::Buffer {
 public:
  explicit AssetBuffer(AAsset* asset) : asset_(asset) {
    const void* mapped = AAsset_getBuffer(asset_);
    size_ = static_cast<size_t>(AAsset_getLength(asset_));
    // Hermes reads bytecode in place: it wants it 8-byte aligned.
    if (reinterpret_cast<uintptr_t>(mapped) % 8 == 0) {
      data_ = static_cast<const uint8_t*>(mapped);
    } else {
      copy_.resize((size_ + 7) / 8);
      std::memcpy(copy_.data(), mapped, size_);
      data_ = reinterpret_cast<const uint8_t*>(copy_.data());
    }
  }
  ~AssetBuffer() override { AAsset_close(asset_); }
  size_t size() const override { return size_; }
  const uint8_t* data() const override { return data_; }

 private:
  AAsset* asset_;
  size_t size_ = 0;
  const uint8_t* data_ = nullptr;
  std::vector<uint64_t> copy_;
};

// A bundle in a file (an update robledo staged): mapped, page-aligned.
class FileBuffer : public jsi::Buffer {
 public:
  static std::shared_ptr<FileBuffer> open(const std::string& path) {
    int fd = ::open(path.c_str(), O_RDONLY | O_CLOEXEC);
    if (fd < 0) {
      return nullptr;
    }
    struct stat st {};
    if (fstat(fd, &st) != 0 || st.st_size <= 0) {
      ::close(fd);
      return nullptr;
    }
    void* mapped = mmap(nullptr, static_cast<size_t>(st.st_size), PROT_READ, MAP_PRIVATE, fd, 0);
    ::close(fd);
    if (mapped == MAP_FAILED) {
      return nullptr;
    }
    return std::shared_ptr<FileBuffer>(new FileBuffer(mapped, static_cast<size_t>(st.st_size)));
  }
  ~FileBuffer() override { munmap(data_, size_); }
  size_t size() const override { return size_; }
  const uint8_t* data() const override { return static_cast<const uint8_t*>(data_); }

 private:
  FileBuffer(void* data, size_t size) : data_(data), size_(size) {}
  void* data_;
  size_t size_;
};

[[noreturn]] void loop(jsi::Runtime& rt) {
  for (;;) {
    std::deque<Task> tasks;
    {
      std::unique_lock<std::mutex> lock(gMutex);
      auto ready = [] { return !gTasks.empty(); };
      if (gDue.empty()) {
        gWake.wait(lock, ready);
      } else {
        gWake.wait_until(lock, gDue.begin()->first, ready);
      }
      tasks.swap(gTasks);
    }
    for (Task& task : tasks) {
      guarded(rt, "task", [&] { task(rt); });
    }
    Clock::time_point now = Clock::now();
    while (!gDue.empty() && gDue.begin()->first <= now) {
      double id = gDue.begin()->second;
      gDue.erase(gDue.begin());
      auto it = gTimers.find(id);
      if (it == gTimers.end()) {
        continue;
      }
      std::shared_ptr<jsi::Function> fn = it->second.fn;
      std::shared_ptr<std::vector<jsi::Value>> args = it->second.args;
      int nesting = it->second.nesting;
      if (it->second.repeat) {
        it->second.due = now + it->second.interval;
        gDue.emplace(it->second.due, id);
      } else {
        gTimers.erase(it);
      }
      gNesting = nesting;
      guarded(rt, "timer", [&] {
        fn->call(rt, static_cast<const jsi::Value*>(args->data()), args->size());
      });
      gNesting = 0;
    }
  }
}

} // namespace

void post(Task task) {
  {
    std::lock_guard<std::mutex> lock(gMutex);
    gTasks.push_back(std::move(task));
  }
  gWake.notify_one();
}

} // namespace jshost

extern "C" JNIEXPORT jint JNI_OnLoad(JavaVM* vm, void*) {
  return facebook::jni::initialize(vm, [] {});
}

extern "C" JNIEXPORT void JNICALL Java_com_c9up_orbit_host_JsHost_nativeFrame(JNIEnv*, jclass, jlong frameTimeNanos) {
  using namespace jshost;
  // Choreographer's frame time is System.nanoTime, CLOCK_MONOTONIC: the
  // clock steady_clock reads on Android.
  double ms = std::chrono::duration<double, std::milli>(
                  std::chrono::nanoseconds(frameTimeNanos) - gOrigin.time_since_epoch())
                  .count();
  post([ms](jsi::Runtime& rt) {
    jsi::Value frame = rt.global().getProperty(rt, "__jshostFrame");
    if (frame.isObject() && frame.asObject(rt).isFunction(rt)) {
      frame.asObject(rt).asFunction(rt).call(rt, ms);
    }
  });
}

namespace {

std::string text(JNIEnv* env, jstring value) {
  if (value == nullptr) {
    return {};
  }
  const char* chars = env->GetStringUTFChars(value, nullptr);
  std::string out(chars);
  env->ReleaseStringUTFChars(value, chars);
  return out;
}

} // namespace

// One of three bundles, by what JsHost found: `source` (JS text from the dev
// server, debug builds), `file` (bytecode robledo staged), else the APK's
// asset `asset`. `url` names it in stack traces.
extern "C" JNIEXPORT void JNICALL Java_com_c9up_orbit_host_JsHost_nativeRun(
    JNIEnv* env, jclass host, jobject assets, jstring asset, jstring file, jbyteArray source, jstring url,
    jfloat width, jfloat height) {
  using namespace jshost;
  gHostClass = static_cast<jclass>(env->NewGlobalRef(host));
  gRequestFrame = env->GetStaticMethodID(gHostClass, "requestFrame", "()V");
  std::string sourceUrl = text(env, url);

  std::shared_ptr<const jsi::Buffer> buffer;
  if (source != nullptr) {
    jsize length = env->GetArrayLength(source);
    std::string js(static_cast<size_t>(length), '\0');
    env->GetByteArrayRegion(source, 0, length, reinterpret_cast<jbyte*>(js.data()));
    buffer = std::make_shared<jsi::StringBuffer>(std::move(js));
  } else if (file != nullptr) {
    std::string path = text(env, file);
    buffer = FileBuffer::open(path);
    if (buffer == nullptr) {
      logError("bundle", "cannot read " + path);
      return;
    }
  } else {
    // The Java AssetManager outlives the loop: AAssetManager is only valid while it lives.
    AAssetManager* manager = AAssetManager_fromJava(env, env->NewGlobalRef(assets));
    std::string name = text(env, asset);
    AAsset* opened = AAssetManager_open(manager, name.c_str(), AASSET_MODE_BUFFER);
    if (opened == nullptr) {
      logError("bundle", "no asset " + name);
      return;
    }
    buffer = std::make_shared<AssetBuffer>(opened);
  }

  std::unique_ptr<facebook::hermes::HermesRuntime> runtime;
  {
    Section section("jshost.runtime");
    // Block scoping: a debug build runs the dev server's JS source, which the
    // runtime compiles itself; without it every `let`/`const` of a loop is one
    // binding, and closures made in the loop all see its last value. Release
    // bytecode gets the same from hermesc's -Xes6-block-scoping.
    auto builder = ::hermes::vm::RuntimeConfig::Builder().withMicrotaskQueue(true).withES6BlockScoping(true);
#ifdef ORBIT_DEVTOOLS
    // The debugger resolves a breakpoint only in functions already compiled,
    // and not again when a lazy one compiles later: compiled all at once, the
    // source of a debug build takes breakpoints anywhere.
    builder.withCompilationMode(::hermes::vm::CompilationMode::ForceEagerCompilation);
#endif
    auto config = builder.build();
    runtime = facebook::hermes::makeHermesRuntime(config);
  }
  jsi::Runtime& rt = *runtime;
  // Before the bundle, so the debugger knows its script.
  devtools::start(*runtime);
  installGlobals(rt, width, height);
  orbit::install(rt, [](orbit::Task task) { post(std::move(task)); });
  if (orbit::installApp != nullptr) {
    guarded(rt, "installApp", [&] { orbit::installApp(rt); });
  }
  {
    Section section("jshost.bundle");
    guarded(rt, "bundle", [&] { rt.evaluateJavaScript(buffer, sourceUrl); });
  }
  loop(rt);
}
