package com.c9up.orbit.modules

import com.c9up.orbit.OrbitFonts

import android.app.Activity
import android.app.Application
import android.content.Intent
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.util.Log
import java.lang.reflect.InvocationTargetException
import java.lang.reflect.Method
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicInteger

/**
 * The app's native modules: the packages register them by name when the app
 * starts (`reamNative.android.modules`, which `ream android:*` turns into
 * [register] calls), JS reaches them through orbit's JSI registry
 * (orbit_modules.cpp), and this object creates them on first use, calls their
 * methods and carries their results and events back.
 *
 * It does not depend on React Native: the same modules run in an app on
 * React Native (orbit's NativeOrbit installs the registry in its runtime) and
 * in one on orbit's own Hermes host.
 */
object OrbitModules {
  private const val TAG = "OrbitModules"

  private class Loaded(
    val name: String,
    val module: OrbitModule,
    val methods: List<Method>,
  )

  private val factories = ConcurrentHashMap<String, (OrbitContext) -> OrbitModule>()

  // JS thread: created on JS's first use, by name and by id. Ids are never
  // reused, so a result or an event of a module from a runtime that went away
  // cannot reach the one that replaced it.
  private val byName = HashMap<String, Loaded>()
  private val byId = ConcurrentHashMap<Int, Loaded>()
  private val nextId = AtomicInteger(1)

  /** Where promise methods run: off the JS thread, one call after another, as React Native ran them. */
  private val executor =
    Executors.newSingleThreadExecutor { Thread(it, "orbit-modules").apply { isDaemon = true } }

  private val lifecycle = CopyOnWriteArrayList<OrbitLifecycleListener>()

  @Volatile internal var context: OrbitContext? = null

  @Volatile internal var activity: Activity? = null
    private set

  /** Whether [activity] is resumed: a listener added then hears onHostResume at once. */
  @Volatile private var resumed = false

  private val main by lazy { Handler(Looper.getMainLooper()) }

  /**
   * Start the registry with the app: called from `Application.onCreate`, by
   * the app `ream android:*` generates (orbit's `reamNative.android.initializer`).
   * Again later is harmless.
   */
  @JvmStatic
  @Synchronized
  fun start(app: Application) {
    if (context != null) return
    context = OrbitContext(app.applicationContext)
    OrbitFonts.start(app.assets)
    app.registerActivityLifecycleCallbacks(Follow)
  }

  /** Register the module JS reaches as `name`, created by `factory` the first time JS asks for it. */
  @JvmStatic
  fun register(name: String, factory: (OrbitContext) -> OrbitModule) {
    factories[name] = factory
  }

  /** The activity that shows orbit's views (OrbitHost.attach), if the registry started after it. */
  internal fun attach(activity: Activity) {
    start(activity.application)
    if (this.activity == null) this.activity = activity
  }

  // ---- The activity: followed for currentActivity and the lifecycle listeners.

  internal object Follow : Application.ActivityLifecycleCallbacks {
    override fun onActivityCreated(a: Activity, state: Bundle?) {
      activity = a
    }

    override fun onActivityStarted(a: Activity) {}

    override fun onActivityResumed(a: Activity) {
      activity = a
      resumed = true
      for (listener in lifecycle) guarded { listener.onHostResume() }
    }

    override fun onActivityPaused(a: Activity) {
      if (a !== activity) return
      resumed = false
      for (listener in lifecycle) guarded { listener.onHostPause() }
    }

    override fun onActivityStopped(a: Activity) {}

    override fun onActivitySaveInstanceState(a: Activity, state: Bundle) {}

    override fun onActivityDestroyed(a: Activity) {
      if (a !== activity) return
      activity = null
      resumed = false
      for (listener in lifecycle) guarded { listener.onHostDestroy() }
    }
  }

  /**
   * A module created while the app is already in the foreground (JS's first
   * call, usually) hears onHostResume at once, on the main thread, as React
   * Native's addLifecycleEventListener did: a module that starts its work on
   * resume starts it.
   */
  internal fun addLifecycleListener(listener: OrbitLifecycleListener) {
    if (!lifecycle.addIfAbsent(listener) || !resumed) return
    val resume = Runnable {
      // Paused or removed in between: the pause already won.
      if (resumed && lifecycle.contains(listener)) guarded { listener.onHostResume() }
    }
    if (Looper.myLooper() == Looper.getMainLooper()) resume.run() else main.post(resume)
  }

