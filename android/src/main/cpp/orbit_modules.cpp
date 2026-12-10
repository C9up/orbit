// orbit's native module registry over JSI: `globalThis.__orbitNative`, which
// src/modules.ts turns into module objects, over OrbitModules.kt, which
// creates the modules and calls them. Arguments and results cross as JSON
// text: one JNI call per call, whatever their shape.

#include "orbit_modules.h"

#include <atomic>
#include <cstdint>
#include <memory>
#include <mutex>
#include <string>
#include <unordered_map>
#include <utility>

#include "orbit_jni.h"

namespace jsi = facebook::jsi;

namespace {

jclass gModules = nullptr;
jmethodID gReset = nullptr;
jmethodID gDescribe = nullptr;
jmethodID gCall = nullptr;
jmethodID gCallAsync = nullptr;

std::mutex gInvokeMutex;
std::shared_ptr<orbit::Invoke> gInvoke;

// A runtime's state, on its JS thread. A runtime's values must not be freed
// after the runtime: the state of one that went away (a reload) is left.
struct State {
  std::unordered_map<int64_t, std::shared_ptr<jsi::Function>> pending;
  std::shared_ptr<jsi::Function> emitter;
};
State* gState = nullptr;

// Never reused, so a late result of a runtime that went away finds no call.
std::atomic<int64_t> gNextCall{1};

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

jsi::Value fromJava(jsi::Runtime& rt, JNIEnv* env, jstring s) {
  if (s == nullptr) {
    return jsi::Value::null();
  }
  std::string text = orbit::jni::string(env, s);
  env->DeleteLocalRef(s);
  return jsi::String::createFromUtf8(rt, text);
}

void check(jsi::Runtime& rt, JNIEnv* env) {
  std::string error = orbit::jni::takeException(env);
  if (!error.empty()) {
    throw jsi::JSError(rt, "[orbit] native modules: " + error);
  }
}

void need(jsi::Runtime& rt, size_t count, size_t n, const char* name) {
  if (gModules == nullptr) {
    throw jsi::JSError(rt, "[orbit] native modules are not ready: OrbitHost.nativeInit has not run yet");
  }
  if (count < n) {
    throw jsi::JSError(rt, std::string("[orbit] __orbitNative.") + name + " expects " + std::to_string(n) + " arguments");
  }
}

jsi::Function method(
    jsi::Runtime& rt,
    const char* name,
    unsigned arity,
    std::function<jsi::Value(jsi::Runtime&, const jsi::Value*, size_t)> body) {
  return jsi::Function::createFromHostFunction(
      rt, jsi::PropNameID::forAscii(rt, name), arity,
      [body = std::move(body)](jsi::Runtime& rt, const jsi::Value&, const jsi::Value* args, size_t count) {
        return body(rt, args, count);
      });
}

} // namespace

