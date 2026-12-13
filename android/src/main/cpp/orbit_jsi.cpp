// orbit's host over plain JSI: the methods of src/host.ts's `OrbitHost` on
// `globalThis.__orbitHost`, and the JNI entry points OrbitHost.kt calls.
// Shared by both JS hosts: React Native's runtime (NativeOrbit.cpp installs
// it) and orbit's own Hermes host. Events reach JS through the host's
// `Invoke`, not React Native's CallInvoker.

#include "orbit_jsi.h"

#include <android/trace.h>
#include <dlfcn.h>
#include <jni.h>

#include <algorithm>
#include <cstdint>
#include <cstdlib>
#include <memory>
#include <mutex>
#include <optional>
#include <string>
#include <utility>
#include <vector>

#include "orbit_host.h"
#include "orbit_jni.h"
#include "orbit_modules.h"

namespace jsi = facebook::jsi;

namespace {

JavaVM* gVm = nullptr;

// Cached from OrbitHost.nativeInit, which runs on a Java thread with the app's
// class loader: a FindClass from React Native's JS thread would see the
// system loader.
jclass gHostClass = nullptr;
jmethodID gApply = nullptr;
jmethodID gMeasure = nullptr;
jmethodID gImageBytes = nullptr;
jmethodID gScroll = nullptr;

// The host's way to the JS thread, set by install().
std::mutex gInvokeMutex;
std::shared_ptr<orbit::Invoke> gInvoke;

// JS thread only. A runtime's values must not be freed after the runtime:
// the handler of a runtime that went away (a reload) is left, not freed.
jsi::Function* gHandler = nullptr;

// The last safe-area size the platform reported (dp), replayed to a handler set later.
std::mutex gViewportMutex;
float gViewportWidth = 0;
float gViewportHeight = 0;

void post(orbit::Task task) {
  std::shared_ptr<orbit::Invoke> invoke;
  {
    std::lock_guard<std::mutex> lock(gInvokeMutex);
    invoke = gInvoke;
  }
  if (invoke) {
    (*invoke)(std::move(task));
  }
}

// A section of system traces (perfetto, atrace) for the scope it lives in.
struct TraceSection {
  explicit TraceSection(const char* name) { ATrace_beginSection(name); }
  ~TraceSection() { ATrace_endSection(); }
  TraceSection(const TraceSection&) = delete;
  TraceSection& operator=(const TraceSection&) = delete;
};

// One of the commit report's durations ("parseUs", "layoutUs", "diffUs") as a
// trace counter, so a trace splits a commit without reading JS's logs.
// ATrace_setCounter is API 29: looked up at run time, apps start at API 24.
void traceReportCounter(const std::string& report, const char* key, const char* counter) {
  using SetCounter = void (*)(const char*, int64_t);
  static const auto setCounter = reinterpret_cast<SetCounter>(dlsym(RTLD_DEFAULT, "ATrace_setCounter"));
  if (setCounter == nullptr || !ATrace_isEnabled()) {
    return;
  }
  std::string needle = std::string("\"") + key + "\":";
  size_t at = report.find(needle);
  if (at != std::string::npos) {
    setCounter(counter, std::strtoll(report.c_str() + at + needle.size(), nullptr, 10));
  }
}

std::string takeString(OrbitBuf buf) {
  std::string s(reinterpret_cast<const char*>(buf.ptr), buf.len);
  orbit_buf_free(buf);
  return s;
}

// A Java exception left by a call into OrbitHost (bug 036). The JS thread
// never returns to Java, so a pending exception would stay pending into the
// next JNI call (an abort under CheckJNI, undefined in release): it is
// cleared at once and thrown into JS as an error.
void throwIfJava(jsi::Runtime& rt, JNIEnv* env, const char* what) {
  std::string error = orbit::jni::takeException(env);
  if (!error.empty()) {
    throw jsi::JSError(rt, std::string("[orbit] ") + what + ": " + error);
  }
}

// What a text measure threw during the layout in progress. orbit-host calls
// measureText from Rust, where no C++ exception may unwind: the measure
// gives 0, and `commit` reports this once the host has returned.
std::string gMeasureError;

// `text` as a JSON string, quotes included.
std::string jsonString(const std::string& text) {
  std::string out = "\"";
  for (char c : text) {
    if (c == '"' || c == '\\') {
      out += '\\';
      out += c;
    } else if (static_cast<unsigned char>(c) < 0x20) {
      static const char* kHex = "0123456789abcdef";
      out += "\\u00";
      out += kHex[(c >> 4) & 0xf];
      out += kHex[c & 0xf];
    } else {
      out += c;
    }
  }
  return out + "\"";
}

// Adds `E_ORBIT_NATIVE: <what>: <error>` to the report's warnings: the host
// has taken the commit, so it must not come back to JS as a refusal (JS would
// send the whole batch again); it reaches `mount`'s onError instead.
void warnNative(std::string& report, const char* what, const std::string& error) {
  const std::string list = "\"warnings\":[";
  size_t at = report.find(list);
  if (at == std::string::npos) {
    return;
  }
  at += list.size();
  std::string warning = jsonString(std::string("E_ORBIT_NATIVE: ") + what + ": " + error);
  report.insert(at, at < report.size() && report[at] == ']' ? warning : warning + ",");
}

// Called by orbit-host during layout, on the JS thread.
uint64_t measureText(const uint8_t* spans, size_t len, float maxWidth) {
  if (gHostClass == nullptr) {
    return 0;
  }
  // In system traces: what the platform's text measuring takes out of a commit's layout.
  TraceSection section("orbit.measure");
  JNIEnv* env = orbit::jni::env();
  jlong packed = 0;
  jbyteArray bytes = env->NewByteArray(static_cast<jsize>(len));
  if (bytes != nullptr) {
    env->SetByteArrayRegion(bytes, 0, static_cast<jsize>(len), reinterpret_cast<const jbyte*>(spans));
    packed = env->CallStaticLongMethod(gHostClass, gMeasure, bytes, static_cast<jfloat>(maxWidth));
    env->DeleteLocalRef(bytes);
  }
  std::string error = orbit::jni::takeException(env);
  if (!error.empty()) {
    if (gMeasureError.empty()) {
      gMeasureError = error;
    }
    return 0;
  }
  return static_cast<uint64_t>(packed);
}

void callHandler(jsi::Runtime& rt, double tag, const std::string& type, double x, double y, const std::string& data) {
  if (gHandler == nullptr) {
    return;
  }
  gHandler->call(
      rt, jsi::Value(tag), jsi::String::createFromUtf8(rt, type), jsi::Value(x), jsi::Value(y),
      jsi::String::createFromUtf8(rt, data));
}

std::vector<double> numbers(jsi::Runtime& rt, const jsi::Value& value) {
  jsi::Array array = value.asObject(rt).asArray(rt);
  size_t length = array.size(rt);
  std::vector<double> out(length);
  for (size_t i = 0; i < length; i++) {
    out[i] = array.getValueAtIndex(rt, i).asNumber();
  }
  return out;
}

int32_t i32(const jsi::Value& value) {
  return static_cast<int32_t>(value.asNumber());
}

void need(jsi::Runtime& rt, size_t count, size_t n, const char* name) {
  if (count < n) {
    throw jsi::JSError(rt, std::string("[orbit] ") + name + " expects " + std::to_string(n) + " arguments");
  }
}

using Method = jsi::Value (*)(jsi::Runtime&, const jsi::Value*, size_t);

// The root's size in dp.
jsi::Value setViewport(jsi::Runtime& rt, const jsi::Value* a, size_t n) {
  need(rt, n, 2, "setViewport");
  orbit_set_viewport(static_cast<float>(a[0].asNumber()), static_cast<float>(a[1].asNumber()));
  return jsi::Value::undefined();
}

// A JSON batch of tree ops: orbit-host's diff and layout on the JS thread,
// the mount operations handed to the UI thread. Returns the host's report.
jsi::Value commit(jsi::Runtime& rt, const jsi::Value* a, size_t n) {
  need(rt, n, 1, "commit");
  std::string ops = a[0].asString(rt).utf8(rt);
  TraceSection section("orbit.commit");
  OrbitBuf mountOps{};
  OrbitBuf info{};
  gMeasureError.clear();
  int32_t code = orbit_commit(reinterpret_cast<const uint8_t*>(ops.data()), ops.size(), &mountOps, &info);
  std::string applyError;
  if (code == 0 && mountOps.len > 0 && gHostClass != nullptr) {
    JNIEnv* env = orbit::jni::env();
    jbyteArray bytes = env->NewByteArray(static_cast<jsize>(mountOps.len));
    if (bytes != nullptr) {
      env->SetByteArrayRegion(bytes, 0, static_cast<jsize>(mountOps.len), reinterpret_cast<const jbyte*>(mountOps.ptr));
      env->CallStaticVoidMethod(gHostClass, gApply, bytes);
      env->DeleteLocalRef(bytes);
    }
    applyError = orbit::jni::takeException(env);
  }
  orbit_buf_free(mountOps);
  std::string report = takeString(info);
  if (!gMeasureError.empty()) {
    // That text was laid out at a 0 size; the rest of the commit stands.
    warnNative(report, "measuring a text", gMeasureError);
    gMeasureError.clear();
  }
  if (!applyError.empty()) {
    warnNative(report, "applying a commit", applyError);
  }
  traceReportCounter(report, "parseUs", "orbit.parseUs");
  traceReportCounter(report, "layoutUs", "orbit.layoutUs");
  traceReportCounter(report, "diffUs", "orbit.diffUs");
  if (code != 0) {
    throw jsi::JSError(rt, report);
  }
  return jsi::String::createFromUtf8(rt, report);
}

// The bytes of an `<img src=${bytes}>`: a Uint8Array (any typed-array view) or
// an ArrayBuffer, copied straight into the Kotlin side's memory.
jsi::Value imageBytes(jsi::Runtime& rt, const jsi::Value* a, size_t n) {
  need(rt, n, 2, "imageBytes");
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
  if (offset > size || length > size - offset || length > static_cast<size_t>(INT32_MAX)) {
    throw jsi::JSError(rt, "[orbit] imageBytes: the view runs past its buffer");
  }
  if (gHostClass == nullptr) {
    return jsi::Value::undefined();
  }
  JNIEnv* env = orbit::jni::env();
  jbyteArray array = env->NewByteArray(static_cast<jsize>(length));
  if (array != nullptr) {
    env->SetByteArrayRegion(
        array, 0, static_cast<jsize>(length), reinterpret_cast<const jbyte*>(buffer->data(rt) + offset));
    env->CallStaticVoidMethod(gHostClass, gImageBytes, static_cast<jint>(a[0].asNumber()), array);
    env->DeleteLocalRef(array);
  }
  throwIfJava(rt, env, "imageBytes");
  return jsi::Value::undefined();
}

// Where nodes were laid out, for a lazy list: a JSON array of tags in, of
// [x, y, w, h] (dp, root coordinates) or null out.
jsi::Value layout(jsi::Runtime& rt, const jsi::Value* a, size_t n) {
  need(rt, n, 1, "layout");
  std::string tags = a[0].asString(rt).utf8(rt);
  OrbitBuf out{};
  int32_t code = orbit_layout(reinterpret_cast<const uint8_t*>(tags.data()), tags.size(), &out);
  std::string json = takeString(out);
  if (code != 0) {
    throw jsi::JSError(rt, json);
  }
  return jsi::String::createFromUtf8(rt, json);
}

// Scroll a scroll view by `by` dp, or to its end: applied on the UI thread
// after the mount operations already posted, so a lazy list's correction
// lands with the layout it corrects.
jsi::Value scroll(jsi::Runtime& rt, const jsi::Value* a, size_t n) {
  need(rt, n, 3, "scroll");
  if (gHostClass != nullptr) {
    JNIEnv* env = orbit::jni::env();
    env->CallStaticVoidMethod(
        gHostClass, gScroll, static_cast<jint>(a[0].asNumber()), static_cast<jfloat>(a[1].asNumber()),
        static_cast<jboolean>(a[2].getBool()));
    throwIfJava(rt, env, "scroll");
  }
  return jsi::Value::undefined();
}

// Touches (dp), text-field events with their text in `data`, `topViewport` on
// tag 0 (the safe area changed).
jsi::Value setEventHandler(jsi::Runtime& rt, const jsi::Value* a, size_t n) {
  need(rt, n, 1, "setEventHandler");
  delete gHandler;
  gHandler = new jsi::Function(a[0].asObject(rt).asFunction(rt));
  float width;
  float height;
  {
    std::lock_guard<std::mutex> lock(gViewportMutex);
    width = gViewportWidth;
    height = gViewportHeight;
  }
  // The platform may have reported the safe area before JS listened.
  if (width > 0 && height > 0) {
    post([width, height](jsi::Runtime& rt) { callHandler(rt, 0, "topViewport", width, height, ""); });
  }
  return jsi::Value::undefined();
}

// UI-thread animation, driven by orbit-host on every vsync (no JS per frame).

jsi::Value motionValue(jsi::Runtime& rt, const jsi::Value* a, size_t n) {
  need(rt, n, 2, "motionValue");
  orbit_motion_value(i32(a[0]), a[1].asNumber());
  return jsi::Value::undefined();
}

jsi::Value motionInterpolate(jsi::Runtime& rt, const jsi::Value* a, size_t n) {
  need(rt, n, 4, "motionInterpolate");
  std::vector<double> from = numbers(rt, a[2]);
  std::vector<double> to = numbers(rt, a[3]);
  orbit_motion_interpolate(i32(a[0]), i32(a[1]), from.data(), to.data(), std::min(from.size(), to.size()));
  return jsi::Value::undefined();
}

jsi::Value motionSet(jsi::Runtime& rt, const jsi::Value* a, size_t n) {
  need(rt, n, 2, "motionSet");
  orbit_motion_set(i32(a[0]), a[1].asNumber());
  return jsi::Value::undefined();
}

jsi::Value motionStop(jsi::Runtime& rt, const jsi::Value* a, size_t n) {
  need(rt, n, 1, "motionStop");
  orbit_motion_stop(i32(a[0]));
  return jsi::Value::undefined();
}

jsi::Value motionFrames(jsi::Runtime& rt, const jsi::Value* a, size_t n) {
  need(rt, n, 4, "motionFrames");
  std::vector<double> frames = numbers(rt, a[1]);
  orbit_motion_frames(i32(a[0]), frames.data(), frames.size(), a[2].asNumber(), a[3].getBool());
  return jsi::Value::undefined();
}

jsi::Value motionSpring(jsi::Runtime& rt, const jsi::Value* a, size_t n) {
  need(rt, n, 5, "motionSpring");
  orbit_motion_spring(i32(a[0]), a[1].asNumber(), a[2].asNumber(), a[3].asNumber(), a[4].asNumber());
  return jsi::Value::undefined();
}

// Forget a motion value or interpolation, its animation and its bindings.
jsi::Value motionDispose(jsi::Runtime& rt, const jsi::Value* a, size_t n) {
  need(rt, n, 1, "motionDispose");
  orbit_motion_dispose(i32(a[0]));
  return jsi::Value::undefined();
}

// prop: 0 opacity, 1 translateX, 2 translateY, 3 scale, 4 visible (> 0.5).
jsi::Value motionBind(jsi::Runtime& rt, const jsi::Value* a, size_t n) {
  need(rt, n, 3, "motionBind");
  orbit_motion_bind(i32(a[0]), static_cast<uint8_t>(a[1].asNumber()), i32(a[2]));
  return jsi::Value::undefined();
}

jsi::Value motionBindScroll(jsi::Runtime& rt, const jsi::Value* a, size_t n) {
  need(rt, n, 2, "motionBindScroll");
  orbit_motion_bind_scroll(i32(a[0]), i32(a[1]));
  return jsi::Value::undefined();
}

struct Entry {
  const char* name;
  unsigned arity;
  Method method;
};

const Entry kMethods[] = {
    {"setViewport", 2, setViewport},
    {"commit", 1, commit},
    {"imageBytes", 2, imageBytes},
    {"layout", 1, layout},
    {"scroll", 3, scroll},
    {"setEventHandler", 1, setEventHandler},
    {"motionValue", 2, motionValue},
    {"motionInterpolate", 4, motionInterpolate},
    {"motionSet", 2, motionSet},
    {"motionStop", 1, motionStop},
    {"motionFrames", 4, motionFrames},
    {"motionSpring", 5, motionSpring},
    {"motionDispose", 1, motionDispose},
    {"motionBind", 3, motionBind},
    {"motionBindScroll", 2, motionBindScroll},
};

jbyteArray toBytes(JNIEnv* env, OrbitBuf buf) {
  jbyteArray result = env->NewByteArray(static_cast<jsize>(buf.len));
  if (buf.len > 0) {
    env->SetByteArrayRegion(result, 0, static_cast<jsize>(buf.len), reinterpret_cast<const jbyte*>(buf.ptr));
  }
  orbit_buf_free(buf);
  return result;
}

} // namespace

