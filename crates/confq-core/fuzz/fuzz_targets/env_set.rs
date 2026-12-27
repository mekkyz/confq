#![no_main]
//! A new value in a `.env` file changes nothing else, and all entries at once give the same text as one after the other.
use confq_core_fuzz::held::languages::{ENV, set};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|input: &[u8]| set(ENV, input));
