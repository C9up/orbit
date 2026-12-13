package com.c9up.orbit.web

import android.content.ContextWrapper
import com.c9up.orbit.modules.OrbitContext
import com.c9up.orbit.modules.OrbitJson
import com.c9up.orbit.modules.OrbitModules
import okhttp3.HttpUrl.Companion.toHttpUrl
import okhttp3.Response
import okhttp3.WebSocket
import okhttp3.WebSocketListener
import okhttp3.mockwebserver.Dispatcher
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import okhttp3.mockwebserver.RecordedRequest
import okio.Buffer
import java.io.IOException
import java.net.InetSocketAddress
import java.net.Proxy
import java.net.ProxySelector
import java.net.SocketAddress
import java.net.URI
import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.TimeUnit
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test

/**
 * OrbitWeb through the module registry, as JS reaches it, against a local
 * HTTP server: what each request sends, and the events that come back.
 */
class OrbitWebModuleTest {
  private lateinit var server: MockWebServer
  private lateinit var base: String
  /** Another origin: the same routes on another port. */
  private lateinit var other: MockWebServer
  private lateinit var otherBase: String
  private val proxies: ProxySelector? = ProxySelector.getDefault()
  private val events = LinkedBlockingQueue<Pair<String, Map<String, Any?>>>()
  private var module = 0
  private val methods = mutableMapOf<String, Int>()

  @Before
  fun setUp() {
    server = MockWebServer()
    server.dispatcher =
      object : Dispatcher() {
        override fun dispatch(request: RecordedRequest): MockResponse = route(request)
      }
    server.start()
    base = server.url("/").toString().trimEnd('/')
    other = MockWebServer()
    other.dispatcher = server.dispatcher
    other.start()
    otherBase = other.url("/").toString().trimEnd('/')
    OrbitModules.context = OrbitContext(ContextWrapper(null))
    OrbitModules.emitter = { _, event, payload ->
      @Suppress("UNCHECKED_CAST")
      events.put(event to (OrbitJson.decode(payload) as Map<String, Any?>))
    }
    OrbitModules.register("OrbitWeb") { OrbitWebModule(it) }
    load()
  }

  /** A new OrbitWeb module, as a new JS runtime gets it. */
  private fun load() {
    OrbitModules.reset()
    methods.clear()
    @Suppress("UNCHECKED_CAST")
    val description = OrbitJson.decode(OrbitModules.describe("OrbitWeb")!!) as Map<String, Any?>
    module = (description["id"] as Number).toInt()
    @Suppress("UNCHECKED_CAST")
    (description["methods"] as List<List<String>>).forEachIndexed { i, m -> methods[m[0]] = i }
  }

  @After
  fun tearDown() {
    OrbitModules.reset()
    ProxySelector.setDefault(proxies)
    server.shutdown()
    other.shutdown()
  }

