#pragma once

#include <jsi/jsi.h>

#include <functional>

namespace jshost {

using Task = std::function<void(facebook::jsi::Runtime&)>;

/** Runs `task` on the JS thread, after the tasks posted before it. Any thread. */
void post(Task task);

} // namespace jshost

namespace orbit {

/**
 * The app's own JSI installers (its packages' `reamNative.android.jsi`), which
 * `ream android:*` generates into the app's library. The host calls it once,
 * after orbit's module and before the bundle. Weak: an app wired by hand may
 * have none.
 */
void installApp(facebook::jsi::Runtime& rt) __attribute__((weak));

} // namespace orbit
