// Not a React Native library: `ream android:*` builds orbit's Android library
// (`reamNative.android.gradle`) and links its C++ module itself
// (`reamNative.android.cmake`, `cxxModules`), so React Native's autolinking
// leaves it out.
module.exports = { dependency: { platforms: { android: null, ios: null } } };
