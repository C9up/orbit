// orbit's native module registry over JSI: the modules OrbitModules.kt
// creates, reached from JS as `globalThis.__orbitNative` (src/modules.ts).
#pragma once

#include <jni.h>

#include "orbit_jsi.h"

namespace orbit::modules {

/** From OrbitHost.nativeInit: a Java thread with the app's class loader. */
void init(JNIEnv* env);

/** On the JS thread, for a new runtime: `__orbitNative`, and the last runtime's modules dropped. */
void install(facebook::jsi::Runtime& rt, Invoke invoke);

} // namespace orbit::modules
