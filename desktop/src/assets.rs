//! The files bundled with the app: `<img src="logo.png">`. Built into the
//! executable from the folder `ORBIT_ASSETS` names (build.rs), or read from
//! the one `--assets=` names.

use std::path::PathBuf;
use std::sync::OnceLock;

use crate::folders;
use crate::images;

include!(concat!(env!("OUT_DIR"), "/assets.rs"));

static FOLDER: OnceLock<PathBuf> = OnceLock::new();

/// Once, before the app runs.
pub fn set_folder(folder: PathBuf) {
    let _ = FOLDER.set(folder);
}

pub fn read(name: &str) -> Result<Vec<u8>, String> {
    if let Some(folder) = FOLDER.get() {
        if !name.split('/').all(folders::is_name) {
            return Err("not a path in the app's assets".to_owned());
        }
        return images::read_file(&folder.join(name).to_string_lossy());
    }
    ASSETS
        .iter()
        .find(|(known, _)| *known == name)
        .map(|(_, bytes)| bytes.to_vec())
        .ok_or_else(|| "no such asset in the app".to_owned())
}