namespace orbit {

void install(jsi::Runtime& rt, Invoke invoke) {
  {
    std::lock_guard<std::mutex> lock(gInvokeMutex);
    gInvoke = std::make_shared<Invoke>(std::move(invoke));
  }
  // A new runtime: the last one's handler is left, not freed (see gHandler).
  gHandler = nullptr;
  orbit_set_measure(&measureText);
  jsi::Object host(rt);
  for (const Entry& entry : kMethods) {
    Method method = entry.method;
    host.setProperty(
        rt, entry.name,
        jsi::Function::createFromHostFunction(
            rt, jsi::PropNameID::forAscii(rt, entry.name), entry.arity,
            [method](jsi::Runtime& rt, const jsi::Value&, const jsi::Value* args, size_t count) {
              return method(rt, args, count);
            }));
  }
  rt.global().setProperty(rt, "__orbitHost", host);
  modules::install(rt, [](Task task) { post(std::move(task)); });
}

namespace jni {

void setVm(JavaVM* vm) {
  gVm = vm;
}

JNIEnv* env() {
  JNIEnv* env = nullptr;
  if (gVm->GetEnv(reinterpret_cast<void**>(&env), JNI_VERSION_1_6) == JNI_EDETACHED) {
    gVm->AttachCurrentThread(&env, nullptr);
  }
  return env;
}

std::string string(JNIEnv* env, jstring s) {
  if (s == nullptr) {
    return {};
  }
  // Java's own "modified UTF-8" (GetStringUTFChars) splits a character
  // outside the BMP (an emoji) into two surrogates: read UTF-16 instead.
  jsize length = env->GetStringLength(s);
  const jchar* units = env->GetStringChars(s, nullptr);
  std::string out;
  out.reserve(static_cast<size_t>(length));
  for (jsize i = 0; i < length; i++) {
    uint32_t c = units[i];
    if (c >= 0xD800 && c <= 0xDBFF && i + 1 < length && units[i + 1] >= 0xDC00 && units[i + 1] <= 0xDFFF) {
      c = 0x10000 + ((c - 0xD800) << 10) + (units[i + 1] - 0xDC00);
      i++;
    } else if (c >= 0xD800 && c <= 0xDFFF) {
      c = 0xFFFD;
    }
    if (c < 0x80) {
      out.push_back(static_cast<char>(c));
    } else if (c < 0x800) {
      out.push_back(static_cast<char>(0xC0 | (c >> 6)));
      out.push_back(static_cast<char>(0x80 | (c & 0x3F)));
    } else if (c < 0x10000) {
      out.push_back(static_cast<char>(0xE0 | (c >> 12)));
      out.push_back(static_cast<char>(0x80 | ((c >> 6) & 0x3F)));
      out.push_back(static_cast<char>(0x80 | (c & 0x3F)));
    } else {
      out.push_back(static_cast<char>(0xF0 | (c >> 18)));
      out.push_back(static_cast<char>(0x80 | ((c >> 12) & 0x3F)));
      out.push_back(static_cast<char>(0x80 | ((c >> 6) & 0x3F)));
      out.push_back(static_cast<char>(0x80 | (c & 0x3F)));
    }
  }
  env->ReleaseStringChars(s, units);
  return out;
}

jstring make(JNIEnv* env, const std::string& utf8) {
  std::u16string units;
  units.reserve(utf8.size());
  const auto* b = reinterpret_cast<const unsigned char*>(utf8.data());
  size_t n = utf8.size();
  for (size_t i = 0; i < n;) {
    uint32_t c = b[i];
    size_t extra = c < 0x80 ? 0 : (c >> 5) == 0x6 ? 1 : (c >> 4) == 0xE ? 2 : (c >> 3) == 0x1E ? 3 : 4;
    bool valid = extra < 4 && i + extra < n;
    for (size_t k = 1; valid && k <= extra; k++) {
      valid = (b[i + k] & 0xC0) == 0x80;
    }
    if (!valid) {
      units.push_back(0xFFFD);
      i++;
      continue;
    }
    if (extra > 0) {
      c &= 0x3F >> extra;
      for (size_t k = 1; k <= extra; k++) {
        c = (c << 6) | (b[i + k] & 0x3F);
      }
    }
    i += extra + 1;
    if (c >= 0x10000) {
      c -= 0x10000;
      units.push_back(static_cast<char16_t>(0xD800 + (c >> 10)));
      units.push_back(static_cast<char16_t>(0xDC00 + (c & 0x3FF)));
    } else {
      units.push_back(static_cast<char16_t>(c));
    }
  }
  return env->NewString(reinterpret_cast<const jchar*>(units.data()), static_cast<jsize>(units.size()));
}

std::string takeException(JNIEnv* env) {
  jthrowable error = env->ExceptionOccurred();
  if (error == nullptr) {
    return {};
  }
  env->ExceptionClear();
  jclass object = env->FindClass("java/lang/Object");
  jmethodID toString = env->GetMethodID(object, "toString", "()Ljava/lang/String;");
  auto text = static_cast<jstring>(env->CallObjectMethod(error, toString));
  std::string out = env->ExceptionCheck() ? (env->ExceptionClear(), std::string("a Java exception")) : string(env, text);
  env->DeleteLocalRef(object);
  env->DeleteLocalRef(error);
  return out;
}

} // namespace jni

} // namespace orbit

