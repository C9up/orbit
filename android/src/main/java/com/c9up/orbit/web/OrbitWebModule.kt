package com.c9up.orbit.web

import android.net.Uri
import android.util.Base64
import com.c9up.orbit.modules.OrbitArray
import com.c9up.orbit.modules.OrbitContext
import com.c9up.orbit.modules.OrbitMap
import com.c9up.orbit.modules.OrbitMethod
import com.c9up.orbit.modules.OrbitModule
import java.io.File
import java.io.InputStream
import java.net.URI
import java.nio.ByteBuffer
import java.nio.CharBuffer
import java.nio.charset.CharsetDecoder
import java.nio.charset.CodingErrorAction
import java.security.SecureRandom
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.Executors
import java.util.concurrent.ScheduledExecutorService
import java.util.concurrent.TimeUnit
import okhttp3.Call
import okhttp3.Cookie
import okhttp3.Headers
import okhttp3.HttpUrl
import okhttp3.HttpUrl.Companion.toHttpUrlOrNull
import okhttp3.MediaType
import okhttp3.MediaType.Companion.toMediaTypeOrNull
import okhttp3.MultipartBody
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody
import okhttp3.RequestBody.Companion.toRequestBody
import okhttp3.Response
import okhttp3.WebSocket
import okhttp3.WebSocketListener
import okio.BufferedSink
import okio.ByteString
import okio.ByteString.Companion.toByteString
import okio.source

/**
 * The network under orbit's `fetch`, `XMLHttpRequest` and `WebSocket` on the
 * Hermes host (`@c9up/orbit/web`), over OkHttp. JS starts an exchange with
 * an id it chose and hears it through events carrying that id:
 *
 * - `httpResponse` {status, statusText, url, redirected, headers}, then the
 *   body as the request's `mode` asks (`httpData`, `httpProgress`,
 *   `httpComplete`), or `httpError` {message, timeout} at any point;
 * - `socketOpen`, `socketMessage`, `socketError`, `socketClose`.
 *
 * Redirects are followed here rather than by OkHttp, as a browser does: a
 * 303, or a 301/302 answering a POST, goes on as a GET without a body, and
 * `redirect: "error" | "manual"` stops at the first one. A hop to another
 * origin leaves the credentials JS set behind. One cookie jar, in memory,
 * serves every request that sends `credentials`.
 */
class OrbitWebModule(context: OrbitContext) : OrbitModule(context) {
  private val client: OkHttpClient =
    OkHttpClient.Builder()
      .followRedirects(false)
      .followSslRedirects(false)
      .connectTimeout(30, TimeUnit.SECONDS)
      .readTimeout(0, TimeUnit.MILLISECONDS)
      .writeTimeout(0, TimeUnit.MILLISECONDS)
      .build()
  private val cookies = CookieJar()
  private val exchanges = ConcurrentHashMap<Int, Exchange>()
  private val sockets = ConcurrentHashMap<Int, WebSocket>()
  private val workers = Executors.newCachedThreadPool { r -> Thread(r, "orbit-web").apply { isDaemon = true } }
  private val timers: ScheduledExecutorService =
    Executors.newSingleThreadScheduledExecutor { r -> Thread(r, "orbit-web-timer").apply { isDaemon = true } }
  private val random = SecureRandom()

  /** One request in flight: the call running now (one per redirect hop), and whether it ended. */
  private class Exchange {
    @Volatile var call: Call? = null
    @Volatile var done = false
  }

  @OrbitMethod
  fun request(id: Int, spec: OrbitMap) {
    val exchange = Exchange()
    exchanges[id] = exchange
    val timeout = if (spec.hasKey("timeout") && !spec.isNull("timeout")) spec.getDouble("timeout").toLong() else 0L
    if (timeout > 0) {
      timers.schedule({ fail(id, "timeout", true) }, timeout, TimeUnit.MILLISECONDS)
    }
    workers.execute {
      try {
        run(id, exchange, RequestSpec.read(spec, context))
      } catch (error: Exception) {
        fail(id, error.message ?: error.javaClass.simpleName, false)
      }
    }
  }

