package com.c9up.orbit

import android.view.HapticFeedbackConstants

/**
 * The platform's own haptic feedback for each kind a `haptic` attribute
 * names, by the code src/template.ts sends (HAPTICS). It needs no permission
 * and follows the user's touch feedback setting. The same table as
 * Haptics.kt of `@c9up/orbit-haptics`, which gives one from code.
 */
object OrbitHaptic {
  /** The HapticFeedbackConstants of `code` on Android `sdk`, or null for no such kind. */
  fun constant(code: Int, sdk: Int): Int? =
    when (code) {
      1 -> HapticFeedbackConstants.CONTEXT_CLICK // light
      2 -> HapticFeedbackConstants.VIRTUAL_KEY // medium
      3 -> HapticFeedbackConstants.LONG_PRESS // heavy
      4 -> HapticFeedbackConstants.CLOCK_TICK // selection
      5 -> if (sdk >= 30) HapticFeedbackConstants.CONFIRM else HapticFeedbackConstants.VIRTUAL_KEY // success
      6 -> HapticFeedbackConstants.LONG_PRESS // warning: Android names none
      7 -> if (sdk >= 30) HapticFeedbackConstants.REJECT else HapticFeedbackConstants.LONG_PRESS // error
      else -> null
    }
}
