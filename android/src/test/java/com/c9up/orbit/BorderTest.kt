package com.c9up.orbit

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class BorderTest {
  @Test
  fun `each inner corner loses the width of the two sides it meets`() {
    // Top left, top right, bottom right, bottom left: x then y.
    assertArrayEquals(
      floatArrayOf(6f, 9f, 8f, 9f, 8f, 7f, 6f, 7f),
      innerCorners(10f, OrbitSides(1f, 2f, 3f, 4f)), 0f,
    )
  }

  @Test
  fun `a side wider than the radius leaves a square corner`() {
    assertArrayEquals(
      floatArrayOf(4f, 0f, 4f, 0f, 4f, 4f, 4f, 4f),
      innerCorners(4f, OrbitSides(6f, 0f, 0f, 0f)), 0f,
    )
  }

  @Test
  fun `one side is neither uniform nor none`() {
    val top = OrbitSides(1f, 0f, 0f, 0f)
    assertFalse(top.uniform)
    assertFalse(top.none)
    assertTrue(OrbitSides(2f, 2f, 2f, 2f).uniform)
    assertTrue(OrbitSides(0f, 0f, 0f, 0f).none)
  }
}