  @OrbitMethod
  fun abort(id: Int) {
    val exchange = exchanges.remove(id) ?: return
    exchange.done = true
    exchange.call?.cancel()
  }

  @OrbitMethod
  fun socketOpen(id: Int, url: String, protocols: OrbitArray) {
    val target = url.replaceFirst(Regex("^ws(s?)://", RegexOption.IGNORE_CASE), "http$1://")
    val builder = Request.Builder().url(target)
    val list = (0 until protocols.size()).mapNotNull { protocols.getString(it) }
    if (list.isNotEmpty()) builder.header("Sec-WebSocket-Protocol", list.joinToString(", "))
    target.toHttpUrlOrNull()?.let { cookies.header(it) }?.let { builder.header("Cookie", it) }
    val socket = client.newWebSocket(builder.build(), SocketListener(id))
    sockets[id] = socket
  }

  @OrbitMethod
  fun socketSend(id: Int, data: OrbitMap) {
    val socket = sockets[id] ?: return
    val text = data.getString("text")
    if (text != null) socket.send(text) else socket.send(decode64(data.getString("base64") ?: "").toByteString())
  }

  @OrbitMethod
  fun socketClose(id: Int, code: Int, reason: String) {
    val socket = sockets[id] ?: return
    // Before the handshake ends there is nothing to close: drop it, which
    // reports an error and a 1006 close as a browser does.
    if (!socket.close(code, reason)) socket.cancel()
  }

  @OrbitMethod
  fun randomBytes(count: Int): String {
    val bytes = ByteArray(count)
    random.nextBytes(bytes)
    return encode64(bytes)
  }

  override fun invalidate() {
    for (id in exchanges.keys.toList()) abort(id)
    for (socket in sockets.values) socket.cancel()
    sockets.clear()
  }

  private fun fail(id: Int, message: String, timeout: Boolean) {
    val exchange = exchanges.remove(id) ?: return
    exchange.done = true
    exchange.call?.cancel()
    emit("httpError", mapOf("id" to id, "message" to message, "timeout" to timeout))
  }

  private fun run(id: Int, exchange: Exchange, spec: RequestSpec) {
    var url = spec.url.toHttpUrlOrNull() ?: throw IllegalArgumentException("Invalid URL: ${spec.url}")
    var method = spec.method
    var body = spec.body
    var redirected = false
    var sent = spec.headers
    for (hop in 0..20) {
      val builder = Request.Builder().url(url)
      val headers = Headers.Builder()
      for ((name, value) in sent) {
        // OkHttp sets these from the body and the connection.
        if (body == null && name.equals("content-type", ignoreCase = true)) continue
        if (name.equals("content-length", ignoreCase = true)) continue
        headers.addUnsafeNonAscii(name, value)
      }
      if (spec.credentials) cookies.header(url)?.let { headers.set("Cookie", it) }
      builder.headers(headers.build())
      val requestBody = body ?: if (method in NEEDS_BODY) ByteArray(0).toRequestBody(null) else null
      builder.method(method, requestBody)
      val call = client.newCall(builder.build())
      exchange.call = call
      if (exchange.done) {
        call.cancel()
        return
      }
      val response = call.execute()
      response.use {
        if (spec.credentials) cookies.take(url, response.headers("Set-Cookie"))
        val location = response.header("Location")
        if (response.code in REDIRECTS && location != null && spec.redirect != "manual") {
          val next = url.resolve(location)
          if (spec.redirect == "error" || next == null || hop == 20) {
            fail(id, "redirect", false)
            return
          }
          val keep = response.code == 307 || response.code == 308 || (method != "POST" && response.code != 303)
          if (!keep) {
            method = if (method == "HEAD") "HEAD" else "GET"
            body = null
          }
          // Fetch drops Authorization when a redirect leaves the origin; the
          // other credentials go too, and once gone they stay gone.
          if (!sameOrigin(url, next)) sent = sent.filterNot { it.first.lowercase() in CREDENTIALS }
          url = next
          redirected = true
          return@use
        }
        deliver(id, exchange, spec, response, redirected)
        return
      }
    }
  }

