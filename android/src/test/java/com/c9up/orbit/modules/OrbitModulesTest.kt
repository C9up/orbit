package com.c9up.orbit.modules

import android.app.Activity
import android.content.ContextWrapper
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test

class Sample(context: OrbitContext) : OrbitModule(context) {
  var invalidated = false

  @OrbitMethod fun add(a: Double, b: Int): Double = a + b

  @OrbitMethod fun echo(map: OrbitMap, list: OrbitArray?): Map<String, Any?> =
    mapOf("name" to map.getString("name"), "nested" to map.getMap("nested")?.getBoolean("on"), "list" to list?.toArrayList())

  @OrbitMethod fun nothing() {}

  @OrbitMethod fun refuse(): Unit = throw OrbitException("E_ORBIT_SAMPLE_DENIED", "denied")

  @OrbitMethod fun crash(): Unit = throw IllegalStateException("boom")

  @OrbitMethod fun later(text: String, promise: OrbitPromise) {
    promise.resolve(text.uppercase())
    // A second settle is ignored.
    promise.reject("E_ORBIT_SAMPLE", "too late")
  }

  @OrbitMethod fun laterFails(promise: OrbitPromise): Unit = throw OrbitException("E_ORBIT_SAMPLE_GONE", "gone")

  @OrbitMethod fun ping(): Unit = emit("onPing", mapOf("n" to 1))

  fun notExposed() {}

  override fun invalidate() {
    invalidated = true
  }
}

class OrbitModulesTest {
  private val settled = mutableListOf<Triple<Long, String?, String?>>()
  private val emitted = mutableListOf<Triple<Int, String, String>>()
  private var latch = CountDownLatch(1)
  private var created: Sample? = null

  @Before
  fun setUp() {
    OrbitModules.context = OrbitContext(ContextWrapper(null))
    OrbitModules.settler = { call, error, value ->
      synchronized(settled) { settled += Triple(call, error, value) }
      latch.countDown()
    }
    OrbitModules.emitter = { id, event, payload -> emitted += Triple(id, event, payload) }
    OrbitModules.register("Sample") { Sample(it).also { module -> created = module } }
    OrbitModules.reset()
  }

  @After
  fun tearDown() {
    OrbitModules.reset()
  }

  private fun describe(): Pair<Int, List<String>> {
    @Suppress("UNCHECKED_CAST")
    val description = OrbitJson.decode(OrbitModules.describe("Sample")!!) as Map<String, Any?>
    @Suppress("UNCHECKED_CAST")
    val methods = description["methods"] as List<List<String>>
    return (description["id"] as Number).toInt() to methods.map { "${it[0]}:${it[1]}" }
  }

  private fun index(name: String): Int = describe().second.indexOfFirst { it.startsWith("$name:") }

  @Test
  fun describesTheAnnotatedMethodsOnly() {
    val (_, methods) = describe()
    assertEquals(
      listOf("add:sync", "crash:sync", "echo:sync", "later:promise", "laterFails:promise", "nothing:sync", "ping:sync", "refuse:sync"),
      methods,
    )
    assertNull(OrbitModules.describe("Nobody"))
  }

  @Test
  fun callsASyncMethodWithCoercedArguments() {
    val (id, _) = describe()
    assertEquals("v3.5", OrbitModules.call(id, index("add"), "[1.5, 2]"))
    assertEquals("vnull", OrbitModules.call(id, index("nothing"), "[]"))
    val echoed = OrbitModules.call(id, index("echo"), """[{"name":"café 😀","nested":{"on":true}}, [1, "a", null]]""")
    assertEquals("""v{"name":"café 😀","nested":true,"list":[1,"a",null]}""", echoed)
  }

  @Test
  fun reportsFailuresWithTheirCode() {
    val (id, _) = describe()
    assertEquals("""e{"code":"E_ORBIT_SAMPLE_DENIED","message":"denied"}""", OrbitModules.call(id, index("refuse"), "[]"))
    val crashed = OrbitModules.call(id, index("crash"), "[]")
    assertTrue(crashed, crashed.startsWith("""e{"code":"E_ORBIT_MODULE","message":"Sample.crash: IllegalStateException: boom"""))
    val missing = OrbitModules.call(id, index("add"), "[1]")
    assertTrue(missing, missing.contains("Sample.add: argument 2 is missing"))
    val wrong = OrbitModules.call(id, index("add"), """["x", 1]""")
    assertTrue(wrong, wrong.contains("argument 1 is not a double"))
  }

  @Test
  fun settlesAPromiseOnceFromTheModulesThread() {
    val (id, _) = describe()
    latch = CountDownLatch(1)
    OrbitModules.callAsync(id, index("later"), """["hi"]""", 41)
    assertTrue(latch.await(5, TimeUnit.SECONDS))
    Thread.sleep(50)
    assertEquals(listOf(Triple(41L, null, "\"HI\"")), synchronized(settled) { settled.toList() })
  }

  @Test
  fun rejectsAPromiseWhoseMethodThrows() {
    val (id, _) = describe()
    latch = CountDownLatch(1)
    OrbitModules.callAsync(id, index("laterFails"), "[]", 42)
    assertTrue(latch.await(5, TimeUnit.SECONDS))
    assertEquals(Triple(42L, """{"code":"E_ORBIT_SAMPLE_GONE","message":"gone"}""", null), settled.single())
  }

  @Test
  fun forgetsTheModulesOfARuntimeThatWentAway() {
    val (id, _) = describe()
    val first = created!!
    OrbitModules.reset()
    assertTrue(first.invalidated)
    assertTrue(OrbitModules.call(id, 0, "[]").startsWith("""e{"code":"E_ORBIT_MODULE_GONE""""))
    latch = CountDownLatch(1)
    OrbitModules.callAsync(id, 0, "[]", 43)
    assertEquals("E_ORBIT_MODULE_GONE", (OrbitJson.decode(settled.single().second!!) as Map<*, *>)["code"])
    // A new runtime gets a new module, under a new id.
    val (again, _) = describe()
    assertTrue(again != id)
    assertTrue(created !== first)
  }

  @Test
  fun emitsOnlyForALiveModule() {
    val (id, _) = describe()
    OrbitModules.call(id, index("ping"), "[]")
    assertEquals(listOf(Triple(id, "onPing", """{"n":1}""")), emitted.toList())
    val module = created!!
    OrbitModules.reset()
    module.ping()
    assertEquals(1, emitted.size)
  }

  @Test
  fun aListenerAddedInTheForegroundHearsResumeAtOnce() {
    val heard = mutableListOf<String>()
    val listener =
      object : OrbitLifecycleListener {
        override fun onHostResume() {
          heard += "resume"
        }

        override fun onHostPause() {
          heard += "pause"
        }
      }
    val activity = Activity()
    OrbitModules.Follow.onActivityResumed(activity)
    try {
      OrbitModules.context!!.addLifecycleListener(listener)
      assertEquals(listOf("resume"), heard)
      // Added twice: no second resume.
      OrbitModules.context!!.addLifecycleListener(listener)
      OrbitModules.Follow.onActivityPaused(activity)
      OrbitModules.context!!.removeLifecycleListener(listener)
      // In the background: nothing until the next resume.
      OrbitModules.context!!.addLifecycleListener(listener)
      assertEquals(listOf("resume", "pause"), heard)
    } finally {
      OrbitModules.context!!.removeLifecycleListener(listener)
      OrbitModules.Follow.onActivityDestroyed(activity)
    }
  }
}
