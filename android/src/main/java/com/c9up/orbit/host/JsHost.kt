package com.c9up.orbit.host

import android.app.Application
import android.content.res.AssetManager
import android.os.Handler
import android.os.Looper
import android.os.Trace
import android.util.Log
import android.view.Choreographer
import com.c9up.orbit.OrbitHost
import com.c9up.orbit.modules.OrbitModules
import com.facebook.soloader.nativeloader.NativeLoader
import com.facebook.soloader.nativeloader.SystemDelegate
import java.io.IOException
import java.net.HttpURLConnection
import java.net.URL

/**
 * orbit's own JS host: Hermes on a thread of its own, without React Native.
 * The app's native library links orbit's host (`orbit_host_link` in
 * orbit.cmake); its `Application.onCreate` registers the native modules,
 * then starts the JS:
 *
 *     OrbitModules.register("OrbitWeb") { OrbitWebModule(it) }
 *     JsHost.start(this, "app")
 *
 * The JS starts with the process, before any activity: its first commits
 * wait for orbit's root (OrbitHost.attach) and go out in its first frame.
 * The activity is [OrbitActivity].
 */
object JsHost {
  private const val TAG = "OrbitJS"
  private val main = Handler(Looper.getMainLooper())

  /**
   * Load `library`, bind orbit to it and run the app's bundle on a new JS
   * thread. Call once, on the UI thread.
   *
   * The bundle: the JS `devServer` serves (a debug build, `ream android:run`)
   * when it answers, else the bytecode file `file` (an update robledo
   * staged), else the APK's asset `asset`.
   */
  @JvmStatic
  @JvmOverloads
  fun start(
    app: Application,
    library: String,
    asset: String = "orbit.hbc",
    file: String? = null,
    devServer: String? = null,
  ) {
    Trace.beginSection("orbit.host.start")
    // fbjni loads its own library through NativeLoader the first time Hermes
    // calls Java (its Intl): React Native set it up, orbit's host does.
    NativeLoader.initIfUninitialized(SystemDelegate())
    System.loadLibrary(library)
    // Caches OrbitHost's and OrbitModules' classes and methods from this
    // thread, which has the app's class loader: the JS thread needs them.
    OrbitHost.library = library
    OrbitHost.init()
    OrbitModules.start(app)
    OrbitModules.register(OrbitAppModule.NAME) { OrbitAppModule(it) }
    val metrics = app.resources.displayMetrics
    val width = metrics.widthPixels / metrics.density
    val height = metrics.heightPixels / metrics.density
    // A Java thread, so JNI calls from JS (orbit, Hermes' Intl) see the app's classes.
    Thread(null, {
      val source = devServer?.let(::fetch)
      when {
        source != null -> nativeRun(null, null, null, source, "index.bundle", width, height)
        file != null -> nativeRun(null, null, file, null, file.substringAfterLast('/'), width, height)
        else -> nativeRun(app.assets, asset, null, null, asset, width, height)
      }
    }, "orbit-js", 8L shl 20).start()
    Trace.endSection()
  }

  /**
   * The JS the development server serves, or null when it does not answer:
   * the build's own bundle runs then (the app started away from `ream
   * android:run`).
   */
  private fun fetch(url: String): ByteArray? =
    try {
      val connection = URL(url).openConnection() as HttpURLConnection
      connection.connectTimeout = 1500
      connection.readTimeout = 60_000
      try {
        if (connection.responseCode != 200) {
          val said = connection.errorStream?.use { String(it.readBytes()) }.orEmpty()
          Log.e(TAG, "the development server could not bundle the app:\n$said")
          null
        } else {
          connection.inputStream.use { it.readBytes() }
        }
      } finally {
        connection.disconnect()
      }
    } catch (e: IOException) {
      Log.w(TAG, "no development server at $url (${e.message}): running the bundle inside the app")
      null
    }

  /** `__jshostRequestFrame`: hear the next vsync. From the JS thread. */
  @JvmStatic
  fun requestFrame() {
    main.post { Choreographer.getInstance().postFrameCallback { nativeFrame(it) } }
  }

  /** Runs the bundle, then serves the JS thread's tasks and timers: never returns. */
  @JvmStatic
  private external fun nativeRun(
    assets: AssetManager?,
    asset: String?,
    file: String?,
    source: ByteArray?,
    url: String,
    width: Float,
    height: Float,
  )

  @JvmStatic private external fun nativeFrame(frameTimeNanos: Long)
}
