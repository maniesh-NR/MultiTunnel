#![no_main]
use libfuzzer_sys::fuzz_target;
use mt_bond::compression::{decode_block, Block, CodecKind};

fuzz_target!(|data: &[u8]| {
    if data.is_empty() {
        return;
    }
    let id = data[0];
    let body = data[1..].to_vec();
    // max_out derived from input tail (also exercises the internal clamp).
    let max_out = data.last().map(|b| *b as usize).unwrap_or(0);
    for expected in [None, Some(CodecKind::Zstd), Some(CodecKind::Lz4)] {
        let block = Block {
            id,
            data: body.clone(),
        };
        let _ = decode_block(&block, expected, max_out);
    }
});
