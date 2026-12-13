// JNI from orbit's C++, on any thread, without fbjni.
//
// string(), bytes() and takeException() need nothing but a JNIEnv, so they
// live here, inline: a host compiler tests them on a stand-in JNIEnv
// (android/src/test/cpp/orbit_jni_test.cpp).
//
// The JS thread never returns to Java, so an exception left pending there
// stays into its next JNI call: an abort under CheckJNI. Past a failed call,
// these make no JNI call but the few JNI allows with an exception pending
// (ExceptionCheck, ExceptionClear, DeleteLocalRef, ReleaseStringChars).

#pragma once

#include <jni.h>

#include <cstddef>
#include <cstdint>
#include <string>

namespace orbit::jni {

/** Kept by OrbitHost.nativeInit. */
void setVm(JavaVM* vm);

/** This thread's JNIEnv, attaching it if it is not a Java thread. */
JNIEnv* env();

/**
 * A Java string as standard UTF-8 (null as empty). When Java cannot give
 * its characters (out of memory), empty, with that exception pending.
 */
inline std::string string(JNIEnv* env, jstring s) {
  if (s == nullptr) {
    return {};
  }
  // Java's own "modified UTF-8" (GetStringUTFChars) splits a character
  // outside the BMP (an emoji) into two surrogates: read UTF-16 instead.
  jsize length = env->GetStringLength(s);
  const jchar* units = env->GetStringChars(s, nullptr);
  if (units == nullptr) {
    return {};
  }
  std::string out;
  out.reserve(static_cast<size_t>(length));
  for (jsize i = 0; i < length; i++) {
    uint32_t c = units[i];
    if (c >= 0xD800 && c <= 0xDBFF && i + 1 < length && units[i + 1] >= 0xDC00 && units[i + 1] <= 0xDFFF) {
      c = 0x10000 + ((c - 0xD800) << 10) + (units[i + 1] - 0xDC00);
      i++;
    } else if (c >= 0xD800 && c <= 0xDFFF) {
      c = 0xFFFD;
    }
    if (c < 0x80) {
      out.push_back(static_cast<char>(c));
    } else if (c < 0x800) {
      out.push_back(static_cast<char>(0xC0 | (c >> 6)));
      out.push_back(static_cast<char>(0x80 | (c & 0x3F)));
    } else if (c < 0x10000) {
      out.push_back(static_cast<char>(0xE0 | (c >> 12)));
      out.push_back(static_cast<char>(0x80 | ((c >> 6) & 0x3F)));
      out.push_back(static_cast<char>(0x80 | (c & 0x3F)));
    } else {
      out.push_back(static_cast<char>(0xF0 | (c >> 18)));
      out.push_back(static_cast<char>(0x80 | ((c >> 12) & 0x3F)));
      out.push_back(static_cast<char>(0x80 | ((c >> 6) & 0x3F)));
      out.push_back(static_cast<char>(0x80 | (c & 0x3F)));
    }
  }
  env->ReleaseStringChars(s, units);
  return out;
}

/** A Java string from standard UTF-8 (an invalid byte becomes U+FFFD). */
jstring make(JNIEnv* env, const std::string& utf8);

/**
 * A new byte[] holding `len` bytes of `data` (a local reference), or null
 * with the exception pending when Java could not make or fill it: the
 * caller makes no other call before takeException().
 */
inline jbyteArray bytes(JNIEnv* env, const void* data, size_t len) {
  jbyteArray array = env->NewByteArray(static_cast<jsize>(len));
  if (array == nullptr) {
    return nullptr;
  }
  if (len > 0) {
    env->SetByteArrayRegion(array, 0, static_cast<jsize>(len), static_cast<const jbyte*>(data));
    if (env->ExceptionCheck()) {
      env->DeleteLocalRef(array);
      return nullptr;
    }
  }
  return array;
}

/**
 * Clear the pending Java exception, if any, and return its text
 * (`Throwable.toString()`), else an empty string. When that text cannot be
 * had (out of memory, a toString() that throws), a generic one: no
 * exception is left pending either way, nor a local reference.
 */
inline std::string takeException(JNIEnv* env) {
  jthrowable error = env->ExceptionOccurred();
  if (error == nullptr) {
    return {};
  }
  env->ExceptionClear();
  const std::string generic = "a Java exception";
  std::string out;
  jclass object = env->FindClass("java/lang/Object");
  jmethodID toString = object == nullptr ? nullptr : env->GetMethodID(object, "toString", "()Ljava/lang/String;");
  if (toString != nullptr) {
    auto text = static_cast<jstring>(env->CallObjectMethod(error, toString));
    if (!env->ExceptionCheck()) {
      out = string(env, text);
    }
    if (text != nullptr) {
      env->DeleteLocalRef(text);
    }
  }
  if (env->ExceptionCheck() || out.empty()) {
    env->ExceptionClear();
    out = generic;
  }
  if (object != nullptr) {
    env->DeleteLocalRef(object);
  }
  env->DeleteLocalRef(error);
  return out;
}

} // namespace orbit::jni
