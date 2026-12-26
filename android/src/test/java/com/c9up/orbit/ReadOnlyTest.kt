package com.c9up.orbit

import android.text.Spanned
import java.lang.reflect.Proxy
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class ReadOnlyTest {
  private fun held(text: String): Spanned =
    Proxy.newProxyInstance(javaClass.classLoader, arrayOf(Spanned::class.java)) { _, method, args ->
      when (method.name) {
        "subSequence" -> text.substring(args[0] as Int, args[1] as Int)
        else -> throw UnsupportedOperationException(method.name)
      }
    } as Spanned

  @Test
  fun `keeps what an edit by the user would replace, and lets the app write`() {
    var muted = false
    val filter = ReadOnly { muted }
    assertEquals("ell", filter.filter("a", 0, 1, held("hello"), 1, 4))
    assertEquals("", filter.filter("a", 0, 1, held("hello"), 5, 5))
    muted = true
    assertNull(filter.filter("a", 0, 1, held("hello"), 1, 4))
  }
}
