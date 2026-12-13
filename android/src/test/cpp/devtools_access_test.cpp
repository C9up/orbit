// Who may reach a debug build's debugger (bug 032). Run with `pnpm test:cpp`.

#include "../../main/cpp/host/devtools_access.h"

#include <cstdio>
#include <string>

namespace {

int failures = 0;

void expect(bool value, const char* what, const std::string& input) {
  if (!value) {
    std::fprintf(stderr, "FAIL %s: \"%s\"\n", what, input.c_str());
    failures++;
  }
}

} // namespace

int main() {
  using orbit::devtools::devtoolsOrigin;
  using orbit::devtools::loopbackHost;

  for (const char* host :
       {"", "localhost", "localhost:9229", "LOCALHOST:9229", "127.0.0.1", "127.0.0.1:9229", "[::1]", "[::1]:9229"}) {
    expect(loopbackHost(host), "loopback host refused", host);
  }
  // DNS rebinding sends the attacker's name; a look-alike must not pass.
  for (const char* host : {"evil.example", "evil.example:9229", "localhost.evil.example", "127.0.0.1.nip.io",
                           "[::1]evil", "[::1", "0.0.0.0:9229", "192.168.1.2:9229", "[::2]:9229"}) {
    expect(!loopbackHost(host), "foreign host let in", host);
  }

  for (const char* origin : {"", "devtools://devtools", "DevTools://devtools"}) {
    expect(devtoolsOrigin(origin), "DevTools origin refused", origin);
  }
  for (const char* origin :
       {"https://evil.example", "http://localhost:9229", "null", "chrome-extension://abc", "file://", "devtools:"}) {
    expect(!devtoolsOrigin(origin), "web origin let in", origin);
  }

  if (failures == 0) std::puts("devtools_access: all passed");
  return failures == 0 ? 0 : 1;
}
