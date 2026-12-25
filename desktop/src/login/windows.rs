//! Windows: a value of the registry's `Run`, in this user's part. The Task
//! Manager and the settings turn it off beside it, in `StartupApproved`.

use std::path::Path;

use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, WIN32_ERROR};
use windows::Win32::System::Registry::{
    RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ, RRF_RT_ANY,
};

use super::{Kept, HIDDEN};

const RUN: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const APPROVED: &str =
    "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run";

/// A value's bytes.
fn value(key: &str, name: &str) -> Option<Vec<u8>> {
    let (key, name) = (HSTRING::from(key), HSTRING::from(name));
    // What Windows runs is shorter.
    let mut bytes = vec![0u8; 4096];
    let mut size = bytes.len() as u32;
    let into = Some(bytes.as_mut_ptr().cast());
    // SAFETY: `size` is that of `bytes`.
    let read = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            &key,
            &name,
            RRF_RT_ANY,
            None,
            into,
            Some(&mut size),
        )
    };
    bytes.truncate(size as usize);
    read.is_ok().then_some(bytes)
}

fn delete(key: &str, name: &str) -> Result<(), String> {
    // SAFETY: both strings end with a zero.
    let done =
        unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, &HSTRING::from(key), &HSTRING::from(name)) };
    match done {
        WIN32_ERROR(0) | ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => Ok(()),
        why => Err(why.to_hresult().message()),
    }
}

fn written(program: &Path, hidden: bool) -> String {
    // No path has a quote in it.
    let hidden = if hidden {
        format!(" {HIDDEN}")
    } else {
        String::new()
    };
    format!("\"{}\"{hidden}", program.display())
}

pub fn read(id: &str, program: &Path) -> Option<Kept> {
    let run = value(RUN, id)?;
    let units = run
        .chunks_exact(2)
        .map(|two| u16::from_le_bytes([two[0], two[1]]));
    let run = String::from_utf16_lossy(&units.collect::<Vec<_>>());
    let run = run.trim_end_matches('\0');
    let hidden = run.ends_with(HIDDEN);
    Some(Kept {
        // Its first byte is odd when it is off.
        on: value(APPROVED, id).is_none_or(|said| said.first().is_none_or(|byte| byte % 2 == 0)),
        hidden,
        ours: run == written(program, hidden),
    })
}

pub fn write(id: &str, program: &Path, hidden: bool) -> Result<(), String> {
    let run = HSTRING::from(written(program, hidden));
    let (key, name) = (HSTRING::from(RUN), HSTRING::from(id));
    // SAFETY: the strings end with a zero, that the size counts.
    let done = unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            &key,
            PCWSTR(name.as_ptr()),
            REG_SZ.0,
            Some(run.as_ptr().cast()),
            (run.len() as u32 + 1) * 2,
        )
    };
    match done {
        // Asked for in the app, after it was turned off elsewhere.
        WIN32_ERROR(0) => delete(APPROVED, id),
        why => Err(why.to_hresult().message()),
    }
}

pub fn remove(id: &str) -> Result<(), String> {
    delete(RUN, id)?;
    delete(APPROVED, id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_registry_keeps_it() {
        let id = format!("com.c9up.orbit.test-{}", std::process::id());
        let program = Path::new("C:\\A b\\é.exe");
        assert_eq!(read(&id, program), None);
        for hidden in [true, false] {
            write(&id, program, hidden).unwrap();
            let kept = Kept {
                on: true,
                hidden,
                ours: true,
            };
            assert_eq!(read(&id, program), Some(kept));
        }
        assert!(!read(&id, Path::new("C:\\moved.exe")).unwrap().ours);
        remove(&id).unwrap();
        remove(&id).unwrap();
        assert_eq!(read(&id, program), None);
    }
}
