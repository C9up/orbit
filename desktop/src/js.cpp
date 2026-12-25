// The app's JS: a Hermes runtime on its own thread, the primitives
// `@c9up/orbit/hermes` builds a browser's globals on, orbit's host on
// `globalThis.__orbitHost`, then the loop that runs events, frames and
// timers. The desktop's counterpart of android/src/main/cpp/host/jshost.cpp
// and orbit_jsi.cpp, without JNI.

#include <hermes/hermes.h>
#include <jsi/jsi.h>

#include <algorithm>
#include <chrono>
#include <condition_variable>
#include <cstdint>
#include <deque>
#include <functional>
#include <map>
#include <memory>
#include <mutex>
#include <optional>
#include <set>
#include <string>
#include <utility>
#include <vector>

#include "../../android/src/main/cpp/orbit_host.h"
#include "intl.h"

namespace jsi = facebook::jsi;

// The window's side (js.rs).
extern "C" {
void desktop_ops(OrbitBuf ops);
void desktop_scroll(int32_t tag, float by, bool toEnd);
void desktop_scroll_to(int32_t tag, float y, bool smooth);
void desktop_wake();
void desktop_image_bytes(int32_t tag, const uint8_t* data, size_t len);
void desktop_request_frame();
void desktop_listening();
void desktop_key_answer(int32_t id, bool prevented);
void desktop_cursor(const uint8_t* name, size_t len);
void desktop_log(int32_t level, const uint8_t* text, size_t len);
// modules.rs. False: the app has no such module.
bool desktop_module_describe(const uint8_t* name, size_t len, OrbitBuf* out);
void desktop_module_call(int32_t module, int32_t method, const uint8_t* args, size_t len, OrbitBuf* out);
// `orbit_js_settle` answers `call`, once.
void desktop_module_start(int32_t module, int32_t method, const uint8_t* args, size_t len, double call);
}

