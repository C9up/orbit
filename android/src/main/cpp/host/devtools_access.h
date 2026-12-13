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

#include <optional>
#include <string>

namespace orbit::devtools {

inline std::string lowerAscii(std::string s) {
  for (char& c : s) {
    if (c >= 'A' && c <= 'Z') c = static_cast<char>(c - 'A' + 'a');
  }
  return s;
}

// The authority `host` (a Host header) names when it is this machine's
// loopback: localhost, 127.0.0.1 or [::1], then nothing or `:` and a port of
// 1 to 65535 in decimal digits (RFC 3986, section 3.2.3). It comes back
// rebuilt from what was checked, lower case and the port without leading
// zeros, so what a caller writes in a response is never the raw header.
// An empty Host (a tool speaking HTTP/1.0) gives an empty authority, as Node
// lets it through: a browser always sends one. Anything else gives nothing.
inline std::optional<std::string> loopbackAuthority(const std::string& host) {
  if (host.empty()) return std::string();
  std::string text = lowerAscii(host);
  std::string name;
  size_t rest;
  if (text.front() == '[') {
    size_t close = text.find(']');
    if (close == std::string::npos) return std::nullopt;
    name = text.substr(0, close + 1);
    rest = close + 1;
  } else {
    rest = text.find(':');
    if (rest == std::string::npos) rest = text.size();
    name = text.substr(0, rest);
  }
  if (name != "localhost" && name != "127.0.0.1" && name != "[::1]") return std::nullopt;
  if (rest == text.size()) return name;
  if (text[rest] != ':') return std::nullopt;
  std::string digits = text.substr(rest + 1);
  if (digits.empty() || digits.size() > 5) return std::nullopt;
  long port = 0;
  for (char c : digits) {
    if (c < '0' || c > '9') return std::nullopt;
    port = port * 10 + (c - '0');
  }
  if (port < 1 || port > 65535) return std::nullopt;
  return name + ":" + std::to_string(port);
}

// True when `origin` (an Origin header) is DevTools' own or absent: a web
// page always sends its own origin, and "null" from a sandboxed one.
inline bool devtoolsOrigin(const std::string& origin) {
  return origin.empty() || lowerAscii(origin).rfind("devtools://", 0) == 0;
}

} // namespace orbit::devtools
