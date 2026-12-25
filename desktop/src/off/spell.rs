//! An app without `spellcheck`: no word is wrong.

use std::ops::Range;

pub struct Found {
    pub tag: i32,
    pub text: String,
    pub wrong: Vec<Range<usize>>,
    pub more: bool,
}

pub fn check(_tag: i32, _text: String) {}

pub const fn fixes(_word: &str) -> Vec<String> {
    Vec::new()
}

pub fn learn(_word: &str) {}
