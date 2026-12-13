#![no_main]
use libfuzzer_sys::fuzz_target;
use mt_bond::compression::parse_open_bind;

fuzz_target!(|data: &[u8]| {
    // target_len derived from input: small values stress the length
    // checks; larger ones are clamped by the parser's own bounds.
    let target_len = if data.is_empty() {
        0
    } else {
        (u16::from_le_bytes([data[0], data.get(1).copied().unwrap_or(0)]) % 512) as usize
    };
    let _ = parse_open_bind(data, target_len);
});
