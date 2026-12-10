#include "NativeOrbit.h"

#include <utility>

#include "orbit_jsi.h"

namespace facebook::react {

NativeOrbit::NativeOrbit(std::shared_ptr<CallInvoker> jsInvoker) : NativeOrbitCxxSpec(std::move(jsInvoker)) {}

bool NativeOrbit::install(jsi::Runtime& rt) {
  std::weak_ptr<CallInvoker> invoker = jsInvoker_;
  orbit::install(rt, [invoker](orbit::Task task) {
    if (auto strong = invoker.lock()) {
      strong->invokeAsync([task = std::move(task)](jsi::Runtime& rt) { task(rt); });
    }
  });
  return true;
}

} // namespace facebook::react
