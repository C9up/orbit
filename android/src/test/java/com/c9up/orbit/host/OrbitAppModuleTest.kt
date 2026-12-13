package com.c9up.orbit.host

import android.os.BadParcelableException
import org.junit.Assert.assertEquals
import org.junit.Test

class OrbitAppModuleTest {
  @Test
  fun `an extra that does not unparcel is left out, the others kept`() {
    val values = mapOf("b" to "two", "bad" to null, "a" to "one", "number" to null)
    val extras = OrbitAppModule.stringsOf({ values.keys }) { key ->
      if (key == "bad") throw BadParcelableException("ClassNotFoundException when unmarshalling: com.evil.Payload")
      values[key]
    }
    assertEquals(mapOf("a" to "one", "b" to "two"), extras)
    assertEquals(listOf("a", "b"), extras.keys.toList())
  }

  @Test
  fun `a bundle that cannot be opened gives no extras`() {
    val extras = OrbitAppModule.stringsOf({ throw BadParcelableException("Parcelable encountered IOException") }) { "never" }
    assertEquals(emptyMap<String, String>(), extras)
  }
}
