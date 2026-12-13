//! E71 experimental compression prototype (standalone; NOT production).
//!
//! Exercises the D42 design points natively: negotiated-only activation,
//! per-block independent framing with stored bypass, strict decoder
//! output caps, compress-once/replay-identical semantics, honest legacy
//! (stored-only) fallback. Nothing here is wired into MultiTunnel.

pub mod config;
pub mod policy;
pub mod stats;

pub use config::CompressionSettings;
pub use policy::{lz4_effort_for_slider, zstd_level_for_slider, AdaptiveEnvelope};
pub use stats::{BypassReason, DirectionStats};

/// Hard decoder cap for one block in the prototype (= mt-bond MAX_PAYLOAD).
pub const MAX_BLOCK_OUT: usize = 16 * 1024;
/// Blocks smaller than this are always stored (framing cannot pay off).
pub const MIN_COMPRESS_BLOCK: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CodecKind {
    Zstd,
    Lz4,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockError {
    TooLarge,
    Corrupt,
    UnknownCodec(u8),
    UnsupportedForNegotiation,
}

impl std::fmt::Display for BlockError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            BlockError::TooLarge => write!(f, "decoded block exceeds cap"),
            BlockError::Corrupt => write!(f, "corrupt/truncated compressed block"),
            BlockError::UnknownCodec(id) => write!(f, "unknown codec id {id}"),
            BlockError::UnsupportedForNegotiation => {
                write!(f, "codec not in negotiated capabilities")
            }
        }
    }
}
impl std::error::Error for BlockError {}

/// Negotiated capabilities (result of the session-establishment exchange).
/// `codec == None` is the honest legacy state: every block is stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Negotiated {
    pub codec: Option<CodecKind>,
    pub zstd_level: i32,
}

impl Negotiated {
    pub fn legacy() -> Self {
        Negotiated { codec: None, zstd_level: 1 }
    }
    pub fn zstd(level: i32) -> Self {
        Negotiated { codec: Some(CodecKind::Zstd), zstd_level: level }
    }
    pub fn lz4() -> Self {
        Negotiated { codec: Some(CodecKind::Lz4), zstd_level: 1 }
    }
}

/// Mutual-capability intersection: client preference vs server caps.
/// A manual preference the server lacks falls back to legacy stored —
/// preferences themselves are never rewritten by negotiation.
pub fn negotiate(client_pref: Option<CodecKind>, server_caps: &[CodecKind]) -> Negotiated {
    match client_pref {
        Some(k) if server_caps.contains(&k) => Negotiated {
            codec: Some(k),
            zstd_level: 3,
        },
        _ => Negotiated::legacy(),
    }
}

const ID_STORED: u8 = 0;
const ID_ZSTD: u8 = 1;
const ID_LZ4: u8 = 2;

/// One independently decodable block. `id` is the 1-byte discriminator
/// (counted as protocol overhead by the bypass decision). No cross-block
/// dictionary/state: any block decodes alone, so replay re-sends the
/// identical bytes and decoding is a pure function of the block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block {
    pub id: u8,
    pub data: Vec<u8>,
}

impl Block {
    pub fn stored(payload: &[u8]) -> Block {
        Block { id: ID_STORED, data: payload.to_vec() }
    }
    pub fn was_stored(&self) -> bool {
        self.id == ID_STORED
    }
    pub fn overhead(&self) -> usize {
        1 // discriminator byte
    }
}

/// Encode exactly once (at admission). Stored when: below the size gate,
/// legacy/no negotiated codec, or compression does not beat raw after
/// accounting the discriminator byte (minimum net saving = 1 byte here;
/// the production design adds a configurable margin — see report).
pub fn encode_block(payload: &[u8], neg: &Negotiated) -> Result<Block, BlockError> {
    if payload.len() > MAX_BLOCK_OUT {
        return Err(BlockError::TooLarge);
    }
    if payload.len() < MIN_COMPRESS_BLOCK {
        return Ok(Block::stored(payload));
    }
    let Some(codec) = neg.codec else {
        return Ok(Block::stored(payload));
    };
    let compressed = match codec {
        CodecKind::Zstd => {
            zstd::bulk::compress(payload, neg.zstd_level).map_err(|_| BlockError::Corrupt)?
        }
        CodecKind::Lz4 => lz4_flex::block::compress_prepend_size(payload),
    };
    let id = match codec {
        CodecKind::Zstd => ID_ZSTD,
        CodecKind::Lz4 => ID_LZ4,
    };
    if compressed.len() + 1 >= payload.len() {
        return Ok(Block::stored(payload));
    }
    Ok(Block { id, data: compressed })
}

