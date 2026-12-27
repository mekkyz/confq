#![no_main]
//! New data for a place writes only what is different, and the same data again changes nothing.
use confq_core_fuzz::{JUDGES, held};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|input: &[u8]| held::assigned::assigned(JUDGES, input));
