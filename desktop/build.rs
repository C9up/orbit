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
    if let Some(folder) = env::var_os("ORBIT_ASSETS").filter(|folder| !folder.is_empty()) {
        walk(Path::new(&folder), "", &mut assets);
    }
    let table = format!("const ASSETS: &[(&str, &[u8])] = &[{}];", assets.join(", "));
    let out = env::var_os("OUT_DIR").expect("cargo sets OUT_DIR");
    fs::write(Path::new(&out).join("assets.rs"), table).expect("OUT_DIR is not writable");
}

/// What Windows shows of the executable: its icon, name and version.
fn describe_to_windows() {
    let names = ["ICO", "NAME", "VERSION", "PUBLISHER"].map(|name| format!("ORBIT_APP_{name}"));
    for name in &names {
        println!("cargo:rerun-if-env-changed={name}");
    }
    let [icon, name, version, publisher] = names.map(|name| env::var(name).ok());
    let windows = env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows");
    let (true, Some(icon), Some(name)) = (windows, icon, name) else {
        return;
    };
    println!("cargo:rerun-if-changed={icon}");
    let mut resource = winresource::WindowsResource::new();
    resource
        .set_icon(&icon)
        .set("ProductName", &name)
        .set("FileDescription", &name);
    if let Some(publisher) = publisher {
        resource
            .set("CompanyName", &publisher)
            .set("LegalCopyright", &publisher);
    }
    if let Some(version) = version {
        let mut parts = version.split('.').map(|part| part.parse().unwrap_or(0));
        let number = (0..4).fold(0, |all: u64, _| all << 16 | parts.next().unwrap_or(0));
        resource
            .set("FileVersion", &version)
            .set("ProductVersion", &version)
            .set_version_info(winresource::VersionInfo::FILEVERSION, number)
            .set_version_info(winresource::VersionInfo::PRODUCTVERSION, number);
    }
    resource
        .compile()
        .expect("the executable's icon and version");
}

fn main() {
    println!("cargo:rustc-check-cfg=cfg(orbit_icon)");
    println!("cargo:rerun-if-env-changed=ORBIT_APP_ICON");
    if let Ok(icon) = env::var("ORBIT_APP_ICON") {
        println!("cargo:rerun-if-changed={icon}");
        println!("cargo:rustc-cfg=orbit_icon");
    }
    describe_to_windows();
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
        .file("src/intl.cpp")
        .include(source.join("API"))
        .include(source.join("API/jsi"))
        .include(source.join("public"))
        .flag_if_supported("-Wno-unused-parameter")
        .compile("orbit_js");
    for file in ["js.cpp", "intl.cpp", "intl.h", "icu.h"] {
        println!("cargo:rerun-if-changed=src/{file}");
    }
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
    // What Hermes and `Intl` take languages from: the system's ICU. Linux has
    // one per release of itself, so an executable for other machines than this
    // one had better carry its own, about 30 MB: `ORBIT_STATIC_ICU=1`.
    println!("cargo:rerun-if-env-changed=ORBIT_STATIC_ICU");
    let static_icu = env::var("ORBIT_STATIC_ICU").is_ok_and(|value| value == "1");
    let system: &[&str] = match env::var("CARGO_CFG_TARGET_OS").as_deref() {
        Ok("macos") => &[
            "framework=Foundation",
            "framework=CoreFoundation",
            "icucore",
        ],
        Ok("windows") => &["icu"],
        _ if static_icu => &["static=icui18n", "static=icuuc", "static=icudata"],
        _ => &["icuuc", "icui18n", "icudata"],
    };
    if static_icu {
        // Where the linker looks by itself, but rustc does not.
        for dir in env::var("ORBIT_ICU_DIR").iter().map(String::as_str).chain([
            "/usr/lib/x86_64-linux-gnu",
            "/usr/lib/aarch64-linux-gnu",
            "/usr/lib64",
        ]) {
            println!("cargo:rustc-link-search=native={dir}");
        }
    }
    for library in system {
        println!("cargo:rustc-link-lib={library}");
    }
}
