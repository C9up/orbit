package com.c9up.orbit

import org.junit.Assert.assertArrayEquals
import org.junit.Test

class GradientLineTest {
  private fun line(angle: Float, w: Float, h: Float, cornerX: Int = 0, cornerY: Int = 0) =
    gradientLine(OrbitGradient(angle, cornerX, cornerY, intArrayOf(0, 0), floatArrayOf(0f, 1f)), w, h)

  @Test
  fun `a side runs edge to edge through the centre`() {
    assertArrayEquals(floatArrayOf(50f, 0f, 50f, 40f), line(180f, 100f, 40f), 1e-4f)
    assertArrayEquals(floatArrayOf(0f, 20f, 100f, 20f), line(90f, 100f, 40f), 1e-4f)
    assertArrayEquals(floatArrayOf(50f, 40f, 50f, 0f), line(0f, 100f, 40f), 1e-4f)
  }

  @Test
  fun `an angle is long enough for the corners to take the end colours`() {
    // 45deg in a square: the line is the diagonal's projection, w*sin + h*cos.
    val l = line(45f, 100f, 100f)
    val half = 100f * 0.70710677f
    assertArrayEquals(
      floatArrayOf(50f - half * 0.70710677f, 50f + half * 0.70710677f, 50f + half * 0.70710677f, 50f - half * 0.70710677f),
      l, 1e-3f,
    )
  }

  @Test
  fun `a corner is perpendicular to the other diagonal, as CSS draws it`() {
    // to bottom right in 200 x 100: direction (h, w) = (100, 200), normalised.
    val l = line(0f, 200f, 100f, 1, 1)
    val dx = 100f / 223.6068f
    val dy = 200f / 223.6068f
    val half = (200f * dx + 100f * dy) / 2f
    assertArrayEquals(floatArrayOf(100f - dx * half, 50f - dy * half, 100f + dx * half, 50f + dy * half), l, 1e-3f)
    // The top right and bottom left corners lie on the 50% line.
    val mx = 100f; val my = 50f
    val toTopRight = (200f - mx) * dx + (0f - my) * dy
    org.junit.Assert.assertEquals(0f, toTopRight, 1e-3f)
  }
}