  private fun route(request: RecordedRequest): MockResponse {
    // Through a proxy the request line holds the whole URL.
    val target = request.requestLine.split(' ')[1]
    val url = if (target.startsWith("/")) request.requestUrl!! else target.toHttpUrl()
    val query = url.encodedQuery ?: ""
    return when (url.encodedPath) {
      "/echo" -> {
        val lines = buildString {
          append("${request.method} $query\n")
          for (name in request.headers.names()) append("$name: ${request.headers.values(name).joinToString(",")}\n")
          append("\n")
        }
        val body = Buffer().write(lines.toByteArray(Charsets.UTF_8)).write(request.body.readByteArray())
        MockResponse().setBody(body).addHeader("X-Custom", "one")
      }
      "/bytes" -> MockResponse().setBody(Buffer().write(byteArrayOf(0, 0xff.toByte(), 0xc3.toByte(), 1)))
      // U+00E9 split across two writes: the decoder must hold its first byte.
      "/text" ->
        MockResponse()
          .setBody(Buffer().write(byteArrayOf('a'.code.toByte(), 0xc3.toByte(), 0xa9.toByte(), 'b'.code.toByte())))
          .throttleBody(2, 100, TimeUnit.MILLISECONDS)
      "/redirect" -> MockResponse().setResponseCode(302).addHeader("Location", "/echo?from=redirect")
      "/away" -> MockResponse().setResponseCode(302).addHeader("Location", "$otherBase/back")
      "/back" -> MockResponse().setResponseCode(302).addHeader("Location", "$base/echo?from=back")
      "/cookie" ->
        MockResponse().setResponseCode(204).apply { url.queryParameterValues("set").filterNotNull().forEach { addHeader("Set-Cookie", it) } }
      "/see-other" -> MockResponse().setResponseCode(303).addHeader("Location", "$base/echo?from=303")
      "/keep" -> MockResponse().setResponseCode(307).addHeader("Location", "/echo?from=307")
      "/set-cookie" -> MockResponse().setResponseCode(204).addHeader("Set-Cookie", "orbit=1; Path=/")
      "/slow" -> MockResponse().setBody("late").setHeadersDelay(1500, TimeUnit.MILLISECONDS)
      "/ws" ->
        MockResponse()
          .addHeader("Sec-WebSocket-Protocol", "orbit.v1")
          .withWebSocketUpgrade(
            object : WebSocketListener() {
              override fun onMessage(webSocket: WebSocket, text: String) {
                if (text == "close") webSocket.close(4001, "bye") else webSocket.send(text)
              }

              override fun onMessage(webSocket: WebSocket, bytes: okio.ByteString) {
                webSocket.send(bytes)
              }

              override fun onClosing(webSocket: WebSocket, code: Int, reason: String) {
                webSocket.close(code, reason)
              }

              override fun onOpen(webSocket: WebSocket, response: Response) {}
            },
          )
      else -> MockResponse().setResponseCode(404).setBody("nope")
    }
  }

  private fun call(name: String, vararg args: Any?): Any? {
    val result = OrbitModules.call(module, methods.getValue(name), OrbitJson.encode(args.toList()))
    assertTrue("$name failed: $result", result.startsWith("v"))
    return OrbitJson.decode(result.substring(1))
  }

  private fun request(id: Int, url: String, vararg extra: Pair<String, Any?>) {
    val spec =
      mutableMapOf<String, Any?>(
        "method" to "GET",
        "url" to url,
        "headers" to emptyList<Any>(),
        "mode" to "whole",
        "timeout" to 0,
        "credentials" to true,
        "redirect" to "follow",
      )
    spec.putAll(extra)
    call("request", id, spec)
  }

  /** Events up to and including the one that ends exchange `id`. */
  private fun until(id: Int): List<Pair<String, Map<String, Any?>>> {
    val seen = mutableListOf<Pair<String, Map<String, Any?>>>()
    while (true) {
      val next = events.poll(5, TimeUnit.SECONDS) ?: throw AssertionError("no end for $id after $seen")
      if ((next.second["id"] as Number).toInt() != id) continue
      seen += next
      if (next.first == "httpComplete" || next.first == "httpError") return seen
    }
  }

  private fun List<Pair<String, Map<String, Any?>>>.of(event: String): Map<String, Any?> = first { it.first == event }.second

  @Test
  fun getsTextWithStatusAndHeaders() {
    request(1, "$base/echo?a=1", "headers" to listOf(listOf("X-Test", "é ✓")))
    val got = until(1)
    val response = got.of("httpResponse")
    assertEquals(200, response["status"])
    assertEquals("$base/echo?a=1", response["url"])
    assertEquals(false, response["redirected"])
    @Suppress("UNCHECKED_CAST")
    val headers = response["headers"] as List<List<String>>
    assertTrue(headers.contains(listOf("x-custom", "one")))
    val text = got.of("httpComplete")["text"] as String
    assertTrue(text, text.startsWith("GET a=1\n"))
    assertTrue(text, text.contains("X-Test: é ✓"))
  }

  @Test
  fun givesBytesThatAreNotUtf8AsBase64() {
    request(2, "$base/bytes")
    assertEquals("AP/DAQ==", until(2).of("httpComplete")["base64"])
  }

