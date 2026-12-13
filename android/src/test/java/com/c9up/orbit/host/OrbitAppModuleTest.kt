package com.c9up.orbit.host

import org.junit.Assert.assertEquals
import org.junit.Test
import java.io.ByteArrayOutputStream
import java.nio.ByteBuffer
import java.nio.ByteOrder

/**
 * The launcher's extras are read from the bundle's parcel (bug 033). These
 * bundles are laid out as android.os.Parcel writes them; what Android
 * itself does with the bundle before [OrbitAppModule.stringsOf] runs is
 * only seen on a phone.
 */
class OrbitAppModuleTest {
  /** A parcel's bytes, little endian as on a phone. */
  private class Writer {
    private val bytes = ByteArrayOutputStream()
    val position: Int get() = bytes.size()

    fun int(value: Int) {
      bytes.write(ByteBuffer.allocate(4).order(ByteOrder.LITTLE_ENDIAN).putInt(value).array())
    }

    fun string(value: String) {
      int(value.length)
      for (c in value) {
        bytes.write(c.code and 0xff)
        bytes.write(c.code shr 8)
      }
      bytes.write(0)
      bytes.write(0)
      while (bytes.size() % 4 != 0) bytes.write(0)
    }

    fun raw(data: ByteArray) {
      bytes.write(data)
    }

    fun toByteArray(): ByteArray = bytes.toByteArray()
  }

  /** Reads `data` as a parcel, and fails the test if it reads a byte of `forbidden`. */
  private class Reader(private val data: ByteArray, private val forbidden: IntRange = IntRange.EMPTY) :
    OrbitAppModule.Companion.ParcelReader {
    override var position = 0
    override val size: Int get() = data.size

    private fun take(n: Int): ByteBuffer {
      val range = position until position + n
      check(range.none { it in forbidden }) { "read a byte of an object's payload at $position" }
      val buffer = ByteBuffer.wrap(data, position, n).order(ByteOrder.LITTLE_ENDIAN)
      position += n
      return buffer
    }

    override fun readInt(): Int = if (position + 4 > data.size) 0 else take(4).int

    override fun readString(): String? {
      val length = readInt()
      if (length < 0 || position + length * 2 + 2 > data.size) return null
      val buffer = take(length * 2 + 2)
      val out = StringBuilder()
      repeat(length) { out.append(buffer.char) }
      while (position % 4 != 0) position++
      return out.toString()
    }
  }

  /** A bundle as Bundle.writeToParcel writes it, its entries written by `entries`. */
  private fun bundle(count: Int, entries: Writer.() -> Unit): Pair<ByteArray, Int> {
    val body = Writer().apply {
      int(count)
      entries()
    }
    val out = Writer().apply {
      int(body.position)
      int(0x4C444E42)
    }
    val offset = out.position
    out.raw(body.toByteArray())
    return out.toByteArray() to offset
  }

  // A Parcelable of another app: its class name, then its fields.
  private val payload = Writer().apply {
    string("com.evil.Gadget")
    int(7)
    string("whatever its constructor reads")
  }.toByteArray()

  @Test
  fun `before Android 13 an object stops the walk without being read`() {
    var start = 0
    val (data, offset) = bundle(5) {
      string("a"); int(0); string("one")
      string("n"); int(1); int(42)
      string("t"); int(6); int(1); int(2)
      string("evil"); int(4); start = position; raw(payload)
      string("b"); int(0); string("two")
    }
    val forbidden = offset + start until offset + start + payload.size
    val extras = OrbitAppModule.stringsOf(Reader(data, forbidden), lengthPrefixed = false)
    assertEquals(mapOf("a" to "one"), extras)
  }

  @Test
  fun `since Android 13 an object is stepped over by its length, the strings after it kept`() {
    var start = 0
    val (data, offset) = bundle(4) {
      string("b"); int(0); string("two")
      string("evil"); int(4); int(payload.size); start = position; raw(payload)
      string("bytes"); int(21); int(payload.size); raw(payload)
      string("a"); int(0); string("one")
    }
    val forbidden = offset + start until offset + start + payload.size
    val extras = OrbitAppModule.stringsOf(Reader(data, forbidden), lengthPrefixed = true)
    assertEquals(mapOf("a" to "one", "b" to "two"), extras)
    assertEquals(listOf("a", "b"), extras.keys.toList())
  }

  @Test
  fun `a length that runs past the bundle stops the walk`() {
    val (data, _) = bundle(2) {
      string("a"); int(0); string("one")
      string("evil"); int(4); int(1 shl 30)
    }
    assertEquals(mapOf("a" to "one"), OrbitAppModule.stringsOf(Reader(data), lengthPrefixed = true))
  }

  @Test
  fun `what is not a bundle gives no extras`() {
    val (data, _) = bundle(1) { string("a"); int(0); string("one") }
    val wrongMagic = data.copyOf().also { it[4] = 0 }
    assertEquals(emptyMap<String, String>(), OrbitAppModule.stringsOf(Reader(wrongMagic), lengthPrefixed = true))
    val truncated = data.copyOf(data.size - 4)
    assertEquals(emptyMap<String, String>(), OrbitAppModule.stringsOf(Reader(truncated), lengthPrefixed = true))
  }
}
