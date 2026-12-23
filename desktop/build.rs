//! Compiles the bridge to Hermes and links the Hermes `pnpm build:hermes` built.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

/// `ORBIT_ASSETS`, a folder: its files built in, by their path in it.
fn bundle_assets() {
    fn walk(folder: &Path, prefix: &str, out: &mut Vec<String>) {
        println!("cargo:rerun-if-changed={}", folder.display());
        for entry in fs::read_dir(folder).expect("ORBIT_ASSETS is not a folder") {
            let path = entry.expect("an unreadable asset").path();
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            let name = format!("{prefix}{name}");
            if path.is_dir() {
                walk(&path, &format!("{name}/"), out);
            } else {
                println!("cargo:rerun-if-changed={}", path.display());
                let path = path.canonicalize().expect("an unreadable asset");
                out.push(format!("({name:?}, include_bytes!({path:?}))"));
            }
        }
    }
    println!("cargo:rerun-if-env-changed=ORBIT_ASSETS");
    let mut assets = Vec::new();
    if let Some(folder) = env::var_os("ORBIT_ASSETS") {
        walk(Path::new(&folder), "", &mut assets);
    }
    let table = format!("const ASSETS: &[(&str, &[u8])] = &[{}];", assets.join(", "));
    let out = env::var_os("OUT_DIR").expect("cargo sets OUT_DIR");
    fs::write(Path::new(&out).join("assets.rs"), table).expect("OUT_DIR is not writable");
}

fn main() {
    println!("cargo:rustc-check-cfg=cfg(orbit_app)");
    println!("cargo:rerun-if-env-changed=ORBIT_APP");
    println!("cargo:rerun-if-env-changed=ORBIT_APP_ID");
    if let Ok(app) = env::var("ORBIT_APP") {
        println!("cargo:rerun-if-changed={app}");
        println!("cargo:rustc-cfg=orbit_app");
    }

    bundle_assets();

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
    let mut bridge = cc::Build::new();
    if env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        // JSI throws, which Microsoft's compiler must be told.
        bridge.flag("/EHsc");
    }
    bridge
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
