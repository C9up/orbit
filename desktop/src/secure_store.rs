//! `OrbitSecureStore`: the desktop's side of `@c9up/orbit-secure-store`, with
//! the contract of its Android module. No biometric check here.

use serde_json::{json, Value};

use crate::modules::{no_method, Answer, Failure, Module, Settle};
use crate::vault::{self, Trouble};
use crate::worker::Worker;

/// One thread: a value asked after it was set is the one that was set.
pub struct SecureStore(Worker);

impl SecureStore {
    pub fn new() -> Result<SecureStore, String> {
        Worker::new("orbit-secure-store")
            .map(SecureStore)
            .map_err(|e| e.to_string())
    }
}

const METHODS: [&str; 4] = ["setItem", "getItem", "deleteItem", "biometricStatus"];

impl Module for SecureStore {
    fn promises(&self) -> &'static [&'static str] {
        &METHODS
    }

    fn start(&self, method: usize, args: Vec<Value>, settle: Settle) {
        self.0.run(
            move || run(METHODS.get(method).copied().unwrap_or(""), &args),
            settle,
        );
    }
}

/// The value's name in the vault, beside the names orbit takes for itself.
fn name(args: &[Value]) -> Result<String, Failure> {
    args.first()
        .and_then(Value::as_str)
        .filter(|key| {
            (1..=128).contains(&key.len())
                && ![".", ".."].contains(key)
                && key
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
        })
        .map(|key| format!("item:{key}"))
        .ok_or_else(|| {
            Failure::new(
                "E_ORBIT_SECURE_STORE_INVALID_KEY",
                "a key is 1 to 128 of A-Z a-z 0-9 . _ -",
            )
        })
}

fn failure(trouble: Trouble) -> Failure {
    match trouble {
        Trouble::KeyGone => Failure::new(
            "E_ORBIT_SECURE_STORE_INVALIDATED",
            "the key that protected this value is gone",
        ),
        Trouble::Failed(why) => Failure::new(
            "E_ORBIT_SECURE_STORE_FAILED",
            format!("the secure store failed: {why}"),
        ),
    }
}

fn run(method: &str, args: &[Value]) -> Answer {
    match method {
        "setItem" => {
            let name = name(args)?;
            let value = args.get(1).and_then(Value::as_str).ok_or_else(|| {
                Failure::new("E_ORBIT_SECURE_STORE_FAILED", "the value is not a string")
            })?;
            if args.get(2).map(|options| &options["requireAuthentication"]) == Some(&json!(true)) {
                return Err(Failure::new(
                    "E_ORBIT_SECURE_STORE_NO_BIOMETRICS",
                    "a desktop app has no biometric check to protect the value",
                ));
            }
            vault::keep(&name, value.as_bytes()).map_err(failure)?;
            Ok(Value::Null)
        }
        "getItem" => match vault::read(&name(args)?).map_err(failure)? {
            Some(value) => String::from_utf8(value)
                .map(Value::String)
                .map_err(|_| failure(Trouble::Failed("a stored value is damaged".to_owned()))),
            None => Ok(Value::Null),
        },
        "deleteItem" => {
            vault::forget(&name(args)?).map_err(failure)?;
            Ok(Value::Null)
        }
        "biometricStatus" => Ok(json!({ "hardware": false, "enrolled": false })),
        _ => Err(no_method()),
    }
}
