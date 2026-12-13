#![no_main]
use libfuzzer_sys::fuzz_target;
use mt_bond::compression::{decode_wire_payload, CodecKind};

fuzz_target!(|data: &[u8]| {
    // Legacy direction: passthrough.
    let _ = decode_wire_payload(data.to_vec(), None);
    // Negotiated directions: both codecs must reject/accept without panic.
    let _ = decode_wire_payload(data.to_vec(), Some(CodecKind::Zstd));
    let _ = decode_wire_payload(data.to_vec(), Some(CodecKind::Lz4));
});
