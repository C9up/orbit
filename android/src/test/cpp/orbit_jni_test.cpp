// orbit_jni.h on a stand-in JNIEnv (bug 036): what Java does when it fails
// part way (out of memory, a toString() that throws) is chosen by the test,
// and every call made with an exception pending, other than the few JNI
// allows, is a failure, as CheckJNI aborts on it. Run with `npm run test:cpp`.

#include "../../main/cpp/orbit_jni.h"

#include <cstdarg>
#include <cstdio>
#include <set>
#include <string>
#include <utility>

namespace {

int failures = 0;

void expect(bool value, const char* what) {
  if (!value) {
    std::fprintf(stderr, "FAIL %s\n", what);
    failures++;
  }
}

// What the stand-in Java does, and what it saw.
struct Java {
  // Failures to inject.
  bool findClassFails = false;
  bool toStringThrows = false;
  bool toStringNull = false;
  bool charsFail = false;
  bool regionFails = false;
  std::u16string text = u"java.lang.IllegalStateException: boom \U0001F600";
  // State.
  jthrowable pending = nullptr;
  std::set<jobject> live;
  int callsWhilePending = 0;
};

Java java;
char objects[256];
jthrowable thrown() { return reinterpret_cast<jthrowable>(&objects[0]); }
jthrowable outOfMemory() { return reinterpret_cast<jthrowable>(&objects[1]); }
int nextLocal = 2;

jobject local() {
  jobject ref = reinterpret_cast<jobject>(&objects[nextLocal++]);
  java.live.insert(ref);
  return ref;
}

// Any call but those JNI allows with an exception pending.
void call() {
  if (java.pending != nullptr) java.callsWhilePending++;
}

jthrowable JNICALL ExceptionOccurred(JNIEnv*) {
  return java.pending == nullptr ? nullptr : static_cast<jthrowable>(local());
}
void JNICALL ExceptionClear(JNIEnv*) { java.pending = nullptr; }
jboolean JNICALL ExceptionCheck(JNIEnv*) { return java.pending != nullptr ? JNI_TRUE : JNI_FALSE; }
void JNICALL DeleteLocalRef(JNIEnv*, jobject ref) {
  if (java.live.erase(ref) == 0) {
    std::fprintf(stderr, "FAIL deleted a reference that is not live\n");
    failures++;
  }
}

jclass JNICALL FindClass(JNIEnv*, const char*) {
  call();
  if (java.findClassFails) {
    java.pending = outOfMemory();
    return nullptr;
  }
  return static_cast<jclass>(local());
}

jmethodID JNICALL GetMethodID(JNIEnv*, jclass, const char*, const char*) {
  call();
  static char method;
  return reinterpret_cast<jmethodID>(&method);
}

jobject JNICALL CallObjectMethodV(JNIEnv*, jobject, jmethodID, va_list) {
  call();
  if (java.toStringThrows) {
    java.pending = thrown();
    return nullptr;
  }
  return java.toStringNull ? nullptr : local();
}

jsize JNICALL GetStringLength(JNIEnv*, jstring) {
  call();
  return static_cast<jsize>(java.text.size());
}

const jchar* JNICALL GetStringChars(JNIEnv*, jstring, jboolean*) {
  call();
  if (java.charsFail) {
    java.pending = outOfMemory();
    return nullptr;
  }
  return reinterpret_cast<const jchar*>(java.text.data());
}
void JNICALL ReleaseStringChars(JNIEnv*, jstring, const jchar*) {}

jbyteArray JNICALL NewByteArray(JNIEnv*, jsize) {
  call();
  return static_cast<jbyteArray>(local());
}

void JNICALL SetByteArrayRegion(JNIEnv*, jbyteArray, jsize, jsize, const jbyte*) {
  call();
  if (java.regionFails) java.pending = outOfMemory();
}

JNIEnv* fresh(const Java& setup) {
  static JNINativeInterface_ table{};
  table.ExceptionOccurred = ExceptionOccurred;
  table.ExceptionClear = ExceptionClear;
  table.ExceptionCheck = ExceptionCheck;
  table.DeleteLocalRef = DeleteLocalRef;
  table.FindClass = FindClass;
  table.GetMethodID = GetMethodID;
  table.CallObjectMethodV = CallObjectMethodV;
  table.GetStringLength = GetStringLength;
  table.GetStringChars = GetStringChars;
  table.ReleaseStringChars = ReleaseStringChars;
  table.NewByteArray = NewByteArray;
  table.SetByteArrayRegion = SetByteArrayRegion;
  static JNIEnv env;
  env.functions = &table;
  java = setup;
  return &env;
}

// An exception thrown by a call into Java, taken back as text.
std::string taken(Java setup) {
  JNIEnv* env = fresh(setup);
  java.pending = thrown();
  return orbit::jni::takeException(env);
}

void clean(const char* what) {
  if (java.pending != nullptr) {
    std::fprintf(stderr, "FAIL %s: an exception is left pending\n", what);
    failures++;
  }
  if (!java.live.empty()) {
    std::fprintf(stderr, "FAIL %s: %zu local references left\n", what, java.live.size());
    failures++;
  }
  if (java.callsWhilePending != 0) {
    std::fprintf(stderr, "FAIL %s: %d calls with an exception pending\n", what, java.callsWhilePending);
    failures++;
  }
}

} // namespace

