// Who may talk to the debugger of a debug build (host/devtools.cpp). Plain
// C++ with no Android header, so a host compiler tests it
// (android/src/test/cpp/devtools_access_test.cpp).
//
// `ream android:run` forwards the debugger to localhost on the developer's
// machine, where every web page the browser has open can reach it: browsers
// do not hold a WebSocket to the same-origin rule. What tells DevTools from
// a page is the request's Origin (DevTools sends `devtools://...` or none, a
// page its own) and its Host (a page reached by DNS rebinding sends its own
// name), as Node's inspector checks.

#pragma once

#include <string>

namespace orbit::devtools {

inline std::string lowerAscii(std::string s) {
  for (char& c : s) {
    if (c >= 'A' && c <= 'Z') c = static_cast<char>(c - 'A' + 'a');
  }
  return s;
}

// True when `host` (a Host header, port included or not) names this machine's
// loopback: localhost, 127.0.0.1 or [::1]. An empty Host (a tool speaking
// HTTP/1.0) is let through, as Node does: a browser always sends one.
inline bool loopbackHost(const std::string& host) {
  if (host.empty()) return true;
  std::string name = lowerAscii(host);
  if (name.front() == '[') {
    size_t close = name.find(']');
    if (close == std::string::npos) return false;
    std::string rest = name.substr(close + 1);
    if (!rest.empty() && rest.front() != ':') return false;
    name = name.substr(0, close + 1);
  } else {
    size_t colon = name.find(':');
    if (colon != std::string::npos) name = name.substr(0, colon);
  }
  return name == "localhost" || name == "127.0.0.1" || name == "[::1]";
}

// True when `origin` (an Origin header) is DevTools' own or absent: a web
// page always sends its own origin, and "null" from a sandboxed one.
inline bool devtoolsOrigin(const std::string& origin) {
  return origin.empty() || lowerAscii(origin).rfind("devtools://", 0) == 0;
}

} // namespace orbit::devtools
