//! Per-direction telemetry (E70 owner §10). Counting rules are the point:
//! logical bytes counted ONCE at admission; encoded bytes counted once at
//! compression; replay retransmission never recounts (it is neither).

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BypassReason {
    #[default]
    None,
    TooSmall,
    Incompressible,
    LegacyOrCpu,
}

#[derive(Debug, Default)]
pub struct DirectionStats {
    pub original_bytes: u64, // logical application bytes (admission)
    pub encoded_bytes: u64,  // encoded DATA bytes (compressed or stored payload)
    pub metadata_bytes: u64, // discriminator/framing overhead
    pub comp_ns: u64,
    pub decomp_ns: u64,
    pub bypass_too_small: u64,
    pub bypass_incompressible: u64,
    pub bypass_legacy_or_cpu: u64,
    pub blocks: u64,
}

impl DirectionStats {
    /// Count one block exactly once, at admission + encode. Replay calls
    /// `record_replay` (a no-op for counters) instead — by construction.
    pub fn record_block(
        &mut self,
        original_len: usize,
        encoded_len: usize,
        metadata_len: usize,
        bypass: BypassReason,
        comp_ns: u64,
    ) {
        self.original_bytes += original_len as u64;
        self.encoded_bytes += encoded_len as u64;
        self.metadata_bytes += metadata_len as u64;
        self.comp_ns += comp_ns;
        self.blocks += 1;
        match bypass {
            BypassReason::TooSmall => self.bypass_too_small += 1,
            BypassReason::Incompressible => self.bypass_incompressible += 1,
            BypassReason::LegacyOrCpu => self.bypass_legacy_or_cpu += 1,
            BypassReason::None => {}
        }
    }

    /// Admission-path counter (Track E P2-3): lengths are DERIVED from
    /// the encoded Block by construction (`block.data.len()` includes
    /// any codec-internal size word; overhead is the discriminator), so
    /// a caller cannot overstate savings by passing synthetic lengths.
    /// Production admission must count through this entry, exactly once.
    pub fn record_admitted_block(
        &mut self,
        original_len: usize,
        block: &crate::Block,
        bypass: BypassReason,
        comp_ns: u64,
    ) {
        self.record_block(
            original_len,
            block.data.len(),
            block.overhead(),
            bypass,
            comp_ns,
        );
    }

    /// A replayed block changes NO counter (encoded bytes were counted at
    /// first admission; physical retransmission cost is a carrier-level
    /// metric, deliberately not conflated with logical savings).
    pub fn record_replay(&mut self, _encoded_len: usize) {}

    pub fn record_decompress(&mut self, ns: u64) {
        self.decomp_ns += ns;
    }

    pub fn bytes_saved(&self) -> i64 {
        self.original_bytes as i64 - self.encoded_bytes as i64 - self.metadata_bytes as i64
    }

    pub fn ratio(&self) -> f64 {
        if self.original_bytes == 0 {
            1.0
        } else {
            self.encoded_bytes as f64 / self.original_bytes as f64
        }
    }

    pub fn savings_pct(&self) -> f64 {
        if self.original_bytes == 0 {
            0.0
        } else {
            100.0 * self.bytes_saved() as f64 / self.original_bytes as f64
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replay_never_double_counts() {
        let mut s = DirectionStats::default();
        s.record_block(4096, 1000, 1, BypassReason::None, 5000);
        s.record_replay(1000);
        s.record_replay(1000);
        assert_eq!(s.original_bytes, 4096);
        assert_eq!(s.encoded_bytes, 1000);
        assert_eq!(s.blocks, 1);
        assert_eq!(s.bytes_saved(), 4096 - 1000 - 1);
    }

    #[test]
    fn bypass_reasons_counted_separately() {
        let mut s = DirectionStats::default();
        s.record_block(100, 100, 1, BypassReason::TooSmall, 0);
        s.record_block(4096, 4096, 1, BypassReason::Incompressible, 10);
        s.record_block(4096, 4096, 1, BypassReason::LegacyOrCpu, 0);
        assert_eq!(
            (
                s.bypass_too_small,
                s.bypass_incompressible,
                s.bypass_legacy_or_cpu
            ),
            (1, 1, 1)
        );
        assert!(
            s.bytes_saved() < 0,
            "stored blocks cost the discriminator byte"
        );
    }

    #[test]
    fn admitted_block_counts_are_derived_from_the_block() {
        let mut s = DirectionStats::default();
        let stored = crate::Block::stored(&[7u8; 100]);
        s.record_admitted_block(100, &stored, BypassReason::TooSmall, 0);
        assert_eq!(s.original_bytes, 100);
        assert_eq!(s.encoded_bytes, 100, "data.len() by construction");
        assert_eq!(
            s.metadata_bytes, 1,
            "discriminator overhead by construction"
        );
        assert_eq!(s.bytes_saved(), -1);
        s.record_replay(100);
        assert_eq!(s.blocks, 1, "replay of the stored block recounts nothing");
    }
}