  internal fun removeLifecycleListener(listener: OrbitLifecycleListener) {
    lifecycle.remove(listener)
  }

  // ---- Activity results and permission answers, which only the activity receives.

  // Request codes stay in 16 bits: ComponentActivity refuses larger ones.
  private val nextRequest = AtomicInteger(0x0B00)
  private val results = ConcurrentHashMap<Int, (Int, Intent?) -> Unit>()
  private val permissions = ConcurrentHashMap<Int, (IntArray) -> Unit>()

  private fun requestCode(): Int = 0x0B00 + (nextRequest.getAndIncrement() and 0x3FF)

  internal fun startForResult(intent: Intent, onResult: (Int, Intent?) -> Unit): Boolean {
    val current = activity ?: return false
    val code = requestCode()
    results[code] = onResult
    try {
      current.startActivityForResult(intent, code)
    } catch (e: RuntimeException) {
      results.remove(code)
      throw e
    }
    return true
  }

  internal fun requestPermissions(wanted: Array<String>, onResult: (IntArray) -> Unit): Boolean {
    val current = activity ?: return false
    val code = requestCode()
    permissions[code] = onResult
    current.requestPermissions(wanted, code)
    return true
  }

  /** The activity's `onActivityResult`: true when the result was for a module. */
  @JvmStatic
  fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?): Boolean {
    val callback = results.remove(requestCode) ?: return false
    guarded { callback(resultCode, data) }
    return true
  }

  /** The activity's `onRequestPermissionsResult`: true when the answer was for a module. */
  @JvmStatic
  fun onRequestPermissionsResult(requestCode: Int, asked: Array<out String>, grants: IntArray): Boolean {
    val callback = permissions.remove(requestCode) ?: return false
    guarded { callback(grants) }
    return true
  }

  // ---- Called by orbit_modules.cpp, on the JS thread.

  /**
   * A new JS runtime installed the registry (the first, or one after a reload
   * during development): the modules of the last one are invalidated and
   * dropped, and are created again on first use.
   */
  @JvmStatic
  fun reset() {
    val old = byName.values.toList()
    byName.clear()
    byId.clear()
    for (loaded in old) {
      guarded { loaded.module.invalidate() }
      if (loaded.module is OrbitLifecycleListener) removeLifecycleListener(loaded.module)
    }
  }

  /**
   * The module JS asks for, created on first use: `{"id":n,"methods":[[name,
   * "sync" | "promise"], …]}`, or null when no package registered it.
   */
  @JvmStatic
  fun describe(name: String): String? {
    val loaded = byName[name] ?: load(name) ?: return null
    val methods =
      loaded.methods.map { listOf(it.name, if (takesPromise(it)) "promise" else "sync") }
    return OrbitJson.encode(mapOf("id" to loaded.module.id, "methods" to methods))
  }

  private fun load(name: String): Loaded? {
    val factory = factories[name] ?: return null
    val ctx = context ?: error("OrbitModules.start(app) was not called: no module can be created")
    val module = factory(ctx)
    val methods =
      module.javaClass.methods
        .filter { it.isAnnotationPresent(OrbitMethod::class.java) }
        .sortedBy { it.name }
    val names = methods.groupBy { it.name }.filterValues { it.size > 1 }.keys
    require(names.isEmpty()) { "$name: more than one @OrbitMethod named ${names.joinToString()}" }
    module.id = nextId.getAndIncrement()
    val loaded = Loaded(name, module, methods)
    byName[name] = loaded
    byId[module.id] = loaded
    return loaded
  }

  private fun takesPromise(method: Method): Boolean =
    method.parameterTypes.lastOrNull() == OrbitPromise::class.java

  /** A synchronous method: `v` and its result as JSON, or `e` and `{code, message}`. */
  @JvmStatic
  fun call(id: Int, method: Int, args: String): String {
    val loaded = byId[id] ?: return failure("E_ORBIT_MODULE_GONE", "this module's runtime went away")
    val target = loaded.methods.getOrNull(method) ?: return failure("E_ORBIT_MODULE", "no method $method")
    return try {
      val result = target.invoke(loaded.module, *arguments(loaded, target, OrbitJson.decodeList(args), null))
      "v" + OrbitJson.encode(if (target.returnType == Void.TYPE) null else result)
    } catch (e: Throwable) {
      val cause = if (e is InvocationTargetException) e.targetException else e
      failure(codeOf(cause), messageOf(loaded, target, cause))
    }
  }

  /** A promise method, run on the modules' thread; its promise settles through [settle]. */
  @JvmStatic
  fun callAsync(id: Int, method: Int, args: String, call: Long) {
    val promise = OrbitPromise(call)
    val loaded = byId[id]
    if (loaded == null) {
      promise.reject("E_ORBIT_MODULE_GONE", "this module's runtime went away")
      return
    }
    val target = loaded.methods.getOrNull(method)
    if (target == null) {
      promise.reject("E_ORBIT_MODULE", "no method $method")
      return
    }
    executor.execute {
      try {
        target.invoke(loaded.module, *arguments(loaded, target, OrbitJson.decodeList(args), promise))
      } catch (e: Throwable) {
        val cause = if (e is InvocationTargetException) e.targetException else e
        promise.reject(codeOf(cause), messageOf(loaded, target, cause), cause)
      }
    }
  }

  private fun failure(code: String, message: String): String =
    "e" + OrbitJson.encode(mapOf("code" to code, "message" to message))

  private fun codeOf(error: Throwable): String = (error as? OrbitException)?.code ?: "E_ORBIT_MODULE"

  private fun messageOf(loaded: Loaded, method: Method, error: Throwable): String =
    if (error is OrbitException) {
      error.message ?: error.code
    } else {
      "${loaded.name}.${method.name}: ${error.javaClass.simpleName}: ${error.message}"
    }

  /** JS's arguments, as the method's parameter types take them. */
  private fun arguments(loaded: Loaded, method: Method, values: List<Any?>, promise: OrbitPromise?): Array<Any?> {
    val types = method.parameterTypes
    val count = if (promise != null) types.size - 1 else types.size
    val out = arrayOfNulls<Any?>(types.size)
    for (i in 0 until count) {
      out[i] = coerce(values.getOrNull(i), types[i]) {
        "${loaded.name}.${method.name}: argument ${i + 1} $it"
      }
    }
    if (promise != null) out[types.size - 1] = promise
    return out
  }

  @Suppress("UNCHECKED_CAST")
  internal fun coerce(value: Any?, type: Class<*>, fail: (String) -> String): Any? {
    if (value == null) {
      if (type.isPrimitive) throw IllegalArgumentException(fail("is missing"))
      return null
    }
    return when (type) {
      java.lang.Double.TYPE, java.lang.Double::class.java -> (value as? Number)?.toDouble()
      java.lang.Integer.TYPE, java.lang.Integer::class.java -> (value as? Number)?.toInt()
      java.lang.Long.TYPE, java.lang.Long::class.java -> (value as? Number)?.toLong()
      java.lang.Float.TYPE, java.lang.Float::class.java -> (value as? Number)?.toFloat()
      java.lang.Boolean.TYPE, java.lang.Boolean::class.java -> value as? Boolean
      String::class.java -> value as? String
      OrbitMap::class.java -> (value as? Map<String, Any?>)?.let(::OrbitMap)
      OrbitArray::class.java -> (value as? List<Any?>)?.let(::OrbitArray)
      Map::class.java -> value as? Map<*, *>
      List::class.java -> value as? List<*>
      Any::class.java -> value
      else -> throw IllegalArgumentException(fail("has a type a module cannot take: ${type.name}"))
    } ?: throw IllegalArgumentException(fail("is not a ${type.simpleName}"))
  }

  // ---- Back to JS.

  // orbit_modules.cpp in an app; a recorder in the JVM tests, which load no native library.
  internal var settler: (Long, String?, String?) -> Unit = { call, error, value -> nativeSettle(call, error, value) }
  internal var emitter: (Int, String, String) -> Unit = { id, event, payload -> nativeEmit(id, event, payload) }

  internal fun settle(call: Long, error: String?, value: String?) = settler(call, error, value)

  internal fun emit(id: Int, event: String, payload: Any?) {
    if (byId.containsKey(id)) emitter(id, event, OrbitJson.encode(payload))
  }

  @JvmStatic private external fun nativeSettle(call: Long, error: String?, value: String?)

  @JvmStatic private external fun nativeEmit(module: Int, event: String, payload: String)

  private inline fun guarded(block: () -> Unit) {
    try {
      block()
    } catch (e: RuntimeException) {
      Log.e(TAG, "a module's callback failed", e)
    }
  }
}
