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
pub use policy::{lz4_min_saving_for_slider, zstd_level_for_slider, AdaptiveEnvelope};
pub use stats::{BypassReason, DirectionStats};

/// Hard decoder cap for one block in the prototype (= mt-bond MAX_PAYLOAD).
pub const MAX_BLOCK_OUT: usize = 16 * 1024;
/// Blocks smaller than this are always stored (framing cannot pay off).
pub const MIN_COMPRESS_BLOCK: usize = 256;
/// Production operating ceiling for Zstandard at protocol block sizes
/// (E71 native revision of the E70 ceiling 13; enforced at encode time,
/// not merely advised — Track E P1-3).
pub const MAX_ZSTD_LEVEL: i32 = 10;
/// Zstd decoder window ceiling: 2^15 = 32 KiB = 2 x MAX_BLOCK_OUT.
/// A crafted frame header cannot force window allocation beyond this
/// (Track E P1-2 / disposition Threat 2).
pub const ZSTD_WINDOW_LOG_MAX: u32 = 15;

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
/// `zstd_level` is the already-clamped effective level (slider ->
/// envelope -> ceiling, applied in `negotiate`); `stored_only` binds at
/// encode time. Fields stay public for the prototype, but `encode_block`
/// re-clamps/re-checks defensively so a hand-built struct cannot widen
/// the envelope (Track E P1-3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Negotiated {
    pub codec: Option<CodecKind>,
    pub zstd_level: i32,
    pub stored_only: bool,
    /// LZ4 only: minimum net saving (bytes after discriminator) required
    /// to compress instead of store; from the slider (see policy.rs).
    pub lz4_min_saving: usize,
}

impl Negotiated {
    pub fn legacy() -> Self {
        Negotiated {
            codec: None,
            zstd_level: 1,
            stored_only: true,
            lz4_min_saving: 1,
        }
    }
    pub fn zstd(level: i32) -> Self {
        Negotiated {
            codec: Some(CodecKind::Zstd),
            zstd_level: level.clamp(1, MAX_ZSTD_LEVEL),
            stored_only: false,
            lz4_min_saving: 1,
        }
    }
    pub fn lz4() -> Self {
        Negotiated {
            codec: Some(CodecKind::Lz4),
            zstd_level: 1,
            stored_only: false,
            lz4_min_saving: 1,
        }
    }
}