namespace {

using Clock = std::chrono::steady_clock;
using Task = std::function<void(jsi::Runtime&)>;

struct Timer {
  std::shared_ptr<jsi::Function> fn;
  std::shared_ptr<std::vector<jsi::Value>> args;
  Clock::duration interval;
  bool repeat;
  Clock::time_point due;
  int nesting;
};

struct Host {
  // Tasks from any thread.
  std::mutex mutex;
  std::condition_variable wake;
  std::deque<Task> tasks;
  // The rest is the JS thread's own.
  std::map<double, Timer> timers;
  std::set<std::pair<Clock::time_point, double>> due;
  double nextTimer = 1;
  Clock::time_point origin = Clock::now();
  // Past 5 nested timers one waits at least 4 ms, as in a browser.
  int nesting = 0;
  std::unique_ptr<jsi::Function> handler;
  std::unique_ptr<jsi::Function> emitter;
  // Who waits for the modules' answers.
  std::map<double, std::shared_ptr<jsi::Function>> calls;
  double nextCall = 1;
};

// Never freed: the process may exit while the JS thread is still running.
Host& host() {
  static Host* instance = new Host();
  return *instance;
}

void log(int32_t level, const std::string& text) {
  desktop_log(level, reinterpret_cast<const uint8_t*>(text.data()), text.size());
}

void post(Task task) {
  {
    std::lock_guard<std::mutex> lock(host().mutex);
    host().tasks.push_back(std::move(task));
  }
  host().wake.notify_one();
}

// Runs `f`, logs what it throws, then runs the promise jobs it queued: what
// a browser does after each task. False when `f` threw.
template <class F>
bool guarded(jsi::Runtime& rt, F&& f) {
  bool ok = true;
  try {
    f();
  } catch (const jsi::JSError& e) {
    log(3, "Uncaught " + e.getMessage() + "\n" + e.getStack());
    ok = false;
  } catch (const std::exception& e) {
    log(3, e.what());
    ok = false;
  }
  for (;;) {
    try {
      if (rt.drainMicrotasks()) {
        return ok;
      }
    } catch (const jsi::JSError& e) {
      log(3, "Uncaught " + e.getMessage() + "\n" + e.getStack());
    } catch (const std::exception& e) {
      log(3, e.what());
      return false;
    }
  }
}

std::string takeString(OrbitBuf buf) {
  std::string s(reinterpret_cast<const char*>(buf.ptr), buf.len);
  orbit_buf_free(buf);
  return s;
}

int32_t i32(const jsi::Value& value) {
  return static_cast<int32_t>(value.asNumber());
}

std::vector<double> numbers(jsi::Runtime& rt, const jsi::Value& value) {
  jsi::Array array = value.asObject(rt).asArray(rt);
  std::vector<double> out(array.size(rt));
  for (size_t i = 0; i < out.size(); i++) {
    out[i] = array.getValueAtIndex(rt, i).asNumber();
  }
  return out;
}

using Method = jsi::Value (*)(jsi::Runtime&, const jsi::Value*);

// `arity` arguments are there when `method` is called.
void method(jsi::Runtime& rt, jsi::Object& target, const char* name, unsigned arity, Method method) {
  target.setProperty(
      rt, name,
      jsi::Function::createFromHostFunction(
          rt, jsi::PropNameID::forAscii(rt, name), arity,
          [name, arity, method](jsi::Runtime& rt, const jsi::Value&, const jsi::Value* args, size_t count) {
            if (count < arity) {
              throw jsi::JSError(rt, std::string("[orbit] ") + name + " expects " + std::to_string(arity) + " arguments");
            }
            return method(rt, args);
          }));
}

double addTimer(jsi::Runtime& rt, const jsi::Value* args, size_t count, bool repeat) {
  Host& h = host();
  if (count == 0 || !args[0].isObject() || !args[0].asObject(rt).isFunction(rt)) {
    throw jsi::JSError(rt, "timer callback must be a function");
  }
  double ms = count > 1 && args[1].isNumber() ? args[1].getNumber() : 0;
  if (!(ms > 0)) {
    ms = 0;
  }
  if (h.nesting >= 5 && ms < 4) {
    ms = 4;
  }
  // A browser's longest delay; a longer one would overflow the clock.
  ms = std::min(ms, 2147483647.0);
  auto extra = std::make_shared<std::vector<jsi::Value>>();
  for (size_t i = 2; i < count; i++) {
    extra->emplace_back(rt, args[i]);
  }
  double id = h.nextTimer++;
  auto interval = std::chrono::duration_cast<Clock::duration>(std::chrono::duration<double, std::milli>(ms));
  Timer timer{
      std::make_shared<jsi::Function>(args[0].asObject(rt).asFunction(rt)), extra, interval, repeat,
      Clock::now() + interval, h.nesting + 1};
  h.due.emplace(timer.due, id);
  h.timers.emplace(id, std::move(timer));
  return id;
}

jsi::Value clearTimer(jsi::Runtime&, const jsi::Value&, const jsi::Value* args, size_t count) {
  Host& h = host();
  if (count > 0 && args[0].isNumber()) {
    auto it = h.timers.find(args[0].getNumber());
    if (it != h.timers.end()) {
      h.due.erase({it->second.due, it->first});
      h.timers.erase(it);
    }
  }
  return jsi::Value::undefined();
}

void installTimers(jsi::Runtime& rt, jsi::Object& global) {
  auto set = [&](const char* name, unsigned arity, jsi::HostFunctionType fn) {
    global.setProperty(
        rt, name, jsi::Function::createFromHostFunction(rt, jsi::PropNameID::forAscii(rt, name), arity, std::move(fn)));
  };
  set("setTimeout", 2, [](jsi::Runtime& rt, const jsi::Value&, const jsi::Value* a, size_t n) {
    return jsi::Value(addTimer(rt, a, n, false));
  });
  set("setInterval", 2, [](jsi::Runtime& rt, const jsi::Value&, const jsi::Value* a, size_t n) {
    return jsi::Value(addTimer(rt, a, n, true));
  });
  set("clearTimeout", 1, clearTimer);
  set("clearInterval", 1, clearTimer);
}

void installGlobals(jsi::Runtime& rt, float width, float height) {
  jsi::Object global = rt.global();
  installTimers(rt, global);
  method(rt, global, "queueMicrotask", 1, [](jsi::Runtime& rt, const jsi::Value* a) {
    rt.queueMicrotask(a[0].asObject(rt).asFunction(rt));
    return jsi::Value::undefined();
  });
  method(rt, global, "__jshostNow", 0, [](jsi::Runtime&, const jsi::Value*) {
    return jsi::Value(std::chrono::duration<double, std::milli>(Clock::now() - host().origin).count());
  });
  method(rt, global, "__jshostLog", 2, [](jsi::Runtime& rt, const jsi::Value* a) {
    log(i32(a[0]), a[1].toString(rt).utf8(rt));
    return jsi::Value::undefined();
  });
  // The window's next frame, for `requestAnimationFrame`: orbit_js_frame.
  method(rt, global, "__jshostRequestFrame", 0, [](jsi::Runtime&, const jsi::Value*) {
    desktop_request_frame();
    return jsi::Value::undefined();
  });
  jsi::Object viewport(rt);
  viewport.setProperty(rt, "width", static_cast<double>(width));
  viewport.setProperty(rt, "height", static_cast<double>(height));
  global.setProperty(rt, "__orbitViewport", viewport);
}

// The bytes of an `<img src=${bytes}>`: a Uint8Array (any typed-array view) or
// an ArrayBuffer, copied to the window's side.
jsi::Value imageBytes(jsi::Runtime& rt, const jsi::Value* a) {
  const char* refused = "[orbit] imageBytes expects a Uint8Array or an ArrayBuffer";
  if (!a[1].isObject()) {
    throw jsi::JSError(rt, refused);
  }
  jsi::Object bytes = a[1].asObject(rt);
  std::optional<jsi::ArrayBuffer> buffer;
  size_t offset = 0;
  size_t length = 0;
  if (bytes.isArrayBuffer(rt)) {
    buffer.emplace(bytes.getArrayBuffer(rt));
    length = buffer->size(rt);
  } else {
    jsi::Value inner = bytes.getProperty(rt, "buffer");
    jsi::Value byteOffset = bytes.getProperty(rt, "byteOffset");
    jsi::Value byteLength = bytes.getProperty(rt, "byteLength");
    if (!inner.isObject() || !byteOffset.isNumber() || !byteLength.isNumber()) {
      throw jsi::JSError(rt, refused);
    }
    jsi::Object object = inner.getObject(rt);
    if (!object.isArrayBuffer(rt) || byteOffset.getNumber() < 0 || byteLength.getNumber() < 0) {
      throw jsi::JSError(rt, refused);
    }
    buffer.emplace(object.getArrayBuffer(rt));
    offset = static_cast<size_t>(byteOffset.getNumber());
    length = static_cast<size_t>(byteLength.getNumber());
  }
  size_t size = buffer->size(rt);
  if (offset > size || length > size - offset) {
    throw jsi::JSError(rt, "[orbit] imageBytes: the view runs past its buffer");
  }
  desktop_image_bytes(i32(a[0]), buffer->data(rt) + offset, length);
  return jsi::Value::undefined();
}

// src/host.ts's `OrbitHost`.
void installHost(jsi::Runtime& rt) {
  jsi::Object out(rt);
  method(rt, out, "setViewport", 2, [](jsi::Runtime&, const jsi::Value* a) {
    orbit_set_viewport(static_cast<float>(a[0].asNumber()), static_cast<float>(a[1].asNumber()));
    return jsi::Value::undefined();
  });
  method(rt, out, "commit", 1, [](jsi::Runtime& rt, const jsi::Value* a) {
    std::string ops = a[0].asString(rt).utf8(rt);
    OrbitBuf mountOps{};
    OrbitBuf info{};
    int32_t code = orbit_commit(reinterpret_cast<const uint8_t*>(ops.data()), ops.size(), &mountOps, &info);
    desktop_ops(mountOps);
    std::string report = takeString(info);
    if (code != 0) {
      throw jsi::JSError(rt, report);
    }
    return jsi::Value(jsi::String::createFromUtf8(rt, report));
  });
  // src/semantics.ts: the keyboard and the screen reader need it.
  out.setProperty(rt, "semantics", true);
  out.setProperty(rt, "states", true);
  method(rt, out, "cursor", 1, [](jsi::Runtime& rt, const jsi::Value* a) {
    std::string name = a[0].asString(rt).utf8(rt);
    desktop_cursor(reinterpret_cast<const uint8_t*>(name.data()), name.size());
    return jsi::Value::undefined();
  });
  method(rt, out, "answerKey", 2, [](jsi::Runtime&, const jsi::Value* a) {
    desktop_key_answer(i32(a[0]), a[1].asBool());
    return jsi::Value::undefined();
  });
  method(rt, out, "imageBytes", 2, imageBytes);
  method(rt, out, "layout", 1, [](jsi::Runtime& rt, const jsi::Value* a) {
    std::string tags = a[0].asString(rt).utf8(rt);
    OrbitBuf boxes{};
    int32_t code = orbit_layout(reinterpret_cast<const uint8_t*>(tags.data()), tags.size(), &boxes);
    std::string json = takeString(boxes);
    if (code != 0) {
      throw jsi::JSError(rt, json);
    }
    return jsi::Value(jsi::String::createFromUtf8(rt, json));
  });
  method(rt, out, "scrollTo", 3, [](jsi::Runtime&, const jsi::Value* a) {
    desktop_scroll_to(i32(a[0]), static_cast<float>(a[1].asNumber()), a[2].asBool());
    return jsi::Value::undefined();
  });
  method(rt, out, "scroll", 3, [](jsi::Runtime&, const jsi::Value* a) {
    desktop_scroll(i32(a[0]), static_cast<float>(a[1].asNumber()), a[2].asBool());
    return jsi::Value::undefined();
  });
  method(rt, out, "setEventHandler", 1, [](jsi::Runtime& rt, const jsi::Value* a) {
    host().handler = std::make_unique<jsi::Function>(a[0].asObject(rt).asFunction(rt));
    desktop_listening();
    return jsi::Value::undefined();
  });
  method(rt, out, "motionValue", 2, [](jsi::Runtime&, const jsi::Value* a) {
    orbit_motion_value(i32(a[0]), a[1].asNumber());
    return jsi::Value::undefined();
  });
  method(rt, out, "motionInterpolate", 4, [](jsi::Runtime& rt, const jsi::Value* a) {
    std::vector<double> from = numbers(rt, a[2]);
    std::vector<double> to = numbers(rt, a[3]);
    orbit_motion_interpolate(i32(a[0]), i32(a[1]), from.data(), to.data(), std::min(from.size(), to.size()));
    return jsi::Value::undefined();
  });
  method(rt, out, "motionSet", 2, [](jsi::Runtime&, const jsi::Value* a) {
    orbit_motion_set(i32(a[0]), a[1].asNumber());
    desktop_wake();
    return jsi::Value::undefined();
  });
  method(rt, out, "motionStop", 1, [](jsi::Runtime&, const jsi::Value* a) {
    orbit_motion_stop(i32(a[0]));
    return jsi::Value::undefined();
  });
  method(rt, out, "motionFrames", 4, [](jsi::Runtime& rt, const jsi::Value* a) {
    std::vector<double> frames = numbers(rt, a[1]);
    orbit_motion_frames(i32(a[0]), frames.data(), frames.size(), a[2].asNumber(), a[3].asBool());
    desktop_wake();
    return jsi::Value::undefined();
  });
  method(rt, out, "motionSpring", 5, [](jsi::Runtime&, const jsi::Value* a) {
    orbit_motion_spring(i32(a[0]), a[1].asNumber(), a[2].asNumber(), a[3].asNumber(), a[4].asNumber());
    desktop_wake();
    return jsi::Value::undefined();
  });
  method(rt, out, "motionDispose", 1, [](jsi::Runtime&, const jsi::Value* a) {
    orbit_motion_dispose(i32(a[0]));
    return jsi::Value::undefined();
  });
  method(rt, out, "motionBind", 3, [](jsi::Runtime&, const jsi::Value* a) {
    orbit_motion_bind(i32(a[0]), static_cast<uint8_t>(a[1].asNumber()), i32(a[2]));
    desktop_wake();
    return jsi::Value::undefined();
  });
  method(rt, out, "motionBindScroll", 2, [](jsi::Runtime&, const jsi::Value* a) {
    orbit_motion_bind_scroll(i32(a[0]), i32(a[1]));
    desktop_wake();
    return jsi::Value::undefined();
  });
  rt.global().setProperty(rt, "__orbitHost", out);
}

// What src/modules.ts finds the app's native modules on.
void installModules(jsi::Runtime& rt) {
  jsi::Object out(rt);
  method(rt, out, "describe", 1, [](jsi::Runtime& rt, const jsi::Value* a) {
    std::string name = a[0].asString(rt).utf8(rt);
    OrbitBuf description{};
    if (!desktop_module_describe(reinterpret_cast<const uint8_t*>(name.data()), name.size(), &description)) {
      return jsi::Value::null();
    }
    return jsi::Value(jsi::String::createFromUtf8(rt, takeString(description)));
  });
  method(rt, out, "call", 3, [](jsi::Runtime& rt, const jsi::Value* a) {
    std::string args = a[2].asString(rt).utf8(rt);
    OrbitBuf result{};
    desktop_module_call(i32(a[0]), i32(a[1]), reinterpret_cast<const uint8_t*>(args.data()), args.size(), &result);
    return jsi::Value(jsi::String::createFromUtf8(rt, takeString(result)));
  });
  method(rt, out, "callAsync", 4, [](jsi::Runtime& rt, const jsi::Value* a) {
    std::string args = a[2].asString(rt).utf8(rt);
    double call = host().nextCall++;
    host().calls.emplace(call, std::make_shared<jsi::Function>(a[3].asObject(rt).asFunction(rt)));
    desktop_module_start(i32(a[0]), i32(a[1]), reinterpret_cast<const uint8_t*>(args.data()), args.size(), call);
    return jsi::Value::undefined();
  });
  method(rt, out, "setEmitter", 1, [](jsi::Runtime& rt, const jsi::Value* a) {
    host().emitter = std::make_unique<jsi::Function>(a[0].asObject(rt).asFunction(rt));
    return jsi::Value::undefined();
  });
  rt.global().setProperty(rt, "__orbitNative", out);
}

// The bundle's bytecode, which the caller keeps for good.
class Bundle : public jsi::Buffer {
 public:
  Bundle(const uint8_t* data, size_t size) : data_(data), size_(size) {}
  size_t size() const override { return size_; }
  const uint8_t* data() const override { return data_; }

