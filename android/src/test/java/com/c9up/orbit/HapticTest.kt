package com.c9up.orbit

import android.view.HapticFeedbackConstants
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class HapticTest {
  @Test
  fun `gives each code its platform feedback`() {
    assertEquals(
      listOf(
        HapticFeedbackConstants.CONTEXT_CLICK,
        HapticFeedbackConstants.VIRTUAL_KEY,
        HapticFeedbackConstants.LONG_PRESS,
        HapticFeedbackConstants.CLOCK_TICK,
        HapticFeedbackConstants.CONFIRM,
        HapticFeedbackConstants.LONG_PRESS,
        HapticFeedbackConstants.REJECT,
      ),
      (1..7).map { OrbitHaptic.constant(it, 33) },
    )
    assertNull(OrbitHaptic.constant(0, 33))
    assertNull(OrbitHaptic.constant(8, 33))
  }

  @Test
  fun `uses only what Android 7 has below Android 11`() {
    for (code in 1..7) assertTrue(OrbitHaptic.constant(code, 29)!! <= HapticFeedbackConstants.CONTEXT_CLICK)
  }
}
