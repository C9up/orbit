package com.c9up.orbit.host

import android.content.Intent
import android.content.res.Configuration
import com.c9up.orbit.modules.OrbitContext
import com.c9up.orbit.modules.OrbitMethod
import com.c9up.orbit.modules.OrbitModule

/**
 * What `@c9up/orbit/app` asks the app's activity on orbit's own host:
 * the phone's light / dark setting, how the app was opened and the default
 * back. Its events: `back` (the back button or gesture), `colorScheme` (the
 * setting changed), `remount` (a new activity shows the app again),
 * `launch` (an intent opened the app).
 * [JsHost.start] registers it as `OrbitApp`.
 */
class OrbitAppModule(context: OrbitContext) : OrbitModule(context) {
  companion object {
    const val NAME = "OrbitApp"

    /** The module JS created, if it asked for it yet: [OrbitActivity] sends it its events. */
    @Volatile
    internal var current: OrbitAppModule? = null

    internal fun schemeOf(configuration: Configuration): String =
      if (configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK == Configuration.UI_MODE_NIGHT_YES) "dark" else "light"

    /** The last intent that opened the app, as JS gets it; null before the first activity. */
    @Volatile
    private var last: Map<String, Any?>? = null
    private var launches = 0

    /**
     * `intent` opened the app (a new activity, or `onNewIntent`): JS hears it.
     * Its URL and its string extras only, numbered so JS takes each once.
     */
    @Synchronized
    internal fun launched(intent: Intent?) {
      val launch = launchOf(++launches, intent)
      last = launch
      current?.emit("launch", launch)
    }

    internal fun launchOf(id: Int, intent: Intent?): Map<String, Any?> {
      val extras = sortedMapOf<String, String>()
      val bundle = intent?.extras
      if (bundle != null) {
        for (key in bundle.keySet()) {
          @Suppress("DEPRECATION")
          val value = bundle.get(key)
          if (value is String) extras[key] = value
        }
      }
      return mapOf("id" to id, "url" to intent?.dataString, "extras" to extras)
    }
  }

  init {
    current = this
  }

  /** `light` or `dark`, as the phone is set now. */
  @OrbitMethod
  fun colorScheme(): String = schemeOf(context.applicationContext.resources.configuration)

  /** The last intent that opened the app (`launch`), or null while no activity was created. */
  @OrbitMethod
  fun launch(): Map<String, Any?>? = last

  /** Nothing in the app went back: the activity goes back as any Android app does. */
  @OrbitMethod
  fun exit() {
    context.runOnUiThread { (context.currentActivity as? OrbitActivity)?.defaultBack() }
  }

  override fun invalidate() {
    if (current === this) current = null
  }
}