int main() {
  expect(taken({}) == "java.lang.IllegalStateException: boom \xF0\x9F\x98\x80", "the exception's text is kept");
  clean("an exception's text");

  Java throws;
  throws.toStringThrows = true;
  expect(taken(throws) == "a Java exception", "a toString() that throws gives the generic text");
  clean("a toString() that throws");

  Java noChars;
  noChars.charsFail = true;
  expect(taken(noChars) == "a Java exception", "no memory for the text gives the generic text");
  clean("no memory for the text");

  Java noClass;
  noClass.findClassFails = true;
  expect(taken(noClass) == "a Java exception", "no Object class gives the generic text");
  clean("no Object class");

  Java noText;
  noText.toStringNull = true;
  expect(taken(noText) == "a Java exception", "a null toString() gives the generic text");
  clean("a null toString()");

  expect(orbit::jni::takeException(fresh({})).empty(), "nothing pending gives no text");
  clean("nothing pending");

  // string() alone: no memory for the characters leaves that exception to
  // its caller, and reads nothing.
  {
    JNIEnv* env = fresh(noChars);
    jstring s = static_cast<jstring>(local());
    expect(orbit::jni::string(env, s).empty(), "no memory for a string gives an empty one");
    expect(java.pending == outOfMemory(), "no memory for a string leaves its exception pending");
    java.pending = nullptr;
    env->DeleteLocalRef(s);
    clean("a string without memory");
  }

  // A byte[] that cannot be filled: no array back, none left behind, and
  // nothing called before the caller takes the exception.
  {
    Java region;
    region.regionFails = true;
    JNIEnv* env = fresh(region);
    const uint8_t data[4] = {1, 2, 3, 4};
    expect(orbit::jni::bytes(env, data, sizeof data) == nullptr, "a byte[] not filled is not handed back");
    expect(java.pending == outOfMemory(), "a byte[] not filled leaves its exception pending");
    expect(!orbit::jni::takeException(env).empty(), "the copy's exception is taken");
    clean("a byte[] not filled");
  }
  {
    JNIEnv* env = fresh({});
    const uint8_t data[4] = {1, 2, 3, 4};
    jbyteArray array = orbit::jni::bytes(env, data, sizeof data);
    expect(array != nullptr, "a byte[] filled is handed back");
    env->DeleteLocalRef(array);
    clean("a byte[] filled");
  }

  if (failures == 0) std::puts("orbit_jni: all passed");
  return failures == 0 ? 0 : 1;
}
