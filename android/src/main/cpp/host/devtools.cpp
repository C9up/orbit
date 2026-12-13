// The Hermes debugger of a debug build (story 07-06). Hermes' CDP agent
// (debug hermes-android AAR) speaks the Chrome DevTools protocol; this file
// gives it a transport: a small HTTP and WebSocket server on the abstract
// socket `<process>.devtools`, which `ream android:run` forwards with
// `adb forward tcp:<port> localabstract:<process>.devtools`.
//
//   GET /json, /json/list    the one target, for chrome://inspect
//   GET /json/version        what speaks
//   any WebSocket upgrade    a CDP session: one CDPAgent per connection
//
// The agent's work on the runtime goes through the JS thread's task queue
// (jshost::post) or, while paused, through Hermes' own interrupts: never from
// the socket's threads. Only adb (the shell user), root and the app itself
// may connect, and of what reaches the forwarded port only DevTools: a web
// page's Origin or Host is refused (devtools_access.h).

#ifdef ORBIT_DEVTOOLS

#include "devtools.h"
#include "devtools_access.h"
#include "jshost.h"

#include <android/log.h>
#include <hermes/cdp/CDPAgent.h>
#include <hermes/cdp/CDPDebugAPI.h>
#include <sys/socket.h>
#include <sys/un.h>
#include <unistd.h>

#include <algorithm>
#include <array>
#include <cerrno>
#include <chrono>
#include <cstddef>
#include <cstdint>
#include <cstring>
#include <fstream>
#include <memory>
#include <mutex>
#include <optional>
#include <string>
#include <thread>
#include <utility>
#include <vector>

namespace jsi = facebook::jsi;
namespace cdp = facebook::hermes::cdp;
using facebook::hermes::HermesRuntime;

namespace jshost::devtools {

namespace {

constexpr const char* kTag = "OrbitDevTools";
constexpr int32_t kContext = 1;
constexpr uint64_t kMaxMessage = 64u << 20;

HermesRuntime* gRuntime = nullptr;
std::unique_ptr<cdp::CDPDebugAPI> gApi;
std::string gProcess;

// --- SHA-1 and base64, for the WebSocket handshake (RFC 6455, 4.2.2).

uint32_t rol(uint32_t x, int n) { return (x << n) | (x >> (32 - n)); }

std::array<uint8_t, 20> sha1(const std::string& input) {
  uint32_t h[5] = {0x67452301, 0xEFCDAB89, 0x98BADCFE, 0x10325476, 0xC3D2E1F0};
  std::string m = input;
  uint64_t bits = static_cast<uint64_t>(input.size()) * 8;
  m.push_back(static_cast<char>(0x80));
  while (m.size() % 64 != 56) {
    m.push_back('\0');
  }
  for (int i = 7; i >= 0; i--) {
    m.push_back(static_cast<char>((bits >> (i * 8)) & 0xff));
  }
  for (size_t off = 0; off < m.size(); off += 64) {
    uint32_t w[80];
    for (int i = 0; i < 16; i++) {
      w[i] = static_cast<uint32_t>(static_cast<uint8_t>(m[off + 4 * i])) << 24 |
             static_cast<uint32_t>(static_cast<uint8_t>(m[off + 4 * i + 1])) << 16 |
             static_cast<uint32_t>(static_cast<uint8_t>(m[off + 4 * i + 2])) << 8 |
             static_cast<uint32_t>(static_cast<uint8_t>(m[off + 4 * i + 3]));
    }
    for (int i = 16; i < 80; i++) {
      w[i] = rol(w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16], 1);
    }
    uint32_t a = h[0], b = h[1], c = h[2], d = h[3], e = h[4];
    for (int i = 0; i < 80; i++) {
      uint32_t f, k;
      if (i < 20) {
        f = (b & c) | (~b & d);
        k = 0x5A827999;
      } else if (i < 40) {
        f = b ^ c ^ d;
        k = 0x6ED9EBA1;
      } else if (i < 60) {
        f = (b & c) | (b & d) | (c & d);
        k = 0x8F1BBCDC;
      } else {
        f = b ^ c ^ d;
        k = 0xCA62C1D6;
      }
      uint32_t t = rol(a, 5) + f + e + k + w[i];
      e = d;
      d = c;
      c = rol(b, 30);
      b = a;
      a = t;
    }
    h[0] += a;
    h[1] += b;
    h[2] += c;
    h[3] += d;
    h[4] += e;
  }
  std::array<uint8_t, 20> out{};
  for (int i = 0; i < 20; i++) {
    out[i] = static_cast<uint8_t>(h[i / 4] >> (24 - 8 * (i % 4)));
  }
  return out;
}

std::string base64(const uint8_t* data, size_t size) {
  static const char* kDigits = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
  std::string out;
  for (size_t i = 0; i < size; i += 3) {
    uint32_t n = static_cast<uint32_t>(data[i]) << 16;
    if (i + 1 < size) n |= static_cast<uint32_t>(data[i + 1]) << 8;
    if (i + 2 < size) n |= data[i + 2];
    out.push_back(kDigits[(n >> 18) & 63]);
    out.push_back(kDigits[(n >> 12) & 63]);
    out.push_back(i + 1 < size ? kDigits[(n >> 6) & 63] : '=');
    out.push_back(i + 2 < size ? kDigits[n & 63] : '=');
  }
  return out;
}

// --- One client's socket.

class Connection {
 public:
  explicit Connection(int fd) : fd_(fd) {}
  ~Connection() { ::close(fd_); }

