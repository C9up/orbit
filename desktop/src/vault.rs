//! What the app keeps encrypted: files sealed under a key that the system's
//! keychain holds, one key an app. Windows' Credential Manager, macOS's
//! Keychain, and on Linux the Secret Service (GNOME Keyring, KWallet).
//!
//! Without a keychain nothing is kept: never in the clear instead.

use std::fmt::Write;
use std::sync::{Mutex, PoisonError};

use aws_lc_rs::aead::{Aad, LessSafeKey, Nonce, UnboundKey, AES_256_GCM, NONCE_LEN};
use aws_lc_rs::digest::{digest, SHA256};
use keyring_core::{Entry, Error};

use crate::files::Root;
use crate::folders;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Trouble {
    /// The keychain no longer has the key a file was sealed with.
    KeyGone,
    /// The keychain, the disk, or a file that is not what was written.
    Failed(String),
}

fn failed(what: impl ToString) -> Trouble {
    Trouble::Failed(what.to_string())
}

const KEY_LEN: usize = 32;
/// Before the nonce and the sealed bytes: the format, and which key it was.
const FORMAT: u8 = 1;
const ID_LEN: usize = 8;
const HEAD: usize = 1 + ID_LEN;

struct Key {
    id: [u8; ID_LEN],
    key: LessSafeKey,
}

impl Key {
    fn new(bytes: &[u8]) -> Result<Key, Trouble> {
        let key = UnboundKey::new(&AES_256_GCM, bytes)
            .map_err(|_| failed("the keychain holds no key under the app's name"))?;
        let mut id = [0; ID_LEN];
        id.copy_from_slice(&digest(&SHA256, bytes).as_ref()[..ID_LEN]);
        Ok(Key {
            id,
            key: LessSafeKey::new(key),
        })
    }

    /// `name` is sealed in: under another one the file does not open.
    fn seal(&self, name: &str, plain: &[u8]) -> Result<Vec<u8>, Trouble> {
        let mut nonce = [0; NONCE_LEN];
        getrandom::fill(&mut nonce).map_err(failed)?;
        let mut sealed = plain.to_vec();
        self.key
            .seal_in_place_append_tag(
                Nonce::assume_unique_for_key(nonce),
                Aad::from(name.as_bytes()),
                &mut sealed,
            )
            .map_err(failed)?;
        Ok([&[FORMAT][..], &self.id, &nonce, &sealed].concat())
    }

    fn open(&self, name: &str, file: &[u8]) -> Result<Vec<u8>, Trouble> {
        let damaged = || failed("a stored value is damaged");
        let (head, rest) = file.split_at_checked(HEAD).ok_or_else(damaged)?;
        if head[0] != FORMAT {
            return Err(damaged());
        }
        if head[1..] != self.id {
            return Err(Trouble::KeyGone);
        }
        let (nonce, sealed) = rest.split_at_checked(NONCE_LEN).ok_or_else(damaged)?;
        let nonce = Nonce::try_assume_unique_for_key(nonce).map_err(|_| damaged())?;
        let mut sealed = sealed.to_vec();
        let plain = self
            .key
            .open_in_place(nonce, Aad::from(name.as_bytes()), &mut sealed)
            .map_err(|_| damaged())?;
        Ok(plain.to_vec())
    }
}

struct Vault {
    entry: Entry,
    root: Root,
}

impl Vault {
    fn of_the_app() -> Result<Vault, Trouble> {
        let root = Root {
            files: folders::data("secure").map_err(|e| failed(e.message))?,
            drafts: folders::data("drafts").map_err(|e| failed(e.message))?,
        };
        let id = folders::id().unwrap_or_default();
        #[cfg(windows)]
        let store = windows_native_keyring_store::Store::new();
        #[cfg(target_os = "macos")]
        let store = apple_native_keyring_store::keychain::Store::new();
        #[cfg(all(unix, not(target_os = "macos")))]
        let store = zbus_secret_service_keyring_store::Store::new();
        let store: std::sync::Arc<keyring_core::api::CredentialStore> = store.map_err(failed)?;
        let entry = Entry::new_in_store(&store, id, "orbit").map_err(failed)?;
        Ok(Vault { entry, root })
    }

    fn key(&self, make: bool) -> Result<Key, Trouble> {
        match self.entry.get_secret() {
            Ok(bytes) => return Key::new(&bytes),
            Err(Error::NoEntry) if make => {}
            Err(Error::NoEntry) => return Err(Trouble::KeyGone),
            Err(error) => return Err(failed(error)),
        }
        let mut bytes = [0; KEY_LEN];
        getrandom::fill(&mut bytes).map_err(failed)?;
        self.entry.set_secret(&bytes).map_err(failed)?;
        // As kept: another window of the app may have made one meanwhile.
        Key::new(&self.entry.get_secret().map_err(failed)?)
    }
}

