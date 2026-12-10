package com.c9up.orbit.modules

/**
 * A native module: the platform code behind a package's JS API, reached from
 * JS by its registered name (`nativeModule(name)` in `@c9up/orbit/modules`).
 *
 *     class OrbitClipboardModule(context: OrbitContext) : OrbitModule(context) {
 *       @OrbitMethod fun readText(promise: OrbitPromise) { … }
 *     }
 *
 * It is created the first time JS asks for it, and lives as long as the app.
 */
abstract class OrbitModule(protected val context: OrbitContext) {
  /** Set by the registry when it creates the module. */
  internal var id: Int = 0

  /**
   * Send `event` to the JS listeners of this module (`addListener`), from any
   * thread. `payload` is any value [OrbitJson] can write.
   */
  fun emit(event: String, payload: Any?) {
    if (id != 0) OrbitModules.emit(id, event, payload)
  }

  /** The JS runtime went away (a reload during development): stop what runs for it. */
  open fun invalidate() {}
}