namespace orbit::modules {

void init(JNIEnv* env) {
  if (gModules != nullptr) {
    return;
  }
  jclass cls = env->FindClass("com/c9up/orbit/modules/OrbitModules");
  if (cls == nullptr) {
    // An app without the registry's Kotlin side: no module, the rest works.
    env->ExceptionClear();
    return;
  }
  gModules = static_cast<jclass>(env->NewGlobalRef(cls));
  gReset = env->GetStaticMethodID(cls, "reset", "()V");
  gDescribe = env->GetStaticMethodID(cls, "describe", "(Ljava/lang/String;)Ljava/lang/String;");
  gCall = env->GetStaticMethodID(cls, "call", "(IILjava/lang/String;)Ljava/lang/String;");
  gCallAsync = env->GetStaticMethodID(cls, "callAsync", "(IILjava/lang/String;J)V");
  env->DeleteLocalRef(cls);
}

void install(jsi::Runtime& rt, Invoke invoke) {
  {
    std::lock_guard<std::mutex> lock(gInvokeMutex);
    gInvoke = std::make_shared<Invoke>(std::move(invoke));
  }
  gState = new State();
  // A reload: the modules of the last runtime go with it. Before
  // OrbitHost.nativeInit (React Native may start JS before the activity
  // attaches orbit) there is nothing to forget, and calls say so.
  if (gModules != nullptr) {
    JNIEnv* env = orbit::jni::env();
    env->CallStaticVoidMethod(gModules, gReset);
    check(rt, env);
  }

  jsi::Object native(rt);
  // describe(name): the module's JSON description, or null when no package registered it.
  native.setProperty(rt, "describe", method(rt, "describe", 1, [](jsi::Runtime& rt, const jsi::Value* a, size_t n) {
    need(rt, n, 1, "describe");
    JNIEnv* env = orbit::jni::env();
    jstring name = orbit::jni::make(env, a[0].asString(rt).utf8(rt));
    auto out = static_cast<jstring>(env->CallStaticObjectMethod(gModules, gDescribe, name));
    env->DeleteLocalRef(name);
    check(rt, env);
    return fromJava(rt, env, out);
  }));
  // call(id, method, argsJson): `v` and the result's JSON, or `e` and {code, message}.
  native.setProperty(rt, "call", method(rt, "call", 3, [](jsi::Runtime& rt, const jsi::Value* a, size_t n) {
    need(rt, n, 3, "call");
    JNIEnv* env = orbit::jni::env();
    jstring args = orbit::jni::make(env, a[2].asString(rt).utf8(rt));
    auto out = static_cast<jstring>(env->CallStaticObjectMethod(
        gModules, gCall, static_cast<jint>(a[0].asNumber()), static_cast<jint>(a[1].asNumber()), args));
    env->DeleteLocalRef(args);
    check(rt, env);
    return fromJava(rt, env, out);
  }));
  // callAsync(id, method, argsJson, settle): settle(errorJson | null, valueJson | null) later, on the JS thread.
  native.setProperty(rt, "callAsync", method(rt, "callAsync", 4, [](jsi::Runtime& rt, const jsi::Value* a, size_t n) {
    need(rt, n, 4, "callAsync");
    int64_t call = gNextCall.fetch_add(1);
    gState->pending.emplace(call, std::make_shared<jsi::Function>(a[3].asObject(rt).asFunction(rt)));
    JNIEnv* env = orbit::jni::env();
    jstring args = orbit::jni::make(env, a[2].asString(rt).utf8(rt));
    env->CallStaticVoidMethod(
        gModules, gCallAsync, static_cast<jint>(a[0].asNumber()), static_cast<jint>(a[1].asNumber()), args,
        static_cast<jlong>(call));
    env->DeleteLocalRef(args);
    std::string error = orbit::jni::takeException(env);
    if (!error.empty()) {
      gState->pending.erase(call);
      throw jsi::JSError(rt, "[orbit] native modules: " + error);
    }
    return jsi::Value::undefined();
  }));
  // setEmitter(fn): fn(moduleId, event, payloadJson) for every module's events.
  native.setProperty(rt, "setEmitter", method(rt, "setEmitter", 1, [](jsi::Runtime& rt, const jsi::Value* a, size_t n) {
    need(rt, n, 1, "setEmitter");
    gState->emitter = std::make_shared<jsi::Function>(a[0].asObject(rt).asFunction(rt));
    return jsi::Value::undefined();
  }));
  rt.global().setProperty(rt, "__orbitNative", native);
}

} // namespace orbit::modules

// Any thread: a promise method's result, or its failure as {code, message}.
extern "C" JNIEXPORT void JNICALL Java_com_c9up_orbit_modules_OrbitModules_nativeSettle(
    JNIEnv* env, jclass, jlong call, jstring error, jstring value) {
  bool failed = error != nullptr;
  std::string text = failed ? orbit::jni::string(env, error) : orbit::jni::string(env, value);
  post([call, failed, text = std::move(text)](jsi::Runtime& rt) {
    auto found = gState->pending.find(call);
    if (found == gState->pending.end()) {
      return;
    }
    std::shared_ptr<jsi::Function> settle = std::move(found->second);
    gState->pending.erase(found);
    jsi::Value payload = jsi::String::createFromUtf8(rt, text);
    if (failed) {
      settle->call(rt, payload, jsi::Value::null());
    } else {
      settle->call(rt, jsi::Value::null(), payload);
    }
  });
}

// Any thread: a module's event, for its JS listeners.
extern "C" JNIEXPORT void JNICALL Java_com_c9up_orbit_modules_OrbitModules_nativeEmit(
    JNIEnv* env, jclass, jint module, jstring event, jstring payload) {
  std::string name = orbit::jni::string(env, event);
  std::string data = orbit::jni::string(env, payload);
  post([module, name = std::move(name), data = std::move(data)](jsi::Runtime& rt) {
    if (!gState->emitter) {
      return;
    }
    gState->emitter->call(
        rt, jsi::Value(static_cast<double>(module)), jsi::String::createFromUtf8(rt, name),
        jsi::String::createFromUtf8(rt, data));
  });
}
