// Who may reach a debug build's debugger (bug 032). Run with `pnpm test:cpp`.

#include "../../main/cpp/host/devtools_access.h"

#include <cstdio>
#include <optional>
#include <string>
#include <utility>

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
  using orbit::devtools::loopbackAuthority;

  // What a loopback Host comes back as: the authority the discovery URLs use.
  const std::pair<const char*, const char*> loopback[] = {
      {"", ""},
      {"localhost", "localhost"},
      {"localhost:9229", "localhost:9229"},
      {"LOCALHOST:9229", "localhost:9229"},
      {"localhost:09229", "localhost:9229"},
      {"localhost:65535", "localhost:65535"},
      {"127.0.0.1", "127.0.0.1"},
      {"127.0.0.1:9229", "127.0.0.1:9229"},
      {"[::1]", "[::1]"},
      {"[::1]:9229", "[::1]:9229"},
  };
  for (const auto& [host, authority] : loopback) {
    std::optional<std::string> got = loopbackAuthority(host);
    expect(got.has_value(), "loopback host refused", host);
    expect(got.value_or("") == authority, "loopback host not rebuilt", host);
  }
  // DNS rebinding sends the attacker's name; a look-alike must not pass.
  for (const char* host : {"evil.example", "evil.example:9229", "localhost.evil.example", "127.0.0.1.nip.io",
                           "[::1]evil", "[::1", "0.0.0.0:9229", "192.168.1.2:9229", "[::2]:9229"}) {
    expect(!loopbackAuthority(host), "foreign host let in", host);
  }
  // A port that is not 1 to 65535 in digits: it would end up in the URLs.
  for (const char* host :
       {"localhost:", "localhost:abc", "localhost:9229abc", "localhost:9229/x", "localhost:9229\"\"",
        "localhost:+9229", "localhost:-1", "localhost:0", "localhost:65536", "localhost:000009229",
        "localhost:9229:9229", "localhost: 9229", "localhost:9229 ", "127.0.0.1:abc", "127.0.0.1:99999",
        "[::1]:", "[::1]:abc", "[::1]:9229x", "[::1]:65536", "[::1]:0", "[::1]9229"}) {
    expect(!loopbackAuthority(host), "malformed port let in", host);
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