extern "C" JNIEXPORT void JNICALL Java_com_c9up_orbit_OrbitHost_nativeInit(JNIEnv* env, jclass cls) {
  if (gHostClass != nullptr) {
    return;
  }
  JavaVM* vm = nullptr;
  env->GetJavaVM(&vm);
  orbit::jni::setVm(vm);
  gHostClass = static_cast<jclass>(env->NewGlobalRef(cls));
  gApply = env->GetStaticMethodID(cls, "apply", "([B)V");
  gMeasure = env->GetStaticMethodID(cls, "measureText", "([BF)J");
  gImageBytes = env->GetStaticMethodID(cls, "imageBytes", "(I[B)V");
  gScroll = env->GetStaticMethodID(cls, "scroll", "(IFZ)V");
  orbit::modules::init(env);
}

// A touch (dp) on a host view, for the handler.
extern "C" JNIEXPORT void JNICALL Java_com_c9up_orbit_OrbitHost_nativeDispatch(
    JNIEnv* env, jclass, jint tag, jstring type, jfloat x, jfloat y) {
  std::string name = orbit::jni::string(env, type);
  post([tag, name = std::move(name), x, y](jsi::Runtime& rt) { callHandler(rt, tag, name, x, y, ""); });
}

// A text field's event (`topChange`, `topFocus`, `topBlur`, `topSubmit`) with its text.
extern "C" JNIEXPORT void JNICALL Java_com_c9up_orbit_OrbitHost_nativeDispatchText(
    JNIEnv* env, jclass, jint tag, jstring type, jstring text) {
  std::string name = orbit::jni::string(env, type);
  std::string data = orbit::jni::string(env, text);
  post([tag, name = std::move(name), data = std::move(data)](jsi::Runtime& rt) {
    callHandler(rt, tag, name, 0, 0, data);
  });
}

