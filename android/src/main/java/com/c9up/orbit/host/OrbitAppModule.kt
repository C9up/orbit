package com.c9up.orbit.host

import android.content.Intent
import android.content.res.Configuration
import android.os.Build
import android.os.Bundle
import android.os.Parcel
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
      val extras = try {
        intent?.extras?.let(::stringExtras)
      } catch (_: RuntimeException) {
        null
      }
      return mapOf("id" to id, "url" to intent?.dataString, "extras" to extras.orEmpty())
    }

    /**
     * The string values of a bundle another app may have filled, read from
     * its parcel without unparcelling it: the launcher is exported, so any
     * app can send it extras of any class this one has, and Android
     * unparcels a whole bundle (before Android 13: `keySet()` already does)
     * or a value (since: `getString()` does) by building every object in it.
     * `getExtras()` copies the bundle still parcelled, and `writeToParcel`
     * writes those bytes back as they came (bug 033).
     */
    private fun stringExtras(bundle: Bundle): Map<String, String> {
      val parcel = Parcel.obtain()
      try {
        bundle.writeToParcel(parcel, 0)
        parcel.setDataPosition(0)
        val reader = object : ParcelReader {
          override var position: Int
            get() = parcel.dataPosition()
            set(value) = parcel.setDataPosition(value)
          override val size: Int get() = parcel.dataSize()
          override fun readInt(): Int = parcel.readInt()
          override fun readString(): String? = parcel.readString()
        }
        return stringsOf(reader, Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU)
      } finally {
        parcel.recycle()
      }
    }

    /** What [stringsOf] reads: an android.os.Parcel, on a phone. */
    internal interface ParcelReader {
      var position: Int
      val size: Int
      fun readInt(): Int
      fun readString(): String?
    }

    // android.os.Parcel's value types and BaseBundle's magic number.
    private const val BUNDLE_MAGIC = 0x4C444E42
    private const val VAL_NULL = -1
    private const val VAL_STRING = 0
    private val FOUR_BYTES = setOf(1, 5, 7, 9, 20, 29) // int, short, float, boolean, byte, char
    private val EIGHT_BYTES = setOf(6, 8) // long, double
    // Map, Parcelable, List, SparseArray, Parcelable[], Object[], Serializable.
    private val LENGTH_PREFIXED = setOf(2, 4, 11, 12, 16, 17, 21)

    /**
     * The string values of a parcelled bundle (its length, magic, count,
     * then key, type and value of each entry), without building any object:
     * only numbers and strings are read. A value of fixed size is stepped
     * over; since Android 13 (`lengthPrefixed`) a Parcelable, Serializable
     * or container carries its length and is stepped over as well. Any other
     * value has no length to step over, so the strings after it are left
     * out, as is the whole bundle when it is not one.
     */
    internal fun stringsOf(parcel: ParcelReader, lengthPrefixed: Boolean): Map<String, String> {
      val out = sortedMapOf<String, String>()
      val length = parcel.readInt()
      if (length <= 0 || parcel.readInt() != BUNDLE_MAGIC) return out
      val end = parcel.position.toLong() + length
      if (end > parcel.size) return out
      val count = parcel.readInt()
      for (i in 0 until count) {
        if (parcel.position >= end) break
        val key = parcel.readString() ?: break
        when (val type = parcel.readInt()) {
          VAL_NULL -> {}
          VAL_STRING -> parcel.readString()?.let { out[key] = it }
          in FOUR_BYTES -> parcel.position += 4
          in EIGHT_BYTES -> parcel.position += 8
          else -> {
            if (!lengthPrefixed || type !in LENGTH_PREFIXED) break
            val bytes = parcel.readInt()
            if (bytes < 0 || parcel.position.toLong() + bytes > end) break
            parcel.position += bytes
          }
        }
      }
      return out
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
