//! An app without `network`: of `OrbitWeb`, what `crypto` needs.

use serde_json::Value;

use crate::modules::{lacks, random_bytes, Emit, Module};

pub struct Web;

impl Web {
    pub fn new(_emit: Emit) -> Result<Web, String> {
        Ok(Web)
    }
}

impl Module for Web {
    fn methods(&self) -> &'static [&'static str] {
        &[
            "randomBytes",
            "request",
            "abort",
            "socketOpen",
            "socketSend",
            "socketClose",
        ]
    }

    fn call(&self, method: usize, args: &[Value]) -> Result<Value, String> {
        match method {
            0 => random_bytes(args),
            _ => Err(lacks("network")),
        }
    }
}