 private:
  const uint8_t* data_;
  size_t size_;
};

void runTimers(jsi::Runtime& rt) {
  Host& h = host();
  Clock::time_point now = Clock::now();
  while (!h.due.empty() && h.due.begin()->first <= now) {
    double id = h.due.begin()->second;
    h.due.erase(h.due.begin());
    auto it = h.timers.find(id);
    if (it == h.timers.end()) {
      continue;
    }
    std::shared_ptr<jsi::Function> fn = it->second.fn;
    std::shared_ptr<std::vector<jsi::Value>> args = it->second.args;
    h.nesting = it->second.nesting;
    if (it->second.repeat) {
      // After `now`: an interval of 0 runs once a turn, not for ever.
      it->second.due = now + std::max(it->second.interval, Clock::duration(std::chrono::milliseconds(1)));
      h.due.emplace(it->second.due, id);
    } else {
      h.timers.erase(it);
    }
    guarded(rt, [&] { fn->call(rt, static_cast<const jsi::Value*>(args->data()), args->size()); });
    h.nesting = 0;
  }
}

[[noreturn]] void loop(jsi::Runtime& rt) {
  Host& h = host();
  for (;;) {
    std::deque<Task> tasks;
    {
      std::unique_lock<std::mutex> lock(h.mutex);
      auto ready = [&] { return !h.tasks.empty(); };
      if (h.due.empty()) {
        h.wake.wait(lock, ready);
      } else {
        h.wake.wait_until(lock, h.due.begin()->first, ready);
      }
      tasks.swap(h.tasks);
    }
    for (Task& task : tasks) {
      guarded(rt, [&] { task(rt); });
    }
    runTimers(rt);
  }
}

} // namespace

