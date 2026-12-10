#pragma once

#include <AppSpecsJSI.h>

#include <memory>

namespace facebook::react {

// orbit on React Native's runtime: a TurboModule whose only method installs
// orbit's host and module registry (orbit_jsi.cpp) on the runtime, with
// React Native's CallInvoker as the way back to the JS thread.
class NativeOrbit : public NativeOrbitCxxSpec<NativeOrbit> {
 public:
  explicit NativeOrbit(std::shared_ptr<CallInvoker> jsInvoker);

  bool install(jsi::Runtime& rt);
};

} // namespace facebook::react