  // Up to `n` bytes, the buffered ones first; false when the peer is gone.
  bool read(void* into, size_t n) {
    auto* out = static_cast<char*>(into);
    size_t taken = std::min(n, buffered_.size());
    std::memcpy(out, buffered_.data(), taken);
    buffered_.erase(0, taken);
    while (taken < n) {
      ssize_t got = ::recv(fd_, out + taken, n - taken, 0);
      if (got <= 0) {
        return false;
      }
      taken += static_cast<size_t>(got);
    }
    return true;
  }

  // The request line and headers; what follows them stays buffered.
  bool readHead(std::string& head) {
    char chunk[1024];
    for (;;) {
      size_t end = buffered_.find("\r\n\r\n");
      if (end != std::string::npos) {
        head = buffered_.substr(0, end);
        buffered_.erase(0, end + 4);
        return true;
      }
      if (buffered_.size() > 16384) {
        return false;
      }
      ssize_t got = ::recv(fd_, chunk, sizeof chunk, 0);
      if (got <= 0) {
        return false;
      }
      buffered_.append(chunk, static_cast<size_t>(got));
    }
  }

  // Any thread: the agent answers from wherever it runs.
  void write(const std::string& bytes) {
    std::lock_guard<std::mutex> lock(writing_);
    size_t sent = 0;
    while (open_ && sent < bytes.size()) {
      ssize_t n = ::send(fd_, bytes.data() + sent, bytes.size() - sent, MSG_NOSIGNAL);
      if (n <= 0) {
        open_ = false;
        return;
      }
      sent += static_cast<size_t>(n);
    }
  }

  void frame(uint8_t opcode, const std::string& payload) {
    std::string out;
    out.push_back(static_cast<char>(0x80 | opcode));
    uint64_t size = payload.size();
    if (size < 126) {
      out.push_back(static_cast<char>(size));
    } else if (size < 65536) {
      out.push_back(static_cast<char>(126));
      out.push_back(static_cast<char>(size >> 8));
      out.push_back(static_cast<char>(size & 0xff));
    } else {
      out.push_back(static_cast<char>(127));
      for (int i = 7; i >= 0; i--) {
        out.push_back(static_cast<char>((size >> (i * 8)) & 0xff));
      }
    }
    out += payload;
    write(out);
  }

  void close() {
    std::lock_guard<std::mutex> lock(writing_);
    open_ = false;
    ::shutdown(fd_, SHUT_RDWR);
  }

