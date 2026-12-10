package com.c9up.orbit.modules

import java.util.concurrent.atomic.AtomicBoolean

/**
 * The promise JS holds for a call of an [OrbitMethod] that takes one. Settle
 * it once, from any thread: a second settle is ignored. A rejection reaches
 * JS as an `Error` with `code` and `message`.
 */
class OrbitPromise internal constructor(private val call: Long) {
  private val settled = AtomicBoolean(false)

  fun resolve(value: Any?) {
    if (settled.compareAndSet(false, true)) OrbitModules.settle(call, null, OrbitJson.encode(value))
  }

  fun reject(code: String, message: String?, cause: Throwable? = null) {
    if (settled.compareAndSet(false, true)) {
      val text = message ?: cause?.message ?: code
      OrbitModules.settle(call, OrbitJson.encode(mapOf("code" to code, "message" to text)), null)
    }
  }

  fun reject(code: String, cause: Throwable) = reject(code, cause.message, cause)
}
