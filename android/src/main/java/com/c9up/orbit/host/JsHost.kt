package com.c9up.orbit.host

import android.app.Application
import android.content.res.AssetManager
import android.os.Handler
import android.os.Looper
import android.os.Trace
import android.view.Choreographer
import com.c9up.orbit.OrbitHost
import com.c9up.orbit.modules.OrbitModules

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
 */
object JsHost {
  private val main = Handler(Looper.getMainLooper())

  /**
   * Load `library`, bind orbit to it and run the bytecode bundle `bundle`
   * from the APK's assets on a new JS thread. Call once, on the UI thread.
   */
  @JvmStatic
  fun start(app: Application, library: String, bundle: String = "orbit.hbc") {
    Trace.beginSection("orbit.host.start")
    System.loadLibrary(library)
    // Caches OrbitHost's and OrbitModules' classes and methods from this
    // thread, which has the app's class loader: the JS thread needs them.
    OrbitHost.library = library
    OrbitHost.init()
    OrbitModules.start(app)
    val metrics = app.resources.displayMetrics
    val width = metrics.widthPixels / metrics.density
    val height = metrics.heightPixels / metrics.density
    // A Java thread, so JNI calls from JS (orbit, Hermes' Intl) see the app's classes.
    Thread(null, { nativeRun(app.assets, bundle, width, height) }, "orbit-js", 8L shl 20).start()
    Trace.endSection()
  }

  /** `__jshostRequestFrame`: hear the next vsync. From the JS thread. */
  @JvmStatic
  fun requestFrame() {
    main.post { Choreographer.getInstance().postFrameCallback { nativeFrame(it) } }
  }

  /** Runs the bundle, then serves the JS thread's tasks and timers: never returns. */
  @JvmStatic private external fun nativeRun(assets: AssetManager, bundle: String, width: Float, height: Float)

  @JvmStatic private external fun nativeFrame(frameTimeNanos: Long)
}