  @Test
  fun sendsBodiesAndForms() {
    request(
      3,
      "$base/echo",
      "method" to "POST",
      "headers" to listOf(listOf("content-type", "application/json")),
      "body" to mapOf("text" to "{\"é\":1}"),
    )
    val json = until(3).of("httpComplete")["text"] as String
    assertTrue(json, json.contains("Content-Type: application/json"))
    assertTrue(json, json.endsWith("{\"é\":1}"))

    request(4, "$base/echo", "method" to "PUT", "body" to mapOf("base64" to "AAEC"))
    assertTrue((until(4).of("httpComplete")["text"] as String).endsWith("\u0000\u0001\u0002"))

    val parts = listOf(mapOf("name" to "t", "value" to "v"), mapOf("name" to "f", "filename" to "a.bin", "type" to "", "base64" to "AQ=="))
    request(5, "$base/echo", "method" to "POST", "body" to mapOf("form" to parts))
    val form = until(5).of("httpComplete")["text"] as String
    assertTrue(form, form.contains("Content-Type: multipart/form-data; boundary="))
    assertTrue(form, form.contains("name=\"t\"\r\nContent-Length: 1\r\n\r\nv"))
    assertTrue(form, form.contains("name=\"f\"; filename=\"a.bin\"\r\nContent-Type: application/octet-stream"))

    request(6, "$base/echo", "method" to "POST")
    assertTrue((until(6).of("httpComplete")["text"] as String).startsWith("POST "))
  }

  @Test
  fun followsRedirectsAsABrowserDoes() {
    request(7, "$base/redirect", "method" to "POST", "body" to mapOf("text" to "gone"))
    val moved = until(7)
    assertEquals(true, moved.of("httpResponse")["redirected"])
    assertEquals("$base/echo?from=redirect", moved.of("httpResponse")["url"])
    assertTrue((moved.of("httpComplete")["text"] as String).startsWith("GET from=redirect\n"))

    request(8, "$base/keep", "method" to "POST", "body" to mapOf("text" to "kept"))
    val kept = until(8).of("httpComplete")["text"] as String
    assertTrue(kept, kept.startsWith("POST from=307\n") && kept.endsWith("kept"))

    request(9, "$base/see-other", "method" to "PUT", "body" to mapOf("text" to "x"))
    assertTrue((until(9).of("httpComplete")["text"] as String).startsWith("GET from=303\n"))

    request(10, "$base/redirect", "redirect" to "error")
    assertEquals("redirect", until(10).of("httpError")["message"])

    request(11, "$base/redirect", "redirect" to "manual")
    assertEquals(302, until(11).of("httpResponse")["status"])
  }

  @Test
  fun keepsCookiesForCredentialedRequestsOnly() {
    request(12, "$base/set-cookie")
    until(12)
    request(13, "$base/echo")
    assertTrue((until(13).of("httpComplete")["text"] as String).contains("Cookie: orbit=1"))
    request(14, "$base/echo", "credentials" to false)
    assertFalse((until(14).of("httpComplete")["text"] as String).contains("Cookie:"))
  }

  @Test
  fun leavesCredentialsBehindOnARedirectToAnotherOrigin() {
    val credentials =
      listOf(
        listOf("Authorization", "Bearer s3cret"),
        listOf("Proxy-Authorization", "Basic cDpx"),
        listOf("Cookie", "session=s3cret"),
        listOf("X-XSRF-TOKEN", "xsrf"),
        listOf("X-CSRF-TOKEN", "csrf"),
      )
    val headers = credentials + listOf(listOf("Accept", "text/plain"))
    // Here, to the other origin, and back: once dropped, they stay dropped.
    request(40, "$base/away", "headers" to headers, "credentials" to false)
    val away = until(40)
    assertEquals("$base/echo?from=back", away.of("httpResponse")["url"])
    val sent = away.of("httpComplete")["text"] as String
    for ((name) in credentials) assertFalse(sent, sent.contains("\n$name:", ignoreCase = true))
    assertTrue(sent, sent.contains("Accept: text/plain"))

    request(41, "$base/redirect", "headers" to headers, "credentials" to false)
    val kept = until(41).of("httpComplete")["text"] as String
    assertTrue(kept, kept.contains("Authorization: Bearer s3cret"))
    assertTrue(kept, kept.contains("X-XSRF-TOKEN: xsrf"))
  }

