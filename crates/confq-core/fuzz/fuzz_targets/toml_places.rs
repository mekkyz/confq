#![no_main]
//! No crash, no hang, and valid positions for every text that is read as TOML.
use confq_core_fuzz::held::languages::{TOML, places};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|input: &[u8]| places(TOML, input));
