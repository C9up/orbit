//! Compiles the bridge to Hermes and links the Hermes `pnpm build:hermes` built.

use std::env;
use std::path::{Path, PathBuf};

fn main() {
    println!("cargo:rustc-check-cfg=cfg(orbit_app)");
    println!("cargo:rerun-if-env-changed=ORBIT_APP");
    println!("cargo:rerun-if-env-changed=ORBIT_APP_ID");
    if let Ok(app) = env::var("ORBIT_APP") {
        println!("cargo:rerun-if-changed={app}");
        println!("cargo:rustc-cfg=orbit_app");
    }

    println!("cargo:rerun-if-env-changed=HERMES_DIR");
    let hermes = env::var_os("HERMES_DIR").map_or_else(
        || Path::new(env!("CARGO_MANIFEST_DIR")).join("target/hermes"),
        PathBuf::from,
    );
    let (source, build) = (hermes.join("source"), hermes.join("build"));
    assert!(
        build.join("CMakeCache.txt").exists(),
        "Hermes is not built: run `pnpm build:hermes`"
    );
    cc::Build::new()
        .cpp(true)
        .std("c++17")
        .file("src/js.cpp")
        .include(source.join("API"))
        .include(source.join("API/jsi"))
        .include(source.join("public"))
        .flag_if_supported("-Wno-unused-parameter")
        .compile("orbit_js");
    println!("cargo:rerun-if-changed=src/js.cpp");
    println!("cargo:rerun-if-changed=../android/src/main/cpp/orbit_host.h");

    for (dir, library) in [
        ("lib", "hermesvmlean_a"),
        ("jsi", "jsi"),
        ("external/boost/boost_1_86_0/libs/context", "boost_context"),
    ] {
        println!(
            "cargo:rustc-link-search=native={}",
            build.join(dir).display()
        );
        println!("cargo:rustc-link-lib=static={library}");
    }
    // What Hermes takes Unicode from: the system.
    let system: &[&str] = match env::var("CARGO_CFG_TARGET_OS").as_deref() {
        Ok("macos") => &["framework=Foundation", "framework=CoreFoundation"],
        Ok("windows") => &["icuuc", "icuin"],
        _ => &["icuuc", "icui18n", "icudata"],
    };
    for library in system {
        println!("cargo:rustc-link-lib={library}");
    }
}
