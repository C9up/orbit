package com.c9up.orbit

import org.junit.Assert.assertEquals
import org.junit.Test

class ShadowTest {
  @Test
  fun `a blur or spread from data stays within what a view can show`() {
    val huge = Shadow(0f, 0f, 40000f * 2.75f, 1e9f, 0x80000000.toInt())
    assertEquals(Shadow.MAX_PX, huge.blur)
    assertEquals(Shadow.MAX_PX, huge.spread)
    assertEquals(-Shadow.MAX_PX, Shadow(0f, 0f, -5f, -1e9f, 0).spread)
    assertEquals(0f, Shadow(0f, 0f, -5f, 0f, 0).blur)
  }

  @Test
  fun `a number that is not finite reads as zero`() {
    val shadow = Shadow(Float.NaN, Float.NEGATIVE_INFINITY, Float.POSITIVE_INFINITY, Float.NaN, 0)
    assertEquals(listOf(0f, 0f, 0f, 0f), listOf(shadow.dx, shadow.dy, shadow.blur, shadow.spread))
  }

  @Test
  fun `an ordinary shadow is kept as it is`() {
    val shadow = Shadow(2f, 4f, 12f, -1f, 0x33000000)
    assertEquals(listOf(2f, 4f, 12f, -1f), listOf(shadow.dx, shadow.dy, shadow.blur, shadow.spread))
  }
}
