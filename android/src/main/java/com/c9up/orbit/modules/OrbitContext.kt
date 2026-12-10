package com.c9up.orbit.modules

import android.app.Activity
import android.content.Context
import android.content.Intent
import android.os.Handler
import android.os.Looper

/** What the host's activity does, as a module may follow it. Called on the UI thread. */
interface OrbitLifecycleListener {
  /** The app's activity came to the front. */
  fun onHostResume() {}

  /** It left the front (another app, the home screen, the screen off). */
  fun onHostPause() {}

  /** It was destroyed (back out of the app, or recreated). */
  fun onHostDestroy() {}
}

/**
 * What a module gets of the app: its context, its activity while there is
 * one, the activity's lifecycle, and the results of the activities and
 * permission requests it starts. One for all modules.
 */
class OrbitContext internal constructor(val applicationContext: Context) {
  private val main = Handler(Looper.getMainLooper())

  /** The app's activity, or null while there is none (the app started without one, or it was destroyed). */
  val currentActivity: Activity?
    get() = OrbitModules.activity

  /** Run `block` on the UI thread: now if this is it, else at its next turn. */
  fun runOnUiThread(block: () -> Unit) {
    if (Looper.myLooper() == Looper.getMainLooper()) block() else main.post(block)
  }

  fun addLifecycleListener(listener: OrbitLifecycleListener) = OrbitModules.addLifecycleListener(listener)

  fun removeLifecycleListener(listener: OrbitLifecycleListener) = OrbitModules.removeLifecycleListener(listener)

  /**
   * Start `intent` from the app's activity and hear its result on the UI
   * thread. False when there is no activity to start it from. The activity
   * must hand its results to [OrbitModules.onActivityResult] (the activity
   * `ream android:*` generates does).
   */
  fun startActivityForResult(intent: Intent, onResult: (resultCode: Int, data: Intent?) -> Unit): Boolean =
    OrbitModules.startForResult(intent, onResult)

  /**
   * Ask for `permissions` from the app's activity and hear the answer on the
   * UI thread, one grant result per permission (PackageManager.PERMISSION_*).
   * False when there is no activity to ask from. The activity must hand the
   * answers to [OrbitModules.onRequestPermissionsResult].
   */
  fun requestPermissions(permissions: Array<String>, onResult: (grants: IntArray) -> Unit): Boolean =
    OrbitModules.requestPermissions(permissions, onResult)
}

/** A failure a synchronous [OrbitMethod] throws for JS: an `Error` with this `code`. */
class OrbitException(val code: String, message: String) : RuntimeException(message)
