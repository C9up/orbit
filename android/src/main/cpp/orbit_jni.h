// JNI from orbit's C++, on any thread, without fbjni.
#pragma once

#include <jni.h>

#include <string>

namespace orbit::jni {

/** Kept by OrbitHost.nativeInit. */
void setVm(JavaVM* vm);

/** This thread's JNIEnv, attaching it if it is not a Java thread. */
JNIEnv* env();

/** A Java string as standard UTF-8 (null as empty). */
std::string string(JNIEnv* env, jstring s);

/** A Java string from standard UTF-8 (an invalid byte becomes U+FFFD). */
jstring make(JNIEnv* env, const std::string& utf8);

/**
 * Clear the pending Java exception, if any, and return its text
 * (`Throwable.toString()`), else an empty string.
 */
std::string takeException(JNIEnv* env);

} // namespace orbit::jni