  /** Every request through `server` as an HTTP proxy, so hosts need no DNS. */
  private fun throughProxy() {
    val proxy = Proxy(Proxy.Type.HTTP, InetSocketAddress(server.hostName, server.port))
    ProxySelector.setDefault(
      object : ProxySelector() {
        override fun select(uri: URI?): List<Proxy> = listOf(proxy)

        override fun connectFailed(uri: URI?, sa: SocketAddress?, ioe: IOException?) {}
      },
    )
    load()
  }

  private fun cookiesTo(id: Int, url: String): String? {
    request(id, url)
    val text = until(id).of("httpComplete")["text"] as String
    return text.lines().firstOrNull { it.startsWith("Cookie: ") }?.removePrefix("Cookie: ")
  }

  @Test
  fun keepsCookiesToTheHostsRfc6265Allows() {
    throughProxy()
    // A host sets cookies for another domain, and for a public suffix: refused.
    request(50, "http://evil.example/cookie?set=session%3Dattacker%3B%20Domain%3Dgood.example&set=wide%3D1%3B%20Domain%3Dexample")
    until(50)
    assertNull(cookiesTo(51, "http://good.example/echo"))

    // A host-only cookie goes back to its exact host only.
    request(52, "http://good.example/cookie?set=session%3Ds3cret%3B%20HttpOnly")
    until(52)
    assertEquals("session=s3cret", cookiesTo(53, "http://good.example/echo"))
    assertNull(cookiesTo(54, "http://notgood.example/echo"))
    assertNull(cookiesTo(55, "http://sub.good.example/echo"))

    // A Domain cookie goes to the domain and its subdomains, not to look-alikes.
    request(56, "http://www.good.example/cookie?set=shared%3D1%3B%20Domain%3Dgood.example%3B%20Path%3D%2F")
    until(56)
    assertEquals("session=s3cret; shared=1", cookiesTo(57, "http://good.example/echo"))
    assertEquals("shared=1", cookiesTo(58, "http://sub.good.example/echo"))
    assertNull(cookiesTo(59, "http://notgood.example/echo"))

    // Max-Age=0 removes it.
    request(60, "http://good.example/cookie?set=session%3D%3B%20Max-Age%3D0")
    until(60)
    assertEquals("shared=1", cookiesTo(61, "http://good.example/echo"))
  }

  @Test
  fun keepsAPublicSuffixCookieToTheHostThatSetIt() {
    throughProxy()
    // co.uk sets a cookie for Domain=co.uk, its own host and a public suffix:
    // RFC 6265 5.3 step 5 makes it host-only, so no other *.co.uk gets it.
    request(70, "http://co.uk/cookie?set=test%3Dmarker%3B%20Domain%3Dco.uk%3B%20Path%3D%2F")
    until(70)
    assertNull(cookiesTo(71, "http://merchant.co.uk/echo"))
    assertEquals("test=marker", cookiesTo(72, "http://co.uk/echo"))
  }

  @Test
  fun refusesAMethodOrAHeaderThatWouldAddLines() {
    request(70, "$base/echo", "method" to "GET / HTTP/1.1\r\nHost: evil\r\nX: y")
    assertEquals("Invalid HTTP method", until(70).of("httpError")["message"])
    request(71, "$base/echo", "method" to "TRACE")
    assertEquals("Invalid HTTP method", until(71).of("httpError")["message"])
    request(72, "$base/echo", "headers" to listOf(listOf("X-A", "Bearer s3cret\r\nInjected: 1")))
    val refused = until(72).of("httpError")["message"] as String
    assertEquals("Invalid value for header 'X-A'", refused)
    request(73, "$base/echo", "headers" to listOf(listOf("X-A", "a\u0000b")))
    assertEquals("Invalid value for header 'X-A'", until(73).of("httpError")["message"])
    request(74, "$base/echo", "headers" to listOf(listOf("X-A\r\nInjected", "1")))
    assertEquals("Invalid header name", until(74).of("httpError")["message"])
    assertEquals(0, server.requestCount)
  }

