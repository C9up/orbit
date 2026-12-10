#pragma once

// The Hermes debugger of a debug build (story 07-06): Hermes' own CDP agent,
// served as the Chrome DevTools protocol on the abstract socket
// `<process>.devtools`, which `ream android:run` forwards to a port of the
// computer. A release build links the release Hermes, which has no agent:
// ORBIT_DEVTOOLS is off there (orbit.cmake) and these do nothing.

#include <jsi/jsi.h>

#ifdef ORBIT_DEVTOOLS
#include <hermes/hermes.h>
#endif

namespace jshost::devtools {

#ifdef ORBIT_DEVTOOLS

/** Keeps the runtime's debug state and starts serving. JS thread, before the bundle runs. */
void start(facebook::hermes::HermesRuntime& runtime);

/**
 * What `console` wrote, for DevTools' console: `level` 0 debug to 3 error,
 * `args` the values logged (or the formatted text). JS thread.
 */
void console(facebook::jsi::Runtime& rt, int level, const facebook::jsi::Value* args, size_t count);

#else

inline void start(facebook::jsi::Runtime&) {}
inline void console(facebook::jsi::Runtime&, int, const facebook::jsi::Value*, size_t) {}

#endif

} // namespace jshost::devtools