  private fun deliver(id: Int, exchange: Exchange, spec: RequestSpec, response: Response, redirected: Boolean) {
    val pairs = response.headers.map { (name, value) -> listOf(name.lowercase(), value) }
    emit(
      "httpResponse",
      mapOf(
        "id" to id,
        "status" to response.code,
        "statusText" to response.message,
        "url" to response.request.url.toString(),
        "redirected" to redirected,
        "headers" to pairs,
      ),
    )
    val source = response.body?.source()
    val total = response.body?.contentLength() ?: -1L
    val chunk = ByteArray(16 * 1024)
    val whole = java.io.ByteArrayOutputStream()
    val decoder = if (spec.mode == "text") utf8(CodingErrorAction.REPLACE) else null
    val pending = ByteBuffer.allocate(chunk.size + 8)
    var loaded = 0L
    val input = source?.inputStream()
    while (input != null) {
      val n = input.read(chunk)
      if (n < 0) break
      if (exchange.done) return
      loaded += n
      when (spec.mode) {
        "text" -> {
          pending.put(chunk, 0, n)
          pending.flip()
          val text = CharBuffer.allocate(pending.remaining() + 1)
          decoder?.decode(pending, text, false)
          pending.compact()
          text.flip()
          emit("httpData", mapOf("id" to id, "text" to text.toString(), "loaded" to loaded))
        }
        "bytes" -> {
          whole.write(chunk, 0, n)
          emit("httpProgress", mapOf("id" to id, "loaded" to loaded, "total" to total))
        }
        else -> whole.write(chunk, 0, n)
      }
    }
    if (exchanges.remove(id) == null) return
    exchange.done = true
    when (spec.mode) {
      "text" -> {
        pending.flip()
        val tail = CharBuffer.allocate(pending.remaining() * 2 + 2)
        decoder?.decode(pending, tail, true)
        decoder?.flush(tail)
        tail.flip()
        if (tail.isNotEmpty()) emit("httpData", mapOf("id" to id, "text" to tail.toString(), "loaded" to loaded))
        emit("httpComplete", mapOf("id" to id))
      }
      else -> {
        val bytes = whole.toByteArray()
        val text = if (spec.mode == "whole") strictUtf8(bytes) else null
        emit(
          "httpComplete",
          if (text != null) mapOf("id" to id, "text" to text) else mapOf("id" to id, "base64" to encode64(bytes)),
        )
      }
    }
  }

  /**
   * Cookies as RFC 6265 keeps them, parsed and matched by OkHttp's `Cookie`:
   * a `Domain` must domain-match the host that set it and not be a public
   * suffix, and a cookie without one goes back to that exact host only.
   * java.net's `CookieManager` took any `Domain` and matched by raw suffix.
   */
  internal class CookieJar {
    private val kept = mutableListOf<Cookie>()

    @Synchronized
    fun take(url: HttpUrl, headers: List<String>) {
      for (header in headers) {
        val cookie = scoped(url, Cookie.parse(url, header) ?: continue)
        // A cookie with the same name, domain and path is replaced in place:
        // it keeps its creation time, which orders cookies of equal paths.
        val at = kept.indexOfFirst { it.name == cookie.name && it.domain == cookie.domain && it.path == cookie.path }
        when {
          cookie.expiresAt <= System.currentTimeMillis() -> if (at >= 0) kept.removeAt(at)
          at >= 0 -> kept[at] = cookie
          else -> kept += cookie
        }
      }
    }

    /**
     * RFC 6265 5.3 step 5: a `Domain` that is a public suffix is refused,
     * unless it is the very host that set it, and then the cookie is
     * host-only. OkHttp refuses the first case but keeps the second as a
     * Domain cookie, which `co.uk` would then send to every `*.co.uk`.
     */
    private fun scoped(url: HttpUrl, cookie: Cookie): Cookie {
      if (cookie.hostOnly || cookie.domain != url.host || url.topPrivateDomain() != null) return cookie
      return Cookie.Builder()
        .name(cookie.name)
        .value(cookie.value)
        .hostOnlyDomain(cookie.domain)
        .path(cookie.path)
        .expiresAt(cookie.expiresAt)
        .apply {
          if (cookie.secure) secure()
          if (cookie.httpOnly) httpOnly()
        }
        .build()
    }