/// Decode with a hard output cap (`max_out`). Oversize/corrupt/truncated
/// inputs are errors — never partial output, never panic.
pub fn decode_block(block: &Block, max_out: usize) -> Result<Vec<u8>, BlockError> {
    match block.id {
        ID_STORED => {
            if block.data.len() > max_out {
                return Err(BlockError::TooLarge);
            }
            Ok(block.data.clone())
        }
        ID_ZSTD => {
            let out = zstd::bulk::decompress(&block.data, max_out)
                .map_err(|_| BlockError::Corrupt)?;
            if out.len() > max_out {
                return Err(BlockError::TooLarge);
            }
            Ok(out)
        }
        ID_LZ4 => {
            // lz4_flex trusts the prepended size word for allocation:
            // validate it against the cap BEFORE decompressing.
            if block.data.len() < 4 {
                return Err(BlockError::Corrupt);
            }
            let declared = u32::from_le_bytes([
                block.data[0], block.data[1], block.data[2], block.data[3],
            ]) as usize;
            if declared > max_out {
                return Err(BlockError::TooLarge);
            }
            let out = lz4_flex::block::decompress_size_prepended(&block.data)
                .map_err(|_| BlockError::Corrupt)?;
            if out.len() > max_out {
                return Err(BlockError::TooLarge);
            }
            Ok(out)
        }
        other => Err(BlockError::UnknownCodec(other)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(n: usize) -> Vec<u8> {
        let words: &[&[u8]] = &[b"the", b"quick", b"brown", b"fox", b"tunnel", b"packet", b"stream"];
        let mut out = Vec::with_capacity(n);
        let mut i = 0usize;
        while out.len() < n {
            out.extend_from_slice(words[i % words.len()]);
            out.push(b' ');
            i += 1;
        }
        out.truncate(n);
        out
    }

    fn random_bytes(n: usize, seed: u64) -> Vec<u8> {
        let mut s = seed | 1;
        let mut out = Vec::with_capacity(n);
        while out.len() < n {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            out.extend_from_slice(&s.to_le_bytes());
        }
        out.truncate(n);
        out
    }

    #[test]
    fn roundtrip_all_codecs() {
        for payload in [text(4096), text(16 * 1024), random_bytes(4096, 7)] {
            for neg in [Negotiated::zstd(3), Negotiated::zstd(13), Negotiated::lz4()] {
                let b = encode_block(&payload, &neg).unwrap();
                assert_eq!(decode_block(&b, MAX_BLOCK_OUT).unwrap(), payload);
            }
        }
    }

    #[test]
    fn incompressible_and_small_are_stored() {
        let neg = Negotiated::zstd(7);
        let b = encode_block(&random_bytes(4096, 42), &neg).unwrap();
        assert!(b.was_stored(), "random data must bypass");
        let b = encode_block(&text(128), &neg).unwrap();
        assert!(b.was_stored(), "below size gate must store");
    }

    #[test]
    fn legacy_negotiation_stores_everything() {
        let neg = negotiate(Some(CodecKind::Zstd), &[CodecKind::Lz4]);
        assert_eq!(neg.codec, None);
        let b = encode_block(&text(8192), &neg).unwrap();
        assert!(b.was_stored());
        assert_eq!(negotiate(Some(CodecKind::Zstd), &[CodecKind::Zstd]).codec,
                   Some(CodecKind::Zstd));
    }

    #[test]
    fn decoder_cap_rejects_oversize_zstd() {
        // 64 KiB of zeros compresses tiny but decodes beyond the cap.
        let big = vec![0u8; 64 * 1024];
        let compressed = zstd::bulk::compress(&big, 3).unwrap();
        let b = Block { id: ID_ZSTD, data: compressed };
        // NOTE: zstd::bulk::decompress reports dst-too-small as a generic
        // stream error, so cap-overflow surfaces as Corrupt (fail-closed
        // either way). A streaming decoder could distinguish; the safety
        // property (rejection, bounded alloc) is what this test pins.
        assert!(matches!(
            decode_block(&b, MAX_BLOCK_OUT),
            Err(BlockError::TooLarge) | Err(BlockError::Corrupt)
        ));
    }

    #[test]
    fn decoder_cap_rejects_huge_declared_lz4_size() {
        let mut data = Vec::new();
        data.extend_from_slice(&((256 * 1024) as u32).to_le_bytes());
        data.extend_from_slice(b"junkjunk");
        let b = Block { id: ID_LZ4, data };
        assert_eq!(decode_block(&b, MAX_BLOCK_OUT), Err(BlockError::TooLarge));
    }

    #[test]
    fn corrupt_and_truncated_error_not_panic() {
        let neg = Negotiated::zstd(3);
        let mut b = encode_block(&text(4096), &neg).unwrap();
        assert!(!b.was_stored());
        b.data.truncate(10);
        assert_eq!(decode_block(&b, MAX_BLOCK_OUT), Err(BlockError::Corrupt));
        let bad = Block { id: 9, data: vec![1, 2, 3] };
        assert_eq!(decode_block(&bad, MAX_BLOCK_OUT), Err(BlockError::UnknownCodec(9)));
        let bad2 = Block { id: ID_LZ4, data: vec![1, 2] };
        assert_eq!(decode_block(&bad2, MAX_BLOCK_OUT), Err(BlockError::Corrupt));
    }

    #[test]
    fn replay_is_byte_identical_and_decodes_purely() {
        let neg = Negotiated::zstd(7);
        let payload = text(8192);
        let b1 = encode_block(&payload, &neg).unwrap();
        let b2 = encode_block(&payload, &neg).unwrap();
        assert_eq!(b1, b2, "deterministic: replay sends identical encoded block");
        assert_eq!(decode_block(&b1, MAX_BLOCK_OUT).unwrap(), payload);
        assert_eq!(decode_block(&b1, MAX_BLOCK_OUT).unwrap(), payload);
    }

    #[test]
    fn independent_blocks_no_dictionary() {
        // Decode block 2 without ever having decoded block 1.
        let neg = Negotiated::lz4();
        let p1 = text(4096);
        let p2 = random_bytes(2048, 99);
        let _b1 = encode_block(&p1, &neg).unwrap();
        let b2 = encode_block(&p2, &neg).unwrap();
        assert_eq!(decode_block(&b2, MAX_BLOCK_OUT).unwrap(), p2);
    }
}
