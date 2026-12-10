// orbit over plain JSI: what a JS host (React Native's runtime through
// NativeOrbit, or orbit's own Hermes host) installs for orbit to run.
#pragma once

#include <jsi/jsi.h>

#include <functional>

namespace orbit {

/** Work for the JS thread. */
using Task = std::function<void(facebook::jsi::Runtime&)>;

/** Run a task on the JS thread, from any thread: each host gives its own. */
using Invoke = std::function<void(Task)>;

/**
 * On the JS thread, once per runtime: `globalThis.__orbitHost` (orbit's host,
 * the `OrbitHost` interface of src/host.ts) and `globalThis.__orbitNative`
 * (the native module registry, src/modules.ts). Events and module results
 * reach JS through `invoke`. OrbitHost.nativeInit must have run.
 */
void install(facebook::jsi::Runtime& rt, Invoke invoke);

} // namespace orbit
