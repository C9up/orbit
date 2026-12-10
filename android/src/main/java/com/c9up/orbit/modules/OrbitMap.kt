package com.c9up.orbit.modules

/**
 * An object JS passed: read by key, as React Native's ReadableMap was. A
 * number is a `Double` on the JS side; `getInt` truncates it.
 */
class OrbitMap(private val values: Map<String, Any?>) {
  fun hasKey(key: String): Boolean = values.containsKey(key)

  fun isNull(key: String): Boolean = values[key] == null

  fun getString(key: String): String? = values[key] as? String

  fun getDouble(key: String): Double = number(key).toDouble()

  fun getInt(key: String): Int = number(key).toInt()

  fun getBoolean(key: String): Boolean =
    values[key] as? Boolean ?: throw IllegalArgumentException("$key is not a boolean")

  @Suppress("UNCHECKED_CAST")
  fun getMap(key: String): OrbitMap? = (values[key] as? Map<String, Any?>)?.let(::OrbitMap)

  fun getArray(key: String): OrbitArray? = (values[key] as? List<*>)?.let(::OrbitArray)

  fun keys(): Set<String> = values.keys

  fun toHashMap(): HashMap<String, Any?> = HashMap(values)

  private fun number(key: String): Number =
    values[key] as? Number ?: throw IllegalArgumentException("$key is not a number")
}

/** An array JS passed, read by index. */
class OrbitArray(private val values: List<Any?>) {
  fun size(): Int = values.size

  fun isNull(index: Int): Boolean = values[index] == null

  fun getString(index: Int): String? = values[index] as? String

  fun getDouble(index: Int): Double = number(index).toDouble()

  fun getInt(index: Int): Int = number(index).toInt()

  fun getBoolean(index: Int): Boolean =
    values[index] as? Boolean ?: throw IllegalArgumentException("[$index] is not a boolean")

  @Suppress("UNCHECKED_CAST")
  fun getMap(index: Int): OrbitMap? = (values[index] as? Map<String, Any?>)?.let(::OrbitMap)

  fun toArrayList(): ArrayList<Any?> = ArrayList(values)

  private fun number(index: Int): Number =
    values[index] as? Number ?: throw IllegalArgumentException("[$index] is not a number")
}