/// The app's, once the keychain answered. One call at a time.
static VAULT: Mutex<Option<(Vault, Key)>> = Mutex::new(None);

fn with<T>(
    make: bool,
    work: impl FnOnce(&Vault, &Key) -> Result<T, Trouble>,
) -> Result<T, Trouble> {
    let mut held = VAULT.lock().unwrap_or_else(PoisonError::into_inner);
    if held.is_none() {
        let vault = Vault::of_the_app()?;
        let key = vault.key(make)?;
        *held = Some((vault, key));
    }
    match &*held {
        Some((vault, key)) => work(vault, key),
        None => Err(Trouble::KeyGone),
    }
}

/// The file of `name`: a name of its own on a disk that ignores case too.
fn file_of(name: &str) -> String {
    let mut file = String::new();
    for byte in digest(&SHA256, name.as_bytes()).as_ref() {
        let _ = write!(file, "{byte:02x}");
    }
    file
}

fn sealed(name: &str) -> Result<Option<Vec<u8>>, Trouble> {
    let folder = folders::data("secure").map_err(|e| failed(e.message))?;
    match std::fs::read(folder.join(file_of(name))) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(failed(error)),
    }
}

/// What `keep` kept, None when nothing was. The keychain is not asked then.
/// Blocks, on the user even, who may have to unlock their keychain.
pub fn read(name: &str) -> Result<Option<Vec<u8>>, Trouble> {
    let Some(file) = sealed(name)? else {
        return Ok(None);
    };
    with(false, |_, key| key.open(name, &file)).map(Some)
}

/// Blocks, as `read`.
pub fn keep(name: &str, plain: &[u8]) -> Result<(), Trouble> {
    with(true, |vault, key| {
        let to = vault.root.files.join(file_of(name));
        let file = key.seal(name, plain)?;
        vault.root.write(&to, &file).map_err(failed)
    })
}

pub fn forget(name: &str) -> Result<(), Trouble> {
    let folder = folders::data("secure").map_err(|e| failed(e.message))?;
    match std::fs::remove_file(folder.join(file_of(name))) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(failed(error)),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opens_what_it_sealed_under_its_name_and_key_only() {
        let key = Key::new(&[7; KEY_LEN]).unwrap();
        let file = key.seal("token", "s3cret é".as_bytes()).unwrap();
        assert!(!file.windows(6).any(|part| part == b"s3cret"));
        assert_eq!(key.open("token", &file).unwrap(), "s3cret é".as_bytes());
        assert_ne!(file, key.seal("token", "s3cret é".as_bytes()).unwrap());

        let damaged = Err(failed("a stored value is damaged"));
        assert_eq!(key.open("Token", &file), damaged);
        for at in [0, HEAD, file.len() - 1] {
            let mut file = file.clone();
            file[at] ^= 1;
            assert_eq!(key.open("token", &file), damaged, "{at}");
        }
        for cut in 0..HEAD + NONCE_LEN + 1 {
            assert_eq!(key.open("token", &file[..cut]), damaged, "{cut}");
        }
        let other = Key::new(&[8; KEY_LEN]).unwrap();
        assert_eq!(other.open("token", &file), Err(Trouble::KeyGone));
    }

    #[test]
    fn makes_one_key_and_finds_it_again() {
        let store: std::sync::Arc<keyring_core::api::CredentialStore> =
            keyring_core::mock::Store::new().unwrap();
        let vault = Vault {
            entry: Entry::new_in_store(&store, "com.c9up.test", "orbit").unwrap(),
            root: Root {
                files: std::env::temp_dir(),
                drafts: std::env::temp_dir(),
            },
        };
        assert_eq!(vault.key(false).err(), Some(Trouble::KeyGone));
        let made = vault.key(true).unwrap();
        assert_eq!(vault.key(true).unwrap().id, made.id);
        assert_eq!(vault.key(false).unwrap().id, made.id);
        // Another program's entry is not taken for a key, nor written over.
        vault.entry.set_secret(b"a password").unwrap();
        assert!(matches!(vault.key(true), Err(Trouble::Failed(_))));
        assert_eq!(vault.entry.get_secret().unwrap(), b"a password");
    }

    #[test]
    fn names_that_differ_by_case_have_files_of_their_own() {
        assert_ne!(file_of("token"), file_of("Token"));
        assert!(folders::is_name(&file_of("CON")));
    }
}
