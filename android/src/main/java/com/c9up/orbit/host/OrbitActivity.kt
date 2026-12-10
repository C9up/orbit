package com.c9up.orbit.host

import android.app.Activity
import android.content.Intent
import android.content.res.Configuration
import android.graphics.Canvas
import android.graphics.Color
import android.os.Build
import android.os.Bundle
import android.view.View
import android.view.WindowInsetsController
import android.view.WindowManager
import android.view.ViewGroup
import android.widget.FrameLayout
import com.c9up.orbit.OrbitHost
import com.c9up.orbit.OrbitRoot
import com.c9up.orbit.modules.OrbitModules

/**
 * The activity of an app on orbit's own host ([JsHost]): it shows orbit's
 * root, hands the back button, the light / dark setting, a new activity and
 * the intents that open it to `@c9up/orbit/app`, and the activity results
 * and permission answers to the native modules that asked.
 *
 *     class MainActivity : OrbitActivity()
 *
 * Its manifest entry handles `uiMode` (and the size changes) itself, so a
 * change of theme is an event, not a new activity. The window is edge to
 * edge: orbit's root lays the app out inside the system bars itself.
 *
 * The intents' URL and string extras reach the app as they are: the activity
 * is exported (it is the launcher), so any app on the phone can open it with
 * values of its choosing, which the app checks as a web page checks its URL.
 */
open class OrbitActivity : Activity() {
  private companion object {
    /** Whether an activity showed the app before this one, in this process. */
    var shown = false
  }

  private var reported = false

  override fun onCreate(savedInstanceState: Bundle?) {
    super.onCreate(savedInstanceState)
    edgeToEdge(resources.configuration)
    val root = OrbitHost.attach(this) as OrbitRoot
    // Fully drawn at the first frame with the app's content: what `adb shell
    // am start -W` and the start-up measures read.
    val frame = object : FrameLayout(this) {
      override fun dispatchDraw(canvas: Canvas) {
        super.dispatchDraw(canvas)
        if (!reported && root.content.childCount > 0) {
          reported = true
          post { reportFullyDrawn() }
        }
      }
    }
    frame.addView(root, FrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT))
    setContentView(frame)
    // The app, its state and its listeners outlive an activity: a new one
    // only needs every view again.
    if (shown) OrbitAppModule.current?.emit("remount", null)
    shown = true
    OrbitAppModule.launched(intent)
  }

  override fun onNewIntent(intent: Intent) {
    super.onNewIntent(intent)
    setIntent(intent)
    OrbitAppModule.launched(intent)
  }

  override fun onConfigurationChanged(newConfig: Configuration) {
    super.onConfigurationChanged(newConfig)
    edgeToEdge(newConfig)
    OrbitAppModule.current?.emit("colorScheme", OrbitAppModule.schemeOf(newConfig))
  }

  /**
   * Draw under the status and navigation bars, which are transparent, with
   * icons that read on the app's light or dark background.
   */
  private fun edgeToEdge(configuration: Configuration) {
    val light = OrbitAppModule.schemeOf(configuration) == "light"
    window.statusBarColor = Color.TRANSPARENT
    window.navigationBarColor = Color.TRANSPARENT
    if (Build.VERSION.SDK_INT >= 28) {
      window.attributes.layoutInDisplayCutoutMode = WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES
    }
    if (Build.VERSION.SDK_INT >= 29) {
      window.isNavigationBarContrastEnforced = false
    }
    if (Build.VERSION.SDK_INT >= 30) {
      window.setDecorFitsSystemWindows(false)
      val bars = WindowInsetsController.APPEARANCE_LIGHT_STATUS_BARS or WindowInsetsController.APPEARANCE_LIGHT_NAVIGATION_BARS
      // The window's controller lives on its decor view, which does not exist
      // before setContentView: reading decorView creates it.
      window.decorView.windowInsetsController?.setSystemBarsAppearance(if (light) bars else 0, bars)
    } else {
      @Suppress("DEPRECATION")
      var flags = View.SYSTEM_UI_FLAG_LAYOUT_STABLE or View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN or View.SYSTEM_UI_FLAG_LAYOUT_HIDE_NAVIGATION
      @Suppress("DEPRECATION")
      if (light) flags = flags or View.SYSTEM_UI_FLAG_LIGHT_STATUS_BAR
      @Suppress("DEPRECATION")
      if (light && Build.VERSION.SDK_INT >= 26) flags = flags or View.SYSTEM_UI_FLAG_LIGHT_NAVIGATION_BAR
      @Suppress("DEPRECATION")
      window.decorView.systemUiVisibility = flags
    }
  }

  /** The app decides first (a stack to pop); it calls [defaultBack] when it has nothing to go back to. */
  @Deprecated("Activity API")
  override fun onBackPressed() {
    val app = OrbitAppModule.current
    if (app == null) defaultBack() else app.emit("back", null)
  }

  /** Back as Android does it: the task goes to the background (Android 12+) or the activity ends. */
  fun defaultBack() {
    @Suppress("DEPRECATION")
    super.onBackPressed()
  }

  @Deprecated("Activity API")
  override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
    if (!OrbitModules.onActivityResult(requestCode, resultCode, data)) {
      @Suppress("DEPRECATION")
      super.onActivityResult(requestCode, resultCode, data)
    }
  }

  override fun onRequestPermissionsResult(requestCode: Int, permissions: Array<out String>, grantResults: IntArray) {
    if (!OrbitModules.onRequestPermissionsResult(requestCode, permissions, grantResults)) {
      super.onRequestPermissionsResult(requestCode, permissions, grantResults)
    }
  }
}
