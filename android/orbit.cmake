# Link orbit into a React Native app's native library (`appmodules`).
# orbit's own Hermes host compiles orbit_jsi.cpp and orbit_modules.cpp
# without NativeOrbit.cpp (the TurboModule).
#
#   include(${ORBIT_DIR}/android/orbit.cmake)      # in the app's jni/CMakeLists.txt
#   orbit_link(${CMAKE_PROJECT_NAME})
#
# and register the module in the app's OnLoad.cpp cxxModuleProvider:
#   if (name == NativeOrbit::kModuleName) return std::make_shared<NativeOrbit>(jsInvoker);
#
# The TurboModule spec (specs/NativeOrbit.ts) must be in the app's codegen
# sources so `AppSpecsJSI.h` declares NativeOrbitCxxSpec. The Kotlin sources
# under android/src/main/java belong to the app module. `ream` will do all of
# this for an app once it builds mobile apps.

set(ORBIT_ANDROID_DIR ${CMAKE_CURRENT_LIST_DIR})

# `ream android:*` builds the Rust host into REAM_RUST_DIR/<abi>/; an app wired
# by hand runs scripts/build-android.sh, which writes android/libs/<abi>/.
if(DEFINED REAM_RUST_DIR)
  set(ORBIT_HOST_LIB ${REAM_RUST_DIR}/${ANDROID_ABI}/liborbit_host.a)
else()
  set(ORBIT_HOST_LIB ${ORBIT_ANDROID_DIR}/libs/${ANDROID_ABI}/liborbit_host.a)
endif()

function(orbit_link target)
  target_sources(${target} PRIVATE
    ${ORBIT_ANDROID_DIR}/src/main/cpp/NativeOrbit.cpp
    ${ORBIT_ANDROID_DIR}/src/main/cpp/orbit_jsi.cpp
    ${ORBIT_ANDROID_DIR}/src/main/cpp/orbit_modules.cpp)
  target_include_directories(${target} PUBLIC ${ORBIT_ANDROID_DIR}/src/main/cpp)
  add_library(orbit_host STATIC IMPORTED)
  set_target_properties(orbit_host PROPERTIES
    IMPORTED_LOCATION ${ORBIT_HOST_LIB})
  # android: ATrace sections (orbit_jsi.cpp).
  target_link_libraries(${target} orbit_host android)
endfunction()

# orbit's own Hermes host, without React Native (stories 07-03, 07-04): the JS
# thread, its loop and the primitives `@c9up/orbit/hermes` builds the web APIs
# on, with orbit's module, Hermes (the hermes-android AAR, by prefab) and JSI:
#
#   add_library(app SHARED)                   # loaded by JsHost.start(app, "app")
#   orbit_host_link(app)
#
# The app's Gradle build depends on com.facebook.hermes:hermes-android and
# com.facebook.fbjni:fbjni, with `buildFeatures { prefab true }`.
# libhermesvm.so needs libjsi.so beside it: built here from JSI's single source
# (third_party/jsi, MIT), the version that Hermes release was built against.
function(orbit_host_link target)
  find_package(hermes-engine REQUIRED CONFIG)
  find_package(fbjni REQUIRED CONFIG)
  if(NOT TARGET jsi)
    add_library(jsi SHARED ${ORBIT_ANDROID_DIR}/src/main/cpp/third_party/jsi/jsi/jsi.cpp)
    target_include_directories(jsi PUBLIC ${ORBIT_ANDROID_DIR}/src/main/cpp/third_party/jsi)
    target_compile_options(jsi PRIVATE -O3 -fexceptions -frtti -Wno-non-virtual-dtor)
  endif()
  target_sources(${target} PRIVATE
    ${ORBIT_ANDROID_DIR}/src/main/cpp/host/jshost.cpp
    ${ORBIT_ANDROID_DIR}/src/main/cpp/host/devtools.cpp
    ${ORBIT_ANDROID_DIR}/src/main/cpp/orbit_jsi.cpp
    ${ORBIT_ANDROID_DIR}/src/main/cpp/orbit_modules.cpp)
  target_include_directories(${target} PUBLIC ${ORBIT_ANDROID_DIR}/src/main/cpp)
  if(NOT TARGET orbit_host)
    add_library(orbit_host STATIC IMPORTED)
    set_target_properties(orbit_host PROPERTIES
      IMPORTED_LOCATION ${ORBIT_HOST_LIB})
  endif()
  target_compile_options(${target} PRIVATE -fexceptions -frtti)
  # A debug build links the debug Hermes AAR (Gradle picks it by build type),
  # whose CDP agent the host serves to DevTools (host/devtools.cpp); the
  # release AAR has none, and a release build compiles none of it.
  target_compile_definitions(${target} PRIVATE
    "$<$<CONFIG:Debug>:ORBIT_DEVTOOLS;HERMES_ENABLE_DEBUGGER>")
  target_link_libraries(${target} orbit_host android log hermes-engine::hermesvm fbjni::fbjni jsi)
endfunction()