// Any thread: an event for the handler JS gave `setEventHandler`.
extern "C" void orbit_js_event(
    int32_t tag, const uint8_t* kind, size_t kindLen, double x, double y, const uint8_t* data, size_t dataLen) {
  std::string type(reinterpret_cast<const char*>(kind), kindLen);
  std::string text(reinterpret_cast<const char*>(data), dataLen);
  post([tag, type = std::move(type), x, y, text = std::move(text)](jsi::Runtime& rt) {
    if (host().handler) {
      host().handler->call(
          rt, jsi::Value(tag), jsi::String::createFromUtf8(rt, type), jsi::Value(x), jsi::Value(y),
          jsi::String::createFromUtf8(rt, text));
    }
  });
}

// Any thread: a module's event, its payload as JSON.
extern "C" void orbit_js_emit(
    int32_t module, const uint8_t* event, size_t eventLen, const uint8_t* payload, size_t payloadLen) {
  std::string name(reinterpret_cast<const char*>(event), eventLen);
  std::string json(reinterpret_cast<const char*>(payload), payloadLen);
  post([module, name = std::move(name), json = std::move(json)](jsi::Runtime& rt) {
    if (host().emitter) {
      host().emitter->call(
          rt, jsi::Value(module), jsi::String::createFromUtf8(rt, name), jsi::String::createFromUtf8(rt, json));
    }
  });
}