  @Test
  fun streamsTextAndCountsBytes() {
    request(15, "$base/text", "mode" to "text")
    val text = until(15)
    assertEquals("aéb", text.filter { it.first == "httpData" }.joinToString("") { it.second["text"] as String })
    assertNull(text.of("httpComplete")["text"])

    request(16, "$base/text", "mode" to "bytes")
    val bytes = until(16)
    assertEquals(4, bytes.last { it.first == "httpProgress" }.second["loaded"])
    assertEquals("YcOpYg==", bytes.of("httpComplete")["base64"])
  }

  @Test
  fun timesOutAndAborts() {
    request(17, "$base/slow", "timeout" to 200)
    assertEquals(true, until(17).of("httpError")["timeout"])

    request(18, "$base/slow")
    Thread.sleep(100)
    call("abort", 18)
    request(19, "$base/echo")
    until(19)
    Thread.sleep(1600)
    assertTrue(events.none { (it.second["id"] as Number).toInt() == 18 && it.first != "httpResponse" })

    request(20, "http://127.0.0.1:1/")
    assertEquals(false, until(20).of("httpError")["timeout"])
  }

  @Test
  fun givesRandomBytes() {
    val first = call("randomBytes", 32) as String
    assertEquals(32, java.util.Base64.getDecoder().decode(first).size)
    assertFalse(first == call("randomBytes", 32))
  }

  @Test
  fun tellsUtf8FromBytes() {
    assertEquals("é", OrbitWebModule.strictUtf8(byteArrayOf(0xc3.toByte(), 0xa9.toByte())))
    assertNull(OrbitWebModule.strictUtf8(byteArrayOf(0xc3.toByte())))
  }

  /** Socket events for `id` until its close. */
  private fun socketUntilClose(id: Int): List<Pair<String, Map<String, Any?>>> {
    val seen = mutableListOf<Pair<String, Map<String, Any?>>>()
    while (true) {
      val next = events.poll(5, TimeUnit.SECONDS) ?: throw AssertionError("no close for $id after $seen")
      if ((next.second["id"] as Number).toInt() != id) continue
      seen += next
      if (next.first == "socketClose") return seen
    }
  }

  @Test
  fun talksOverAWebSocket() {
    call("socketOpen", 30, base.replace("http:", "ws:") + "/ws", listOf("orbit.v1", "other"))
    val open = events.poll(5, TimeUnit.SECONDS)!!
    assertEquals("socketOpen", open.first)
    assertEquals("orbit.v1", open.second["protocol"])
    call("socketSend", 30, mapOf("text" to "héllo"))
    call("socketSend", 30, mapOf("base64" to "AAH/"))
    call("socketSend", 30, mapOf("text" to "close"))
    val got = socketUntilClose(30)
    val messages = got.filter { it.first == "socketMessage" }.map { it.second["text"] ?: it.second["base64"] }
    assertEquals(listOf("héllo", "AAH/"), messages)
    val close = got.last().second
    assertEquals(listOf(4001, "bye", true), listOf(close["code"], close["reason"], close["clean"]))

    call("socketOpen", 31, base.replace("http:", "ws:") + "/ws", emptyList<String>())
    assertEquals("socketOpen", events.poll(5, TimeUnit.SECONDS)!!.first)
    call("socketClose", 31, 1000, "done")
    val closed = socketUntilClose(31).last().second
    assertEquals(listOf(1000, "done", true), listOf(closed["code"], closed["reason"], closed["clean"]))

    call("socketOpen", 32, "ws://127.0.0.1:1/", emptyList<String>())
    val refused = socketUntilClose(32)
    assertEquals(listOf("socketError", "socketClose"), refused.map { it.first })
    assertEquals(1006, refused.last().second["code"])
  }
}
