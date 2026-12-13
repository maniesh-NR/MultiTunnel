#![no_main]
use libfuzzer_sys::fuzz_target;
use mt_bond::compression::parse_ping_ext;

fuzz_target!(|data: &[u8]| {
    let _ = parse_ping_ext(data);
});