    /** The `Cookie` header for `url`: longer paths first, as RFC 6265 asks; null when none matches. */
    @Synchronized
    fun header(url: HttpUrl): String? {
      val now = System.currentTimeMillis()
      kept.removeAll { it.expiresAt <= now }
      val found = kept.filter { it.matches(url) }.sortedByDescending { it.path.length }
      return if (found.isEmpty()) null else found.joinToString("; ") { "${it.name}=${it.value}" }
    }
  }

  private inner class SocketListener(private val id: Int) : WebSocketListener() {
    @Volatile private var closed = false

    private fun close(code: Int, reason: String, clean: Boolean) {
      if (closed) return
      closed = true
      sockets.remove(id)
      emit("socketClose", mapOf("id" to id, "code" to code, "reason" to reason, "clean" to clean))
    }

    override fun onOpen(webSocket: WebSocket, response: Response) {
      cookies.take(response.request.url, response.headers("Set-Cookie"))
      emit(
        "socketOpen",
        mapOf(
          "id" to id,
          "protocol" to (response.header("Sec-WebSocket-Protocol") ?: ""),
          "extensions" to (response.header("Sec-WebSocket-Extensions") ?: ""),
        ),
      )
    }

    override fun onMessage(webSocket: WebSocket, text: String) {
      emit("socketMessage", mapOf("id" to id, "text" to text))
    }

    override fun onMessage(webSocket: WebSocket, bytes: ByteString) {
      emit("socketMessage", mapOf("id" to id, "base64" to encode64(bytes.toByteArray())))
    }

    override fun onClosing(webSocket: WebSocket, code: Int, reason: String) {
      // Answer the peer's close; onClosed follows once the answer is out.
      webSocket.close(code, reason)
    }

    override fun onClosed(webSocket: WebSocket, code: Int, reason: String) = close(code, reason, true)

    override fun onFailure(webSocket: WebSocket, t: Throwable, response: Response?) {
      if (closed) return
      emit("socketError", mapOf("id" to id, "message" to (t.message ?: t.javaClass.simpleName)))
      close(1006, "", false)
    }
  }

  /** What JS asked for, read once on the JS thread's call. */
  internal class RequestSpec(
    val method: String,
    val url: String,
    val headers: List<Pair<String, String>>,
    val body: RequestBody?,
    val mode: String,
    val credentials: Boolean,
    val redirect: String,
  ) {
    companion object {
      fun read(spec: OrbitMap, context: OrbitContext?): RequestSpec {
        val headers = mutableListOf<Pair<String, String>>()
        for (item in spec.getArray("headers")?.toArrayList().orEmpty()) {
          val pair = item as? List<*> ?: continue
          headers += (pair.getOrNull(0)?.toString() ?: continue) to (pair.getOrNull(1)?.toString() ?: "")
        }
        val method = spec.getString("method") ?: "GET"
        // OkHttp writes the method and header values as they are, so CR or
        // LF in one would add lines to the request: JS checks them, and so
        // does this, whatever JS sends. Neither is quoted (a token may be).
        require(TOKEN.matches(method) && method.uppercase() !in FORBIDDEN_METHODS) { "Invalid HTTP method" }
        for ((name, value) in headers) {
          require(TOKEN.matches(name)) { "Invalid header name" }
          require(value.none { it == '\r' || it == '\n' || it == '\u0000' }) { "Invalid value for header '$name'" }
        }
        val type = headers.lastOrNull { it.first.equals("content-type", ignoreCase = true) }?.second?.toMediaTypeOrNull()
        return RequestSpec(
          method = method,
          url = spec.getString("url") ?: "",
          headers = headers,
          body = spec.getMap("body")?.let { body(it, type, context) },
          mode = spec.getString("mode") ?: "whole",
          credentials = spec.hasKey("credentials") && !spec.isNull("credentials") && spec.getBoolean("credentials"),
          redirect = spec.getString("redirect") ?: "follow",
        )
      }

      private fun body(body: OrbitMap, type: MediaType?, context: OrbitContext?): RequestBody {
        body.getString("text")?.let { return it.toByteArray(Charsets.UTF_8).toRequestBody(type) }
        body.getString("base64")?.let { return decode64(it).toRequestBody(type) }
        val parts = body.getArray("form") ?: return ByteArray(0).toRequestBody(type)
        val form = MultipartBody.Builder().setType(MultipartBody.FORM)
        for (i in 0 until parts.size()) {
          val part = parts.getMap(i) ?: continue
          val name = part.getString("name") ?: continue
          val value = part.getString("value")
          if (value != null) {
            form.addFormDataPart(name, value)
            continue
          }
          val filename = part.getString("filename") ?: "blob"
          val partType = (part.getString("type") ?: "").ifEmpty { "application/octet-stream" }.toMediaTypeOrNull()
          val base64 = part.getString("base64")
          val uri = part.getString("uri")
          val content =
            when {
              base64 != null -> decode64(base64).toRequestBody(partType)
              uri != null -> UriBody(uri, partType, context)
              else -> ByteArray(0).toRequestBody(partType)
            }
          form.addFormDataPart(name, filename, content)
        }
        return form.build()
      }
    }
  }

