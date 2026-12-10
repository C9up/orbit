package com.c9up.orbit.modules

/**
 * A method of an [OrbitModule] that JS can call. Its parameters take what JS
 * passes, in order: `String`, `Double`, `Int`, `Long`, `Float`, `Boolean`,
 * [OrbitMap], [OrbitArray], `Map`, `List` or `Any?` (a nullable type takes
 * `null` and `undefined`; an argument JS leaves out is `null`).
 *
 * A method whose last parameter is an [OrbitPromise] gives JS a promise: it
 * runs on the modules' own thread and settles the promise from any thread.
 * Any other method is synchronous: it runs on the JS thread, and what it
 * returns (a value [OrbitJson] can write, or `Unit`) is the call's result.
 */
@Target(AnnotationTarget.FUNCTION)
@Retention(AnnotationRetention.RUNTIME)
annotation class OrbitMethod