// Any thread: the answer to a `callAsync`, its value or its error as JSON.
extern "C" void orbit_js_settle(double call, bool failed, const uint8_t* text, size_t len) {
  std::string json(reinterpret_cast<const char*>(text), len);
  post([call, failed, json = std::move(json)](jsi::Runtime& rt) {
    auto it = host().calls.find(call);
    if (it == host().calls.end()) {
      return;
    }
    std::shared_ptr<jsi::Function> settle = it->second;
    host().calls.erase(it);
    jsi::Value answer = jsi::String::createFromUtf8(rt, json);
    if (failed) {
      settle->call(rt, answer, jsi::Value::null());
    } else {
      settle->call(rt, jsi::Value::null(), answer);
    }
  });
}

// Any thread: the frame `__jshostRequestFrame` asked for.
extern "C" void orbit_js_frame() {
  double ms = std::chrono::duration<double, std::milli>(Clock::now() - host().origin).count();
  post([ms](jsi::Runtime& rt) {
    jsi::Value frame = rt.global().getProperty(rt, "__jshostFrame");
    if (frame.isObject() && frame.asObject(rt).isFunction(rt)) {
      frame.asObject(rt).asFunction(rt).call(rt, ms);
    }
  });
}

// Whether these bytes are bytecode this Hermes runs (8-byte aligned).
extern "C" bool orbit_js_runs(const uint8_t* bundle, size_t len) {
  auto* api = jsi::castInterface<facebook::hermes::IHermesRootAPI>(facebook::hermes::makeHermesRootAPI());
  return api->isHermesBytecode(bundle, len) && api->hermesBytecodeSanityCheck(bundle, len);
}

// Run the app on this thread. Returns only when its bundle fails to run.
extern "C" void orbit_js_run(const uint8_t* bundle, size_t len, float width, float height) {
  auto config = ::hermes::vm::RuntimeConfig::Builder().withMicrotaskQueue(true).withES6BlockScoping(true).build();
  std::unique_ptr<jsi::Runtime> runtime = facebook::hermes::makeHermesRuntime(config);
  jsi::Runtime& rt = *runtime;
  installGlobals(rt, width, height);
  installHost(rt);
  installModules(rt);
  installIntl(rt);
  if (guarded(rt, [&] { rt.evaluateJavaScript(std::make_shared<Bundle>(bundle, len), "app.js"); })) {
    loop(rt);
  }
  // Its values must not outlive the runtime.
  host().handler.reset();
  host().emitter.reset();
  host().timers.clear();
}
