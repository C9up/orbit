//! Where an app keeps what it writes: folders of its own, named by its id.
//!
//! | | Linux | macOS | Windows |
//! |---|---|---|---|
//! | data | `~/.local/share/<id>` | `~/Library/Application Support/<id>` | `%LOCALAPPDATA%\<id>` |
//! | cache | `~/.cache/<id>` | `~/Library/Caches/<id>` | `%LOCALAPPDATA%\<id>` |

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use crate::modules::Failure;

static ID: OnceLock<String> = OnceLock::new();

pub fn is_id(id: &str) -> bool {
    (1..=128).contains(&id.len())
        && id.starts_with(|c: char| c.is_ascii_alphanumeric())
        && id.ends_with(|c: char| c.is_ascii_alphanumeric())
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
}

/// Once, before the app runs.
pub fn set_id(id: String) {
    let _ = ID.set(id);
}

pub fn id() -> Option<&'static str> {
    ID.get().map(String::as_str).filter(|id| is_id(id))
}

fn own(base: Option<PathBuf>, folder: &str) -> Result<PathBuf, Failure> {
    let id = id().ok_or_else(|| {
        Failure::new(
            "E_ORBIT_NO_APP_ID",
            "the app has no id to name its folders: run it with --id=com.example.app, or build it with ORBIT_APP_ID",
        )
    })?;
    let base =
        base.ok_or_else(|| Failure::new("E_ORBIT_NO_FOLDER", "the system names no folder"))?;
    Ok(base.join(id).join(folder))
}

pub fn data(folder: &str) -> Result<PathBuf, Failure> {
    own(dirs::data_local_dir(), folder)
}

pub fn cache(folder: &str) -> Result<PathBuf, Failure> {
    own(dirs::cache_dir(), folder)
}

/// The AppImage the app runs from, if it is one.
pub fn app_image() -> Option<PathBuf> {
    let named = |name: &str| std::env::var_os(name).map(PathBuf::from);
    image_of(
        &std::env::current_exe().ok()?,
        named("APPIMAGE")?,
        named("APPDIR")?,
    )
}

/// What an AppImage sets, the programs it starts inherit: this one is in it
/// only if it runs from its folder.
fn image_of(program: &Path, image: PathBuf, inside: PathBuf) -> Option<PathBuf> {
    let ours = program.starts_with(inside.canonicalize().ok()?);
    image.canonicalize().ok().filter(|_| ours)
}

/// What opens the app: an AppImage, not the program in it.
pub fn program() -> PathBuf {
    app_image().unwrap_or_else(|| std::env::current_exe().unwrap_or_default())
}

/// Make a folder and those above it, for this user alone.
pub fn make(path: &Path) -> std::io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(path)
}

/// A file's name that every system takes, so that an app that works on one
/// works on the others.
pub fn is_name(name: &str) -> bool {
    const DEVICES: [&str; 4] = ["CON", "PRN", "AUX", "NUL"];
    let stem = name.split('.').next().unwrap_or("").trim_end();
    let stem = stem.to_ascii_uppercase();
    let port = stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"))
        .is_some_and(|n| n.len() == 1 && n.as_bytes()[0].is_ascii_digit());
    (1..=255).contains(&name.len())
        && !name.ends_with(['.', ' '])
        && !name
            .chars()
            .any(|c| c.is_control() || "<>:\"/\\|?*".contains(c))
        && !DEVICES.contains(&stem.as_str())
        && !port
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_id_is_one_folder_s_name() {
        assert!(is_id("com.c9up.orbit-demo"));
        for id in ["", ".", "..", ".hidden", "a/b", "a\\b", "a.", "é"] {
            assert!(!is_id(id), "{id}");
        }
    }

    #[test]
    fn a_name_is_one_every_system_takes() {
        for name in ["a", "été 1.txt", ".hidden", "a..b", "console", "com10"] {
            assert!(is_name(name), "{name}");
        }
        for name in [
            "", ".", "..", "a/b", "a\\b", "c:", "a.", "a ", "nul", "Com1.txt", "a\0", "a?",
        ] {
            assert!(!is_name(name), "{name}");
        }
    }

    #[test]
    fn an_appimage_is_known_from_what_it_starts() {
        let folder = std::env::temp_dir().join(format!("orbit-image-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let folder = folder.canonicalize().unwrap();
        let image = folder.join("app.AppImage");
        std::fs::write(&image, "").unwrap();
        let of = |program: &Path| image_of(program, image.clone(), folder.clone());
        assert_eq!(of(&folder.join("usr/bin/app")), Some(image.clone()));
        assert_eq!(of(Path::new("/usr/bin/app")), None);
        std::fs::remove_dir_all(folder).unwrap();
    }
}
