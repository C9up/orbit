package com.c9up.orbit

import org.junit.Assert.assertEquals
import org.junit.Test

/** The faces a weight draws with, as CSS matches them (css-fonts-4, "Matching font styles"). */
class FontPickTest {
  private fun face(low: Int, high: Int = low, italic: Boolean = false, file: String = "$low") =
    OrbitFonts.Face("Atkinson", low, high, italic, file)

  private fun files(own: List<OrbitFonts.Face>, weight: Int, italic: Boolean = false) =
    OrbitFonts.pick(own, weight, italic).map { it.file }

  @Test
  fun `takes the file of the weight`() {
    val own = listOf(face(400), face(700), face(800))
    assertEquals(listOf("400"), files(own, 400))
    assertEquals(listOf("700"), files(own, 700))
    assertEquals(listOf("800"), files(own, 800))
  }

  @Test
  fun `looks on the side CSS does for a weight with no file`() {
    assertEquals(listOf("800"), files(listOf(face(400), face(800)), 600))
    assertEquals(listOf("900"), files(listOf(face(500), face(900)), 600))
    assertEquals(listOf("100"), files(listOf(face(100), face(400)), 300))
    assertEquals(listOf("500"), files(listOf(face(300), face(500)), 400))
    assertEquals(listOf("300"), files(listOf(face(300), face(600)), 500))
    // Nothing on that side: the other one.
    assertEquals(listOf("400"), files(listOf(face(300), face(400)), 900))
    assertEquals(listOf("600"), files(listOf(face(600), face(700)), 200))
  }

  @Test
  fun `keeps every subset of a variable family, and the style asked`() {
    val own = listOf(face(200, 800, file = "latin"), face(200, 800, file = "ext"), face(200, 800, true, "italic"))
    assertEquals(listOf("latin", "ext"), files(own, 600))
    assertEquals(listOf("latin", "ext"), files(own, 900))
    assertEquals(listOf("italic"), files(own, 400, italic = true))
  }
}
