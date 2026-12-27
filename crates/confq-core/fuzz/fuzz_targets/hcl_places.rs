#![no_main]
//! No crash, no hang, and valid positions for every text that is read as HCL.
use confq_core_fuzz::held::languages::{HCL, places};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|input: &[u8]| places(HCL, input));