/// Mutual-capability intersection with the single authoritative strength
/// path: client preference vs server caps, slider -> envelope -> clamped
/// level, `stored_only` carried into the session state. A manual
/// preference the server lacks falls back to legacy stored — preferences
/// themselves are never rewritten by negotiation.
pub fn negotiate(
    client_pref: Option<CodecKind>,
    server_caps: &[CodecKind],
    manual_slider: u32,
    env: &AdaptiveEnvelope,
) -> Negotiated {
    match client_pref {
        Some(k) if server_caps.contains(&k) => Negotiated {
            codec: Some(k),
            zstd_level: policy::effective_zstd_level(manual_slider, env),
            stored_only: env.stored_only,
            lz4_min_saving: policy::lz4_min_saving_for_slider(manual_slider),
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
        Block {
            id: ID_STORED,
            data: payload.to_vec(),
        }
    }
    pub fn was_stored(&self) -> bool {
        self.id == ID_STORED
    }
    pub fn overhead(&self) -> usize {
        1 // discriminator byte
    }
}

/// Encode exactly once (at admission). Stored when: below the size gate,
/// legacy/no negotiated codec, `stored_only` (CPU envelope), or the net
/// saving after the discriminator byte is below the codec threshold
/// (Zstd ≥1 byte; LZ4 ≥ slider-derived minimum). The level is re-clamped
/// here so no caller can exceed the operating ceiling.
pub fn encode_block(payload: &[u8], neg: &Negotiated) -> Result<Block, BlockError> {
    if payload.len() > MAX_BLOCK_OUT {
        return Err(BlockError::TooLarge);
    }
    if payload.len() < MIN_COMPRESS_BLOCK || neg.stored_only {
        return Ok(Block::stored(payload));
    }
    let Some(codec) = neg.codec else {
        return Ok(Block::stored(payload));
    };
    let compressed = match codec {
        CodecKind::Zstd => zstd::bulk::compress(payload, neg.zstd_level.clamp(1, MAX_ZSTD_LEVEL))
            .map_err(|_| BlockError::Corrupt)?,
        CodecKind::Lz4 => lz4_flex::block::compress_prepend_size(payload),
    };
    let id = match codec {
        CodecKind::Zstd => ID_ZSTD,
        CodecKind::Lz4 => ID_LZ4,
    };
    let min_saving = match codec {
        CodecKind::Zstd => 1,
        CodecKind::Lz4 => neg.lz4_min_saving.max(1),
    };
    // Net saving = payload - (compressed + 1 discriminator). Compress
    // only when net >= min_saving.
    let needed = compressed
        .len()
        .saturating_add(1)
        .saturating_add(min_saving);
    if needed > payload.len() {
        return Ok(Block::stored(payload));
    }
    Ok(Block {
        id,
        data: compressed,
    })
}

/// Decode with a hard output cap, gated on negotiation: a compressed
/// block whose codec is not the negotiated codec is rejected
/// (`UnsupportedForNegotiation`) — including any compressed block in a
/// legacy session. Stored blocks are always allowed (they are today's
/// uncompressed behavior). `max_out` is clamped internally to
/// `MAX_BLOCK_OUT` regardless of caller. Oversize/corrupt/truncated
/// inputs are errors — never partial output, never panic.
pub fn decode_block(
    block: &Block,
    neg: &Negotiated,
    max_out: usize,
) -> Result<Vec<u8>, BlockError> {
    let cap = max_out.min(MAX_BLOCK_OUT);
    match block.id {
        ID_STORED => {
            if block.data.len() > cap {
                return Err(BlockError::TooLarge);
            }
            Ok(block.data.clone())
        }
        ID_ZSTD => {
            if neg.codec != Some(CodecKind::Zstd) {
                return Err(BlockError::UnsupportedForNegotiation);
            }
            // Bound the DCtx window (2^15 = 32 KiB) BEFORE decoding so a
            // crafted frame header cannot force large window allocation.
            let mut dec = zstd::bulk::Decompressor::new().map_err(|_| BlockError::Corrupt)?;
            dec.window_log_max(ZSTD_WINDOW_LOG_MAX)
                .map_err(|_| BlockError::Corrupt)?;
            let out = dec
                .decompress(&block.data, cap)
                .map_err(|_| BlockError::Corrupt)?;
            if out.len() > cap {
                return Err(BlockError::TooLarge);
            }
            Ok(out)
        }
        ID_LZ4 => {
            if neg.codec != Some(CodecKind::Lz4) {
                return Err(BlockError::UnsupportedForNegotiation);
            }
            // lz4_flex trusts the prepended size word for allocation:
            // validate it against the cap BEFORE decompressing.
            if block.data.len() < 4 {
                return Err(BlockError::Corrupt);
            }
            let declared =
                u32::from_le_bytes([block.data[0], block.data[1], block.data[2], block.data[3]])
                    as usize;
            if declared > cap {
                return Err(BlockError::TooLarge);
            }
            let out = lz4_flex::block::decompress_size_prepended(&block.data)
                .map_err(|_| BlockError::Corrupt)?;
            if out.len() > cap {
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
        let words: &[&[u8]] = &[
            b"the", b"quick", b"brown", b"fox", b"tunnel", b"packet", b"stream",
        ];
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
            for neg in [Negotiated::zstd(3), Negotiated::zstd(19), Negotiated::lz4()] {
                let b = encode_block(&payload, &neg).unwrap();
                assert_eq!(decode_block(&b, &neg, MAX_BLOCK_OUT).unwrap(), payload);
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
        let env = policy::envelope(10.0, 0.0);
        let neg = negotiate(Some(CodecKind::Zstd), &[CodecKind::Lz4], 50, &env);
        assert_eq!(neg.codec, None);
        let b = encode_block(&text(8192), &neg).unwrap();
        assert!(b.was_stored());
        assert_eq!(
            negotiate(Some(CodecKind::Zstd), &[CodecKind::Zstd], 50, &env).codec,
            Some(CodecKind::Zstd)
        );
    }

    #[test]
    fn negotiation_binds_slider_envelope_and_ceiling() {
        // Fast link: slider 100 must still clamp to level 1.
        let fast = policy::envelope(100.0, 0.0);
        let n = negotiate(Some(CodecKind::Zstd), &[CodecKind::Zstd], 100, &fast);
        assert_eq!(n.zstd_level, 1);
        // Slow link, slider 100: native-revised ceiling 10.
        let slow = policy::envelope(1.0, 0.0);
        let n = negotiate(Some(CodecKind::Zstd), &[CodecKind::Zstd], 100, &slow);
        assert_eq!(n.zstd_level, 10);
        // CPU-hot envelope: stored_only binds at encode time.
        let hot = policy::envelope(1.0, 95.0);
        let n = negotiate(Some(CodecKind::Zstd), &[CodecKind::Zstd], 100, &hot);
        assert!(n.stored_only);
        assert!(encode_block(&text(8192), &n).unwrap().was_stored());
        // Constructor clamp: codec-max requests cannot widen the cap.
        assert_eq!(Negotiated::zstd(19).zstd_level, 10);
        assert_eq!(Negotiated::zstd(0).zstd_level, 1);
        // Hand-built struct bypassing constructors is re-checked at encode.
        let rogue = Negotiated {
            codec: Some(CodecKind::Zstd),
            zstd_level: 19,
            stored_only: true,
            lz4_min_saving: 1,
        };
        assert!(encode_block(&text(8192), &rogue).unwrap().was_stored());
    }

    #[test]
    fn decoder_rejects_unnegotiated_codec() {
        let payload = text(4096);
        let zb = encode_block(&payload, &Negotiated::zstd(3)).unwrap();
        assert!(!zb.was_stored());
        // Legacy session: any compressed block is algorithm confusion.
        assert_eq!(
            decode_block(&zb, &Negotiated::legacy(), MAX_BLOCK_OUT),
            Err(BlockError::UnsupportedForNegotiation)
        );
        // Wrong-codec session likewise.
        assert_eq!(
            decode_block(&zb, &Negotiated::lz4(), MAX_BLOCK_OUT),
            Err(BlockError::UnsupportedForNegotiation)
        );
        // Stored blocks remain legal in every session state.
        let sb = encode_block(&payload, &Negotiated::legacy()).unwrap();
        assert_eq!(
            decode_block(&sb, &Negotiated::legacy(), MAX_BLOCK_OUT).unwrap(),
            payload
        );
        assert_eq!(
            decode_block(&sb, &Negotiated::zstd(3), MAX_BLOCK_OUT).unwrap(),
            payload
        );
    }

    #[test]
    fn decoder_cap_rejects_oversize_zstd() {
        // 64 KiB of zeros compresses tiny but decodes beyond the cap.
        let big = vec![0u8; 64 * 1024];
        let compressed = zstd::bulk::compress(&big, 3).unwrap();
        let b = Block {
            id: ID_ZSTD,
            data: compressed,
        };
        // NOTE: zstd::bulk::decompress reports dst-too-small as a generic
        // stream error, so cap-overflow surfaces as Corrupt (fail-closed
        // either way). A streaming decoder could distinguish; the safety
        // property (rejection, bounded alloc) is what this test pins.
        assert!(matches!(
            decode_block(&b, &Negotiated::zstd(3), MAX_BLOCK_OUT),
            Err(BlockError::TooLarge) | Err(BlockError::Corrupt)
        ));
        // Caller cannot widen the cap beyond MAX_BLOCK_OUT either.
        assert!(matches!(
            decode_block(&b, &Negotiated::zstd(3), 1024 * 1024),
            Err(BlockError::TooLarge) | Err(BlockError::Corrupt)
        ));
    }

    #[test]
    fn decoder_rejects_oversized_window_frame() {
        use std::io::Write;
        // Stream-encode 256 KiB with a 1 MiB window descriptor: the
        // frame's declared window exceeds ZSTD_WINDOW_LOG_MAX (32 KiB),
        // so decode must fail before allocating that window.
        let data = vec![0u8; 256 * 1024];
        let mut enc = zstd::stream::Encoder::new(Vec::new(), 3).unwrap();
        enc.window_log(20).unwrap();
        enc.write_all(&data).unwrap();
        let compressed = enc.finish().unwrap();
        let b = Block {
            id: ID_ZSTD,
            data: compressed,
        };
        assert!(matches!(
            decode_block(&b, &Negotiated::zstd(3), MAX_BLOCK_OUT),
            Err(BlockError::TooLarge) | Err(BlockError::Corrupt)
        ));
    }

    #[test]
    fn decoder_cap_rejects_huge_declared_lz4_size() {
        let mut data = Vec::new();
        data.extend_from_slice(&((256 * 1024) as u32).to_le_bytes());
        data.extend_from_slice(b"junkjunk");
        let b = Block { id: ID_LZ4, data };
        assert_eq!(
            decode_block(&b, &Negotiated::lz4(), MAX_BLOCK_OUT),
            Err(BlockError::TooLarge)
        );
    }

    #[test]
    fn corrupt_and_truncated_error_not_panic() {
        let neg = Negotiated::zstd(3);
        let mut b = encode_block(&text(4096), &neg).unwrap();
        assert!(!b.was_stored());
        b.data.truncate(10);
        assert_eq!(
            decode_block(&b, &neg, MAX_BLOCK_OUT),
            Err(BlockError::Corrupt)
        );
        let bad = Block {
            id: 9,
            data: vec![1, 2, 3],
        };
        assert_eq!(
            decode_block(&bad, &neg, MAX_BLOCK_OUT),
            Err(BlockError::UnknownCodec(9))
        );
        let bad2 = Block {
            id: ID_LZ4,
            data: vec![1, 2],
        };
        assert_eq!(
            decode_block(&bad2, &Negotiated::lz4(), MAX_BLOCK_OUT),
            Err(BlockError::Corrupt)
        );
    }

    #[test]
    fn replay_is_byte_identical_and_decodes_purely() {
        // Determinism is an in-process property of the current pins; it
        // is NOT load-bearing for replay (Track E P2-2). Production
        // replay must resend the STORED block from the replay map, which
        // the next test exercises.
        let neg = Negotiated::zstd(7);
        let payload = text(8192);
        let b1 = encode_block(&payload, &neg).unwrap();
        let b2 = encode_block(&payload, &neg).unwrap();
        assert_eq!(
            b1, b2,
            "deterministic under current pins: {}",
            "replay safety comes from storage, below"
        );
        assert_eq!(decode_block(&b1, &neg, MAX_BLOCK_OUT).unwrap(), payload);
        assert_eq!(decode_block(&b1, &neg, MAX_BLOCK_OUT).unwrap(), payload);
    }

    #[test]
    fn stored_block_replay_needs_no_reencode() {
        // Simulate admission-then-replay-map: bytes encoded ONCE are
        // stored; a later "replay" retrieves the identical stored Block
        // (no re-encode, so even a changed envelope cannot alter them).
        let neg = Negotiated::zstd(7);
        let payload = text(8192);
        let admitted = encode_block(&payload, &neg).unwrap();
        let replay_map: Vec<Block> = vec![admitted.clone()];
        let resent = &replay_map[0];
        assert_eq!(resent, &admitted);
        assert_eq!(decode_block(resent, &neg, MAX_BLOCK_OUT).unwrap(), payload);
    }

    #[test]
    fn independent_blocks_no_dictionary() {
        // Decode block 2 without ever having decoded block 1.
        let neg = Negotiated::lz4();
        let p1 = text(4096);
        let p2 = random_bytes(2048, 99);
        let _b1 = encode_block(&p1, &neg).unwrap();
        let b2 = encode_block(&p2, &neg).unwrap();
        assert_eq!(decode_block(&b2, &neg, MAX_BLOCK_OUT).unwrap(), p2);
    }
}