// The safe area (dp) changed: remembered, and sent to JS if it listens.
extern "C" JNIEXPORT void JNICALL Java_com_c9up_orbit_OrbitHost_nativeViewport(
    JNIEnv*, jclass, jfloat width, jfloat height) {
  {
    std::lock_guard<std::mutex> lock(gViewportMutex);
    gViewportWidth = width;
    gViewportHeight = height;
  }
  post([width, height](jsi::Runtime& rt) { callHandler(rt, 0, "topViewport", width, height, ""); });
}

// UI thread: a touch for orbit-host's gesture recognizer; returns its commands.
extern "C" JNIEXPORT jbyteArray JNICALL Java_com_c9up_orbit_OrbitHost_nativeTouch(
    JNIEnv* env, jclass, jint action, jfloat x, jfloat y, jlong nowNs, jint hit) {
  OrbitBuf out{};
  orbit_touch(static_cast<uint8_t>(action), x, y, nowNs, hit, &out);
  return toBytes(env, out);
}

// UI thread, every vsync: long presses and delayed press feedback.
extern "C" JNIEXPORT jbyteArray JNICALL Java_com_c9up_orbit_OrbitHost_nativeGestureTick(JNIEnv* env, jclass, jlong nowNs) {
  OrbitBuf out{};
  orbit_gesture_tick(nowNs, &out);
  return toBytes(env, out);
}

