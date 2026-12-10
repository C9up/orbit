package com.c9up.orbit.modules

import org.junit.Assert.assertEquals
import org.junit.Test

class OrbitJsonTest {
  enum class Kind { Photo }

  @Test
  fun encodesKotlinValuesAsJsWouldReadThem() {
    assertEquals("null", OrbitJson.encode(Unit))
    assertEquals("3", OrbitJson.encode(3.0))
    assertEquals("0.5", OrbitJson.encode(0.5f))
    assertEquals("null", OrbitJson.encode(Double.NaN))
    assertEquals("null", OrbitJson.encode(Double.POSITIVE_INFINITY))
    assertEquals("\"Photo\"", OrbitJson.encode(Kind.Photo))
    assertEquals("[1,2]", OrbitJson.encode(intArrayOf(1, 2)))
    assertEquals("""{"a":[true,"x\"y"],"b":null}""", OrbitJson.encode(mapOf("a" to listOf(true, "x\"y"), "b" to null)))
  }

  @Test(expected = IllegalArgumentException::class)
  fun refusesAnObjectJsWouldOnlySeeAsText() {
    OrbitJson.encode(Any())
  }

  @Test
  fun decodesJsArgumentsAsPlainValues() {
    val decoded = OrbitJson.decodeList("""[1, 2.5, "s", null, {"k": [false]}]""")
    assertEquals(listOf(1, 2.5, "s", null, mapOf("k" to listOf(false))), decoded)
  }
}
