package com.c9up.orbit.modules

import org.json.JSONArray
import org.json.JSONObject
import org.json.JSONTokener

/**
 * Values between JS and the modules: JSON text across JNI, plain Kotlin
 * values on this side. JS's `JSON.stringify` / `JSON.parse` do the other side,
 * so neither side walks the other's objects one JNI call at a time.
 */
object OrbitJson {
  /** A JSON array of arguments, as plain values: Map, List, String, Boolean, Number or null. */
  fun decodeList(text: String): List<Any?> {
    val array = JSONArray(text)
    return List(array.length()) { plain(array.opt(it)) }
  }

  /** One JSON value, as a plain value. */
  fun decode(text: String): Any? = plain(JSONTokener(text).nextValue())

  private fun plain(value: Any?): Any? =
    when (value) {
      null, JSONObject.NULL -> null
      is JSONObject -> {
        val out = LinkedHashMap<String, Any?>()
        for (key in value.keys()) out[key] = plain(value.opt(key))
        out
      }
      is JSONArray -> List(value.length()) { plain(value.opt(it)) }
      // Android's org.json reads numbers as Integer, Long or Double; others
      // (the JVM's, in tests) may read BigDecimal: JS has doubles only.
      is java.math.BigDecimal -> value.toDouble()
      is java.math.BigInteger -> value.toDouble()
      else -> value
    }

  /**
   * `value` as JSON: null and Unit, Boolean, Number (NaN and infinities are
   * null, as in JS), CharSequence, Map (keys as strings), Iterable, arrays,
   * [OrbitMap], [OrbitArray], enums by name. Anything else is refused, so a
   * module cannot hand JS an object it would only see as `toString()`.
   */
  fun encode(value: Any?): String = StringBuilder().also { write(it, value) }.toString()

  private fun write(out: StringBuilder, value: Any?) {
    when (value) {
      null, Unit -> out.append("null")
      is Boolean -> out.append(value)
      is Double -> number(out, value)
      is Float -> number(out, value.toDouble())
      is Number -> out.append(value.toString())
      is CharSequence -> out.append(JSONObject.quote(value.toString()))
      is Char -> out.append(JSONObject.quote(value.toString()))
      is Enum<*> -> out.append(JSONObject.quote(value.name))
      is OrbitMap -> write(out, value.toHashMap())
      is OrbitArray -> write(out, value.toArrayList())
      is Map<*, *> -> {
        out.append('{')
        var first = true
        for ((key, item) in value) {
          if (!first) out.append(',')
          first = false
          out.append(JSONObject.quote(key.toString())).append(':')
          write(out, item)
        }
        out.append('}')
      }
      is Iterable<*> -> items(out, value.iterator())
      is Array<*> -> items(out, value.iterator())
      is IntArray -> items(out, value.iterator())
      is DoubleArray -> items(out, value.iterator())
      is FloatArray -> items(out, value.iterator())
      is LongArray -> items(out, value.iterator())
      is BooleanArray -> items(out, value.iterator())
      is ByteArray -> items(out, value.iterator())
      else -> throw IllegalArgumentException("${value.javaClass.name} is not a value JS can take")
    }
  }

  private fun number(out: StringBuilder, value: Double) {
    if (value.isNaN() || value.isInfinite()) {
      out.append("null")
    } else if (value == Math.rint(value) && Math.abs(value) < 1e15) {
      out.append(value.toLong())
    } else {
      out.append(value.toString())
    }
  }

  private fun items(out: StringBuilder, items: Iterator<*>) {
    out.append('[')
    var first = true
    for (item in items) {
      if (!first) out.append(',')
      first = false
      write(out, item)
    }
    out.append(']')
  }
}
