#![no_main]
//! A patch with many operations gives the same as one patch for each of them.
use confq_core_fuzz::held;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|input: &[u8]| {
    let Some(([first, second], [text])) = held::parts::<2, 1>(input) else {
        return;
    };
    let mut numbers = held::random::Numbers((first * 256 + second) as u64);
    held::patched::patched(text, &mut numbers);
});