// UI thread, every vsync: advance orbit-host's animations. Returns the
// records (i32 view, u8 prop, f32 value), prefixed by one byte: 1 while running.
extern "C" JNIEXPORT jbyteArray JNICALL Java_com_c9up_orbit_OrbitHost_nativeTick(
    JNIEnv* env, jclass, jlong nowNs, jintArray scrollTags, jfloatArray scrollY) {
  jsize count = env->GetArrayLength(scrollTags);
  std::vector<int32_t> tags(count);
  std::vector<float> ys(count);
  if (count > 0) {
    env->GetIntArrayRegion(scrollTags, 0, count, reinterpret_cast<jint*>(tags.data()));
    env->GetFloatArrayRegion(scrollY, 0, count, ys.data());
  }
  OrbitBuf out{};
  int32_t active = orbit_motion_tick(nowNs, tags.data(), ys.data(), static_cast<size_t>(count), &out);
  jbyteArray result = env->NewByteArray(static_cast<jsize>(out.len + 1));
  jbyte flag = static_cast<jbyte>(active);
  env->SetByteArrayRegion(result, 0, 1, &flag);
  if (out.len > 0) {
    env->SetByteArrayRegion(result, 1, static_cast<jsize>(out.len), reinterpret_cast<const jbyte*>(out.ptr));
  }
  orbit_buf_free(out);
  return result;
}