  /** A form part read from a `file://` path or a `content://` URI as it is sent. */
  private class UriBody(private val uri: String, private val type: MediaType?, private val context: OrbitContext?) :
    RequestBody() {
    override fun contentType(): MediaType? = type

    override fun writeTo(sink: BufferedSink) {
      open().use { sink.writeAll(it.source()) }
    }

    private fun open(): InputStream =
      when {
        uri.startsWith("content:") ->
          context?.applicationContext?.contentResolver?.openInputStream(Uri.parse(uri))
            ?: throw java.io.FileNotFoundException(uri)
        uri.startsWith("file:") -> File(URI(uri)).inputStream()
        else -> File(uri).inputStream()
      }
  }

  internal companion object {
    private val REDIRECTS = setOf(301, 302, 303, 307, 308)

    /** An HTTP token: what a method and a header name must be. */
    private val TOKEN = Regex("[!#$%&'*+.^_`|~0-9A-Za-z-]+")

    /** Methods Fetch and XHR refuse. */
    private val FORBIDDEN_METHODS = setOf("CONNECT", "TRACE", "TRACK")

    /**
     * Headers a redirect to another origin drops: Fetch's Authorization, the
     * cookies and proxy credentials an app can set where a page cannot, and
     * the CSRF tokens AdonisJS's Shield reads.
     */
    private val CREDENTIALS = setOf("authorization", "proxy-authorization", "cookie", "x-xsrf-token", "x-csrf-token")

    private fun sameOrigin(a: HttpUrl, b: HttpUrl): Boolean = a.scheme == b.scheme && a.host == b.host && a.port == b.port

    /** Methods OkHttp refuses without a body: they get an empty one. */
    private val NEEDS_BODY = setOf("POST", "PUT", "PATCH", "PROPPATCH", "REPORT")

    fun utf8(action: CodingErrorAction): CharsetDecoder =
      Charsets.UTF_8.newDecoder().onMalformedInput(action).onUnmappableCharacter(action)

    /** `bytes` as text when they are valid UTF-8, else null. */
    fun strictUtf8(bytes: ByteArray): String? =
      runCatching { utf8(CodingErrorAction.REPORT).decode(ByteBuffer.wrap(bytes)).toString() }.getOrNull()

    // java.util.Base64, not android.util.Base64: the same on API 26+ and in
    // local unit tests, where android.util is a stub. minSdk 24 phones lack
    // java.util.Base64, so they go through android.util.Base64.
    fun encode64(bytes: ByteArray): String =
      if (hasJavaBase64) java.util.Base64.getEncoder().encodeToString(bytes)
      else Base64.encodeToString(bytes, Base64.NO_WRAP)

    fun decode64(text: String): ByteArray =
      if (hasJavaBase64) java.util.Base64.getMimeDecoder().decode(text)
      else Base64.decode(text, Base64.DEFAULT)

    private val hasJavaBase64 = runCatching { Class.forName("java.util.Base64") }.isSuccess
  }
}
