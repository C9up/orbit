#pragma once

#include <jsi/jsi.h>

#include <functional>

namespace jshost {

using Task = std::function<void(facebook::jsi::Runtime&)>;

/** Runs `task` on the JS thread, after the tasks posted before it. Any thread. */
void post(Task task);

} // namespace jshost