 private:
  int fd_;
  std::string buffered_;
  std::mutex writing_;
  bool open_ = true;
};

std::string lower(std::string s) {
  for (char& c : s) {
    if (c >= 'A' && c <= 'Z') c = static_cast<char>(c - 'A' + 'a');
  }
  return s;
}

// The value of header `name` (lowercase), or "".
std::string header(const std::string& head, const std::string& name) {
  size_t at = 0;
  while ((at = head.find("\r\n", at)) != std::string::npos) {
    at += 2;
    size_t colon = head.find(':', at);
    size_t end = head.find("\r\n", at);
    if (colon == std::string::npos || (end != std::string::npos && colon > end)) {
      continue;
    }
    if (lower(head.substr(at, colon - at)) == name) {
      std::string value = head.substr(colon + 1, end == std::string::npos ? std::string::npos : end - colon - 1);
      size_t first = value.find_first_not_of(" \t");
      return first == std::string::npos ? "" : value.substr(first);
    }
  }
  return "";
}

void respond(Connection& c, const char* status, const std::string& body) {
  c.write(std::string("HTTP/1.1 ") + status + "\r\nContent-Type: application/json; charset=UTF-8\r\n" +
          "Content-Length: " + std::to_string(body.size()) + "\r\nConnection: close\r\n\r\n" + body);
}

// `authority` is what loopbackAuthority() rebuilt from the Host header.
std::string targets(const std::string& authority) {
  std::string at = authority.empty() ? "localhost:9229" : authority;
  return "[{\"id\":\"orbit\",\"type\":\"node\",\"title\":\"" + gProcess +
         "\",\"description\":\"orbit (Hermes)\",\"url\":\"index.bundle\",\"faviconUrl\":\"\"," +
         "\"webSocketDebuggerUrl\":\"ws://" + at + "/orbit\"," +
         "\"devtoolsFrontendUrl\":\"devtools://devtools/bundled/js_app.html?experiments=true&v8only=true&ws=" + at +
         "/orbit\"}]";
}

// A CDP session over the WebSocket, until either side closes it.
void session(const std::shared_ptr<Connection>& c) {
  std::unique_ptr<cdp::CDPAgent> agent = cdp::CDPAgent::create(
      kContext, *gApi,
      [](facebook::hermes::debugger::RuntimeTask task) {
        jshost::post([task = std::move(task)](jsi::Runtime&) { task(*gRuntime); });
      },
      [c](const std::string& message) { c->frame(0x1, message); });
  std::string message;
  bool text = false;
  for (;;) {
    uint8_t head[2];
    if (!c->read(head, 2)) break;
    bool fin = head[0] & 0x80;
    uint8_t opcode = head[0] & 0x0f;
    uint64_t size = head[1] & 0x7f;
    if (size == 126) {
      uint8_t ext[2];
      if (!c->read(ext, 2)) break;
      size = static_cast<uint64_t>(ext[0]) << 8 | ext[1];
    } else if (size == 127) {
      uint8_t ext[8];
      if (!c->read(ext, 8)) break;
      size = 0;
      for (uint8_t byte : ext) size = size << 8 | byte;
    }
    if (size > kMaxMessage) break;
    uint8_t mask[4] = {0, 0, 0, 0};
    bool masked = head[1] & 0x80;
    if (masked && !c->read(mask, 4)) break;
    std::string payload(static_cast<size_t>(size), '\0');
    if (size > 0 && !c->read(payload.data(), payload.size())) break;
    if (masked) {
      for (size_t i = 0; i < payload.size(); i++) payload[i] = static_cast<char>(payload[i] ^ mask[i % 4]);
    }
    if (opcode == 0x8) {
      c->frame(0x8, payload.substr(0, 2));
      break;
    }
    if (opcode == 0x9) {
      c->frame(0xA, payload);
      continue;
    }
    if (opcode == 0x1 || opcode == 0x2) {
      text = opcode == 0x1;
      message = std::move(payload);
    } else if (opcode == 0x0) {
      message += payload;
      if (message.size() > kMaxMessage) break;
    } else {
      continue;
    }
    if (fin && text) {
      agent->handleCommand(std::move(message));
      message.clear();
    }
  }
  c->close();
  // Hermes may still post tasks while it lets go: the JS thread runs them.
  agent.reset();
}

void serve(int client) {
  auto c = std::make_shared<Connection>(client);
  std::string head;
  if (!c->readHead(head)) return;
  size_t space = head.find(' ');
  size_t second = head.find(' ', space + 1);
  std::string path = space == std::string::npos ? "" : head.substr(space + 1, second - space - 1);
  path = path.substr(0, path.find('?'));
  // A web page in the developer's browser reaches the forwarded port too:
  // only DevTools' own origin, on a loopback name, gets in (bug 032).
  std::optional<std::string> authority = orbit::devtools::loopbackAuthority(header(head, "host"));
  if (!authority || !orbit::devtools::devtoolsOrigin(header(head, "origin"))) {
    __android_log_print(ANDROID_LOG_WARN, kTag, "debugger refused a request from a web page");
    respond(*c, "403 Forbidden", "{}");
    return;
  }
  if (lower(header(head, "upgrade")) == "websocket") {
    std::string key = header(head, "sec-websocket-key");
    auto digest = sha1(key + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11");
    c->write("HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n"
             "Sec-WebSocket-Accept: " +
             base64(digest.data(), digest.size()) + "\r\n\r\n");
    __android_log_print(ANDROID_LOG_INFO, kTag, "debugger attached");
    session(c);
    __android_log_print(ANDROID_LOG_INFO, kTag, "debugger detached");
  } else if (path == "/json" || path == "/json/list") {
    respond(*c, "200 OK", targets(*authority));
  } else if (path == "/json/version") {
    respond(*c, "200 OK", "{\"Browser\":\"orbit/Hermes\",\"Protocol-Version\":\"1.3\"}");
  } else {
    respond(*c, "404 Not Found", "{}");
  }
}

std::string processName() {
  std::ifstream in("/proc/self/cmdline", std::ios::binary);
  std::string name;
  std::getline(in, name, '\0');
  return name;
}

void acceptClients(int server) {
  for (;;) {
    int client = ::accept4(server, nullptr, nullptr, SOCK_CLOEXEC);
    if (client < 0) {
      continue;
    }
    ucred peer{};
    socklen_t size = sizeof peer;
    bool allowed = ::getsockopt(client, SOL_SOCKET, SO_PEERCRED, &peer, &size) == 0 &&
                   (peer.uid == 0 || peer.uid == 2000 || peer.uid == ::getuid());
    if (!allowed) {
      ::close(client);
      continue;
    }
    std::thread(serve, client).detach();
  }
}

} // namespace

void start(HermesRuntime& runtime) {
  gRuntime = &runtime;
  gApi = cdp::CDPDebugAPI::create(runtime);
  gProcess = processName();
  std::string name = gProcess + ".devtools";
  int server = ::socket(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC, 0);
  sockaddr_un address{};
  address.sun_family = AF_UNIX;
  if (server < 0 || name.size() + 1 > sizeof address.sun_path) {
    __android_log_print(ANDROID_LOG_WARN, kTag, "no debugger: cannot open its socket");
    return;
  }
  // Abstract namespace: sun_path starts with a NUL, and the length says where the name ends.
  std::memcpy(address.sun_path + 1, name.data(), name.size());
  auto length = static_cast<socklen_t>(offsetof(sockaddr_un, sun_path) + 1 + name.size());
  if (::bind(server, reinterpret_cast<sockaddr*>(&address), length) != 0 || ::listen(server, 4) != 0) {
    __android_log_print(ANDROID_LOG_WARN, kTag, "no debugger: %s is taken (%s)", name.c_str(), std::strerror(errno));
    ::close(server);
    return;
  }
  __android_log_print(ANDROID_LOG_INFO, kTag, "debugger at localabstract:%s", name.c_str());
  std::thread(acceptClients, server).detach();
}

void console(jsi::Runtime& rt, int level, const jsi::Value* args, size_t count) {
  if (gApi == nullptr) {
    return;
  }
  static const cdp::ConsoleAPIType kType[] = {
      cdp::ConsoleAPIType::kDebug, cdp::ConsoleAPIType::kLog, cdp::ConsoleAPIType::kWarning,
      cdp::ConsoleAPIType::kError};
  std::vector<jsi::Value> values;
  values.reserve(count);
  for (size_t i = 0; i < count; i++) {
    values.emplace_back(rt, args[i]);
  }
  double now = std::chrono::duration<double, std::milli>(std::chrono::system_clock::now().time_since_epoch()).count();
  gApi->addConsoleMessage(cdp::ConsoleMessage(now, kType[level < 0 ? 0 : level > 3 ? 3 : level], std::move(values)));
}

} // namespace jshost::devtools

#endif // ORBIT_DEVTOOLS
