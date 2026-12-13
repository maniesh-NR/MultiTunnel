//! Production tunnel compression (E72, D42/D43): negotiated-only,
//! per-block independent codecs with stored bypass and strict decoder
//! bounds. Wire design: checkpoint-72 02-design/DESIGN.md.

use std::fmt;
use std::io::{Cursor, Read, Seek, Write};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::frame::MAX_PAYLOAD;

/// Hard decoder cap for one block (= mt-bond MAX_PAYLOAD).
pub const MAX_BLOCK_OUT: usize = MAX_PAYLOAD;
/// Blocks smaller than this are always stored (framing cannot pay off).
pub const MIN_COMPRESS_BLOCK: usize = 256;
/// Zstandard operating ceiling at protocol block sizes (E71 native
/// revision of the E70 ceiling 13; enforced at encode time).
pub const MAX_ZSTD_LEVEL: i32 = 10;
/// LZ4 Frame operating ceiling (Q8 provisional; C HC path is 2..=12,
/// we operate 0..=9 through the lz4 crate).
pub const MAX_LZ4_LEVEL: u8 = 9;
/// Zstd decoder window ceiling: 2^15 = 32 KiB = 2 x MAX_BLOCK_OUT.
pub const ZSTD_WINDOW_LOG_MAX: u32 = 15;

pub const ID_STORED: u8 = 0;
pub const ID_ZSTD: u8 = 1;
pub const ID_LZ4: u8 = 2;

/// A production-approved codec. Wire ids are stable protocol constants.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CodecKind {
    Zstd,
    Lz4,
}

impl CodecKind {
    pub fn wire_id(self) -> u8 {
        match self {
            CodecKind::Zstd => ID_ZSTD,
            CodecKind::Lz4 => ID_LZ4,
        }
    }
    pub fn from_wire_id(id: u8) -> Option<Self> {
        match id {
            ID_ZSTD => Some(CodecKind::Zstd),
            ID_LZ4 => Some(CodecKind::Lz4),
            _ => None,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            CodecKind::Zstd => "zstd",
            CodecKind::Lz4 => "lz4",
        }
    }
    pub fn min_level(self) -> u8 {
        match self {
            CodecKind::Zstd => 1,
            CodecKind::Lz4 => 0,
        }
    }
    pub fn max_level(self) -> u8 {
        match self {
            CodecKind::Zstd => MAX_ZSTD_LEVEL as u8,
            CodecKind::Lz4 => MAX_LZ4_LEVEL,
        }
    }
    /// Clamp a requested level into this codec's operating range.
    pub fn clamp_level(self, level: u8) -> u8 {
        level.clamp(self.min_level(), self.max_level())
    }
    /// Adaptive-mode starting level (sender-local; adapted per block).
    pub fn adaptive_init_level(self, max_level: u8) -> u8 {
        let start = match self {
            CodecKind::Zstd => 3,
            CodecKind::Lz4 => 2,
        };
        self.clamp_level(start.min(self.clamp_level(max_level)))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockError {
    TooLarge,
    Corrupt,
    UnknownCodec(u8),
    UnsupportedForNegotiation,
}

impl fmt::Display for BlockError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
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

/// One direction's negotiated compression configuration (immutable once
/// installed in a session snapshot). `max_level`/`init_level` are raw
/// codec levels (zstd 1..=10; lz4 0..=9, where 0-1 = fast, 2+ = HC).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DirCfg {
    pub codec: Option<CodecKind>,
    pub max_level: u8,
    pub init_level: u8,
    pub stored_only: bool,
    pub lz4_min_saving: u16,
}

impl DirCfg {
    pub fn legacy() -> Self {
        DirCfg {
            codec: None,
            max_level: 1,
            init_level: 1,
            stored_only: true,
            lz4_min_saving: 1,
        }
    }
    pub fn new(
        codec: Option<CodecKind>,
        max_level: u8,
        init_level: u8,
        stored_only: bool,
        lz4_min_saving: u16,
    ) -> Self {
        match codec {
            Some(k) => {
                let max = k.clamp_level(max_level);
                DirCfg {
                    codec,
                    max_level: max,
                    init_level: init_level.clamp(k.min_level(), max),
                    stored_only,
                    lz4_min_saving: lz4_min_saving.clamp(1, 1024),
                }
            }
            None => DirCfg::legacy(),
        }
    }
    /// Effective level for one block: absolute codec ceiling AND this
    /// direction's negotiated ceiling both bind here, so no caller (or
    /// hand-built DirCfg) can widen the envelope at encode time.
    pub fn effective_level(&self, requested: u8) -> u8 {
        match self.codec {
            Some(k) => k.clamp_level(requested).min(k.clamp_level(self.max_level)),
            None => 1,
        }
    }
}

/// Negotiated capabilities for one bond (immutable snapshot per session).
/// `up` = client->server, `down` = server->client.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Negotiated {
    pub up: DirCfg,
    pub down: DirCfg,
    /// Sender-local adaptation enabled (client request; manual never
    /// adapts on either end).
    pub adaptive: bool,
}

impl Negotiated {
    pub fn legacy() -> Self {
        Negotiated {
            up: DirCfg::legacy(),
            down: DirCfg::legacy(),
            adaptive: false,
        }
    }
    pub fn send_dir(&self, is_server: bool) -> DirCfg {
        if is_server {
            self.down
        } else {
            self.up
        }
    }
    pub fn recv_dir(&self, is_server: bool) -> DirCfg {
        if is_server {
            self.up
        } else {
            self.down
        }
    }
    pub fn codec(&self) -> Option<CodecKind> {
        self.up.codec
    }
}

/// Bond-level compression state (Endpoint-owned, mutex-guarded).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BondCompression {
    #[default]
    NotOffered,
    Pending,
    Negotiated(Negotiated),
    /// Terminal for this bond: server declined / legacy peer (reason code).
    Unsupported(u8),
}

impl BondCompression {
    pub const REASON_DISABLED: u8 = 1;
    pub const REASON_NO_COMMON: u8 = 2;
    pub const REASON_BAD_VERSION: u8 = 3;
    pub const REASON_LEGACY_ECHO: u8 = 4;

    pub fn negotiated(&self) -> Option<Negotiated> {
        match self {
            BondCompression::Negotiated(n) => Some(*n),
            _ => None,
        }
    }
    pub fn is_pending(&self) -> bool {
        matches!(self, BondCompression::Pending)
    }
    pub fn is_terminal(&self) -> bool {
        matches!(self, BondCompression::Unsupported(_))
    }
}

/// Client compression request (from persisted settings).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CompressionRequest {
    pub enabled: bool,
    pub pref: Option<CodecKind>,
    pub adaptive: bool,
    pub slider: u8,
}

impl CompressionRequest {
    pub const OFF: CompressionRequest = CompressionRequest {
        enabled: false,
        pref: None,
        adaptive: true,
        slider: 50,
    };
}

/// Server operator permission (daemon `--compression`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ServerCaps {
    pub zstd: bool,
    pub lz4: bool,
}

impl ServerCaps {
    pub fn enabled(&self) -> bool {
        self.zstd || self.lz4
    }
    pub fn has(&self, k: CodecKind) -> bool {
        match k {
            CodecKind::Zstd => self.zstd,
            CodecKind::Lz4 => self.lz4,
        }
    }
}

/// Parse the daemon `--compression` value: off|auto|zstd|lz4.
pub fn parse_server_caps(value: &str) -> Option<ServerCaps> {
    match value.trim() {
        "off" => Some(ServerCaps::default()),
        "auto" => Some(ServerCaps {
            zstd: true,
            lz4: true,
        }),
        "zstd" => Some(ServerCaps {
            zstd: true,
            lz4: false,
        }),
        "lz4" => Some(ServerCaps {
            zstd: false,
            lz4: true,
        }),
        _ => None,
    }
}
/// Normalized slider -> Zstandard level (E71 native ladder; top band
/// maps to the operating cap 10, never the codec maximum).
pub fn zstd_level_for_slider(slider: u32) -> i32 {
    match slider.min(100) {
        0..=24 => 1,
        25..=44 => 3,
        45..=64 => 7,
        _ => 10,
    }
}

/// Normalized slider -> LZ4 Frame level (provisional ladder, refined by
/// the E72 production-path benchmark): C dispatch is 0-1 fast, 2-12 HC.
pub fn lz4_level_for_slider(slider: u32) -> u8 {
    match slider.min(100) {
        0..=24 => 1,
        25..=44 => 2,
        45..=64 => 4,
        65..=84 => 7,
        _ => 9,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AdaptiveEnvelope {
    pub max_zstd_level: i32,
    pub stored_only: bool,
}

/// Ceiling by measured link rate and CPU pressure (E70 §4, E71 caps).
/// Non-finite telemetry fails CLOSED (stored-only).
pub fn envelope(link_mbps: f64, cpu_pct: f64) -> AdaptiveEnvelope {
    if !link_mbps.is_finite() || !cpu_pct.is_finite() {
        return AdaptiveEnvelope {
            max_zstd_level: 1,
            stored_only: true,
        };
    }
    let cpu_pct = cpu_pct.max(0.0);
    let link_mbps = link_mbps.max(0.0);
    if cpu_pct >= 85.0 {
        return AdaptiveEnvelope {
            max_zstd_level: 1,
            stored_only: true,
        };
    }
    let mut cap = if link_mbps >= 50.0 {
        1
    } else if link_mbps >= 2.0 {
        7
    } else {
        10
    };
    if cpu_pct >= 70.0 {
        cap = cap.min(3);
    }
    AdaptiveEnvelope {
        max_zstd_level: cap,
        stored_only: false,
    }
}

pub const CAP_ZSTD: u8 = 1 << 0;
pub const CAP_LZ4: u8 = 1 << 1;

/// E74: sentinel carried in `Offer.rate_bps` while the client has not
/// measured any inbound goodput yet. u64::MAX is unambiguous (a real
/// measured rate is many orders below) and needs NO wire change:
/// pre-E74 servers convert the field to Mbps and band it, and
/// u64::MAX lands in the >= 50 Mbps band (ceiling 1) — the same
/// conservative low-cost startup this fix gives new servers, so
/// mixed-version pairs converge.
pub const RATE_UNKNOWN: u64 = u64::MAX;

/// E74 adaptive startup: map the sweeper's aggregate measurement to the
/// rate carried in the next offer. `last_measured` uses 0 = none.
/// Returns `(rate_to_send, new_last_measured)`:
/// - aggregate > 0            -> send it, record it (measured).
/// - aggregate == 0, prior >0 -> send the stale last measurement
///   (idle link must not flip the envelope to the slow band).
/// - aggregate == 0, none yet -> send RATE_UNKNOWN (server starts
///   low-cost; 0 keeps its documented measured-zero/slow-band meaning
///   for pre-E74 clients, whose per-carrier report field can be 0).
pub fn next_offer_rate(aggregate_bps: u64, last_measured: u64) -> (u64, u64) {
    if aggregate_bps > 0 {
        (aggregate_bps, aggregate_bps)
    } else if last_measured > 0 {
        (last_measured, last_measured)
    } else {
        (RATE_UNKNOWN, 0)
    }
}

/// Client offer carried in PING trailing bytes (offset >= 16).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Offer {
    pub pref: Option<CodecKind>,
    pub caps_mask: u8,
    pub adaptive: bool,
    pub slider: u8,
    pub zstd_ceil: u8,
    pub lz4_ceil: u8,
    pub lz4_min_saving: u16,
    pub rate_bps: u64,
}

pub fn build_offer(req: &CompressionRequest, rate_bps: u64) -> Offer {
    let slider = req.slider.min(100);
    let (zstd_ceil, lz4_ceil) = if req.adaptive {
        (MAX_ZSTD_LEVEL as u8, MAX_LZ4_LEVEL)
    } else {
        (
            zstd_level_for_slider(slider as u32) as u8,
            lz4_level_for_slider(slider as u32),
        )
    };
    Offer {
        pref: req.pref,
        caps_mask: CAP_ZSTD | CAP_LZ4,
        adaptive: req.adaptive,
        slider,
        zstd_ceil,
        lz4_ceil,
        lz4_min_saving: 1,
        rate_bps,
    }
}

/// Parsed ACCEPT body (server -> client, modified PONG echo only).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AcceptBody {
    pub codec_up: u8,
    pub codec_down: u8,
    pub level_up: u8,
    pub level_down: u8,
    pub stored_up: u8,
    pub stored_down: u8,
    pub lz4_min_saving: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PingExt {
    Offer(Offer),
    Accept(AcceptBody),
    Decline(u8),
    UnsupportedVersion,
}

const EXT_MAGIC: &[u8; 4] = b"MTC1";
const EXT_VER: u8 = 1;
const TAG_OFFER: u8 = 1;
const TAG_ACCEPT: u8 = 2;
const TAG_DECLINE: u8 = 3;

fn ext_header(tag: u8) -> Vec<u8> {
    let mut v = Vec::with_capacity(6);
    v.extend_from_slice(EXT_MAGIC);
    v.push(tag);
    v.push(EXT_VER);
    v
}

pub fn offer_ext_bytes(offer: &Offer) -> Vec<u8> {
    let mut v = ext_header(TAG_OFFER);
    v.push(offer.pref.map_or(0, |k| k.wire_id()));
    v.push(offer.caps_mask);
    v.push(u8::from(offer.adaptive));
    v.push(offer.slider);
    v.push(offer.zstd_ceil);
    v.push(offer.lz4_ceil);
    v.extend_from_slice(&offer.lz4_min_saving.to_le_bytes());
    // E73 review fix (P1-1): the aggregate-rate envelope correction
    // needs `rate_bps` ON the wire in the ext body — the PING report
    // field (payload[8..16]) carries only the per-carrier rate.
    // Trailing body bytes are ignored by pre-fix parsers (they read
    // the first 8 body bytes only), so this stays wire-compatible in
    // both directions; no EXT_VER bump.
    v.extend_from_slice(&offer.rate_bps.to_le_bytes());
    v
}

pub fn accept_ext_bytes(neg: &Negotiated) -> Vec<u8> {
    let mut v = ext_header(TAG_ACCEPT);
    v.push(0); // status
    v.push(neg.up.codec.map_or(0, |k| k.wire_id()));
    v.push(neg.down.codec.map_or(0, |k| k.wire_id()));
    v.push(neg.up.max_level);
    v.push(neg.down.max_level);
    v.push(u8::from(neg.up.stored_only));
    v.push(u8::from(neg.down.stored_only));
    v.extend_from_slice(&neg.up.lz4_min_saving.to_le_bytes());
    v
}

pub fn decline_ext_bytes(reason: u8) -> Vec<u8> {
    let mut v = ext_header(TAG_DECLINE);
    v.push(reason);
    v
}

/// Parse trailing PING/PONG extension bytes. ANY malformed/unknown ext
/// returns None (legacy treatment) — never an error: an optional
/// feature must not break a session.
pub fn parse_ping_ext(payload: &[u8]) -> Option<PingExt> {
    if payload.len() < 22 || &payload[16..20] != EXT_MAGIC {
        return None;
    }
    let tag = payload[20];
    if payload[21] != EXT_VER {
        return Some(PingExt::UnsupportedVersion);
    }
    let body = &payload[22..];
    match tag {
        TAG_OFFER => {
            if body.len() < 8 {
                return None;
            }
            let pref = match body[0] {
                0 => None,
                id => Some(CodecKind::from_wire_id(id)?),
            };
            if body[2] > 1 || body[3] > 100 {
                return None;
            }
            if !(1..=10).contains(&body[4]) || body[5] > MAX_LZ4_LEVEL {
                return None;
            }
            // E73 review fix (P1-1): prefer the aggregate rate in the
            // ext body (bytes 8..16, post-fix clients); pre-fix clients
            // have an 8-byte body and only the per-carrier report field
            // at payload[8..16] — fall back to it.
            let rate_bps = if body.len() >= 16 {
                u64::from_le_bytes(body[8..16].try_into().ok()?)
            } else {
                u64::from_le_bytes(payload[8..16].try_into().ok()?)
            };
            Some(PingExt::Offer(Offer {
                pref,
                caps_mask: body[1],
                adaptive: body[2] == 1,
                slider: body[3],
                zstd_ceil: body[4],
                lz4_ceil: body[5],
                lz4_min_saving: u16::from_le_bytes([body[6], body[7]]),
                rate_bps,
            }))
        }
        TAG_ACCEPT => {
            if body.len() < 9 || body[0] != 0 {
                return None;
            }
            if body[1] > 2 || body[2] > 2 || body[5] > 1 || body[6] > 1 {
                return None;
            }
            Some(PingExt::Accept(AcceptBody {
                codec_up: body[1],
                codec_down: body[2],
                level_up: body[3],
                level_down: body[4],
                stored_up: body[5],
                stored_down: body[6],
                lz4_min_saving: u16::from_le_bytes([body[7], body[8]]),
            }))
        }
        TAG_DECLINE => {
            if body.is_empty() {
                return None;
            }
            Some(PingExt::Decline(body[0]))
        }
        _ => None,
    }
}

/// Server-side negotiation: mutual-capability intersection. Err carries
/// the DECLINE reason code. Preferences are never rewritten here —
/// refusal leaves the client's request intact for status display.
pub fn server_negotiate(offer: &Offer, caps: &ServerCaps) -> Result<Negotiated, u8> {
    if !caps.enabled() {
        return Err(BondCompression::REASON_DISABLED);
    }
    let client_has = |k: CodecKind| match k {
        CodecKind::Zstd => offer.caps_mask & CAP_ZSTD != 0,
        CodecKind::Lz4 => offer.caps_mask & CAP_LZ4 != 0,
    };
    let codec = match offer.pref {
        Some(k) => {
            if caps.has(k) && client_has(k) {
                k
            } else {
                return Err(BondCompression::REASON_NO_COMMON);
            }
        }
        None => {
            if caps.has(CodecKind::Zstd) && client_has(CodecKind::Zstd) {
                CodecKind::Zstd
            } else if caps.has(CodecKind::Lz4) && client_has(CodecKind::Lz4) {
                CodecKind::Lz4
            } else {
                return Err(BondCompression::REASON_NO_COMMON);
            }
        }
    };
    let (max_level, init_level, stored_only) = if offer.adaptive {
        // E73 Track C (envelope correction): `offer.rate_bps` is the
        // client's AGGREGATE measured inbound goodput (bytes/s summed
        // across carriers by the sweeper; the first offer rides a
        // sweeper ping, never the rate-0 verify ping). It is a
        // measured-goodput proxy — a lower bound on delivered
        // throughput, NEVER an estimate of physical link capacity —
        // and is used only to pick the initial zstd ceiling band.
        // rate_bps == 0 means "measured zero / nothing flowed"
        // (pre-E74 clients only; E74 clients send RATE_UNKNOWN while
        // unmeasured): documented handling maps 0 to the slow-link
        // band (ceiling 10), NOT a claim that the link is slow.
        // CPU pressure is not measurable at negotiation
        // time and is deliberately NOT fabricated (0.0 = unknown): CPU
        // bounds are enforced sender-locally by AdaptiveState latency
        // stepping inside these ceilings, on each direction
        // independently. The LZ4 ceiling is not rate-reduced here
        // (its HC encode cost is likewise bounded sender-locally);
        // `stored_only` from the envelope still applies to both.
        // E74: RATE_UNKNOWN (client has not measured anything yet) maps
        // explicitly to the top band (ceiling 1) — a conservative
        // LOW-COST startup until meaningful rate/processing
        // measurements exist. 1e12 Mbps, not INFINITY: the envelope
        // fails closed on non-finite input. rate_bps == 0 stays the
        // documented measured-zero/slow-band case (pre-E74 clients'
        // report field can be 0).
        let link_mbps = if offer.rate_bps == RATE_UNKNOWN {
            1e12
        } else {
            offer.rate_bps as f64 * 8.0 / 1_000_000.0
        };
        let env = envelope(link_mbps, 0.0);
        let max = match codec {
            CodecKind::Zstd => (env.max_zstd_level as u8).clamp(1, MAX_ZSTD_LEVEL as u8),
            CodecKind::Lz4 => MAX_LZ4_LEVEL,
        };
        (max, codec.adaptive_init_level(max), env.stored_only)
    } else {
        let max = match codec {
            CodecKind::Zstd => CodecKind::Zstd.clamp_level(offer.zstd_ceil),
            CodecKind::Lz4 => CodecKind::Lz4.clamp_level(offer.lz4_ceil),
        };
        (max, max, false)
    };
    let dir = DirCfg::new(
        Some(codec),
        max_level,
        init_level,
        stored_only,
        offer.lz4_min_saving,
    );
    Ok(Negotiated {
        up: dir,
        down: dir,
        adaptive: offer.adaptive,
    })
}

/// Client-side ACCEPT validation: codec must be within the offered caps
/// (and the requested preference), levels within the offered ceilings
/// and absolute caps. Anything else is ignored (legacy), never fatal.
pub fn validate_accept(offer: &Offer, body: &AcceptBody, adaptive: bool) -> Option<Negotiated> {
    let up = CodecKind::from_wire_id(body.codec_up)?;
    let down = CodecKind::from_wire_id(body.codec_down)?;
    if up != down {
        return None;
    }
    if let Some(pref) = offer.pref {
        if pref != up {
            return None;
        }
    }
    let in_caps = match up {
        CodecKind::Zstd => offer.caps_mask & CAP_ZSTD != 0,
        CodecKind::Lz4 => offer.caps_mask & CAP_LZ4 != 0,
    };
    if !in_caps || body.lz4_min_saving > 1024 {
        return None;
    }
    let ceil = match up {
        CodecKind::Zstd => offer.zstd_ceil,
        CodecKind::Lz4 => offer.lz4_ceil,
    };
    for level in [body.level_up, body.level_down] {
        if level < up.min_level() || level > ceil || level > up.max_level() {
            return None;
        }
    }
    let mk = |level: u8, stored: u8| {
        let init = if adaptive {
            up.adaptive_init_level(level)
        } else {
            level
        };
        DirCfg::new(Some(up), level, init, stored == 1, body.lz4_min_saving)
    };
    Some(Negotiated {
        up: mk(body.level_up, body.stored_up),
        down: mk(body.level_down, body.stored_down),
        adaptive,
    })
}

const BIND_MAGIC: &[u8; 4] = b"MTB1";

/// OPEN-payload bind tag (trailing bytes; legacy peers ignore them).
pub fn build_open_bind(up: &DirCfg) -> Vec<u8> {
    let mut v = Vec::with_capacity(6);
    v.extend_from_slice(BIND_MAGIC);
    v.push(up.codec.map_or(0, |k| k.wire_id()));
    v.push(up.max_level);
    v
}

/// Parse an OPEN bind tag at `target_len`. Returns (codec_id, level).
pub fn parse_open_bind(payload: &[u8], target_len: usize) -> Option<(u8, u8)> {
    let rest = payload.get(target_len..)?;
    if rest.len() < 6 || &rest[..4] != BIND_MAGIC {
        return None;
    }
    Some((rest[4], rest[5]))
}
/// One independently decodable block (discriminator + codec bytes).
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
        1
    }
}

fn encode_lz4_frame(payload: &[u8], level: u8) -> Result<Vec<u8>, BlockError> {
    let mut enc = lz4::EncoderBuilder::new()
        .level(u32::from(level))
        .build(Vec::new())
        .map_err(|_| BlockError::Corrupt)?;
    enc.write_all(payload).map_err(|_| BlockError::Corrupt)?;
    let (bytes, result) = enc.finish();
    result.map_err(|_| BlockError::Corrupt)?;
    Ok(bytes)
}

/// Encode exactly once (at admission). Stored when: below the size gate,
/// no negotiated codec, `stored_only`, or net saving after the
/// discriminator is below the codec threshold. Level re-clamped here.
pub fn encode_block(payload: &[u8], dir: &DirCfg, level: u8) -> Result<Block, BlockError> {
    if payload.len() > MAX_BLOCK_OUT {
        return Err(BlockError::TooLarge);
    }
    let Some(codec) = dir.codec else {
        return Ok(Block::stored(payload));
    };
    if payload.len() < MIN_COMPRESS_BLOCK || dir.stored_only {
        return Ok(Block::stored(payload));
    }
    let lvl = dir.effective_level(level);
    let compressed = match codec {
        CodecKind::Zstd => {
            zstd::bulk::compress(payload, i32::from(lvl)).map_err(|_| BlockError::Corrupt)?
        }
        CodecKind::Lz4 => encode_lz4_frame(payload, lvl)?,
    };
    let min_saving = match codec {
        CodecKind::Zstd => 1usize,
        CodecKind::Lz4 => usize::from(dir.lz4_min_saving.max(1)),
    };
    let needed = compressed
        .len()
        .saturating_add(1)
        .saturating_add(min_saving);
    if needed > payload.len() {
        return Ok(Block::stored(payload));
    }
    Ok(Block {
        id: codec.wire_id(),
        data: compressed,
    })
}

/// Wire payload for one DATA frame: legacy directions (codec None) emit
/// the payload verbatim (no discriminator); negotiated directions emit
/// [id][block].
pub fn encode_wire_payload(payload: &[u8], dir: &DirCfg, level: u8) -> Result<Vec<u8>, BlockError> {
    if dir.codec.is_none() {
        return Ok(payload.to_vec());
    }
    let block = encode_block(payload, dir, level)?;
    let mut out = Vec::with_capacity(block.data.len() + 1);
    out.push(block.id);
    out.extend_from_slice(&block.data);
    Ok(out)
}

fn decode_zstd_frame(data: &[u8], cap: usize) -> Result<Vec<u8>, BlockError> {
    if data.is_empty() {
        return Err(BlockError::Corrupt);
    }
    let mut dec = zstd::stream::Decoder::new(Cursor::new(data))
        .map_err(|_| BlockError::Corrupt)?
        .single_frame();
    dec.window_log_max(ZSTD_WINDOW_LOG_MAX)
        .map_err(|_| BlockError::Corrupt)?;
    let mut out = Vec::new();
    dec.by_ref()
        .take(cap as u64 + 1)
        .read_to_end(&mut out)
        .map_err(|_| BlockError::Corrupt)?;
    if out.len() > cap {
        return Err(BlockError::TooLarge);
    }
    let mut reader = dec.finish();
    let pos = reader.stream_position().map_err(|_| BlockError::Corrupt)?;
    if pos != data.len() as u64 {
        return Err(BlockError::Corrupt);
    }
    Ok(out)
}

/// LZ4 Frame pre-validation BEFORE the C decoder allocates scratch from
/// the header: magic, FLG version, BD block-max-size code <= 4 (64 KiB),
/// declared content size (when flagged) <= cap.
fn lz4_frame_precheck(data: &[u8], cap: usize) -> Result<(), BlockError> {
    if data.len() < 7 {
        return Err(BlockError::Corrupt);
    }
    if data[..4] != [0x04, 0x22, 0x4D, 0x18] {
        return Err(BlockError::Corrupt);
    }
    let flg = data[4];
    if flg >> 6 != 1 {
        return Err(BlockError::Corrupt);
    }
    let bd_code = (data[5] >> 4) & 0x7;
    if bd_code == 0 {
        return Err(BlockError::Corrupt);
    }
    if bd_code > 4 {
        return Err(BlockError::TooLarge);
    }
    if flg & 0x08 != 0 {
        // Content-size flag: 8-byte LE size follows BD.
        if data.len() < 15 {
            return Err(BlockError::Corrupt);
        }
        let declared = u64::from_le_bytes(data[6..14].try_into().expect("8 bytes"));
        if declared > cap as u64 {
            return Err(BlockError::TooLarge);
        }
    }
    Ok(())
}

fn decode_lz4_frame(data: &[u8], cap: usize) -> Result<Vec<u8>, BlockError> {
    lz4_frame_precheck(data, cap)?;
    let mut dec = lz4::Decoder::new(Cursor::new(data)).map_err(|_| BlockError::Corrupt)?;
    let mut out = Vec::new();
    dec.by_ref()
        .take(cap as u64 + 1)
        .read_to_end(&mut out)
        .map_err(|_| BlockError::Corrupt)?;
    if out.len() > cap {
        return Err(BlockError::TooLarge);
    }
    let (reader, result) = dec.finish();
    result.map_err(|_| BlockError::Corrupt)?;
    if reader.position() != data.len() as u64 {
        return Err(BlockError::Corrupt);
    }
    Ok(out)
}

/// Decode with a hard output cap, gated on negotiation: a compressed
/// block whose codec is not the expected negotiated codec is rejected.
/// `max_out` is clamped internally to MAX_BLOCK_OUT regardless of caller.
pub fn decode_block(
    block: &Block,
    expected: Option<CodecKind>,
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
            if expected != Some(CodecKind::Zstd) {
                return Err(BlockError::UnsupportedForNegotiation);
            }
            decode_zstd_frame(&block.data, cap)
        }
        ID_LZ4 => {
            if expected != Some(CodecKind::Lz4) {
                return Err(BlockError::UnsupportedForNegotiation);
            }
            decode_lz4_frame(&block.data, cap)
        }
        other => Err(BlockError::UnknownCodec(other)),
    }
}

/// Decode one DATA wire payload. `expected == None` (legacy direction)
/// returns the payload untouched; negotiated directions require the
/// discriminator (empty payload is malformed, never a panic).
pub fn decode_wire_payload(
    payload: Vec<u8>,
    expected: Option<CodecKind>,
) -> Result<Vec<u8>, BlockError> {
    let Some(codec) = expected else {
        return Ok(payload);
    };
    if payload.is_empty() {
        return Err(BlockError::Corrupt);
    }
    let id = payload[0];
    if id == ID_STORED {
        let data = payload[1..].to_vec();
        if data.len() > MAX_BLOCK_OUT {
            return Err(BlockError::TooLarge);
        }
        return Ok(data);
    }
    let block = Block {
        id,
        data: payload[1..].to_vec(),
    };
    decode_block(&block, Some(codec), MAX_BLOCK_OUT)
}

/// Sender-local adaptive state for one session direction. Manual mode
/// never adapts; adaptive mode steps within the negotiated ceiling by
/// measured encode latency (EWMA), with hysteresis.
#[derive(Debug, Clone)]
pub struct AdaptiveState {
    level: u8,
    stored_only: bool,
    ewma_us: f64,
    has_sample: bool,
    since_step: u32,
    ceil: u8,
    min_level: u8,
    adaptive: bool,
}

impl AdaptiveState {
    pub fn new(dir: &DirCfg, adaptive: bool) -> Self {
        match dir.codec {
            Some(k) => AdaptiveState {
                level: dir.effective_level(dir.init_level),
                stored_only: dir.stored_only,
                ewma_us: 0.0,
                has_sample: false,
                since_step: 0,
                ceil: dir.effective_level(dir.max_level),
                min_level: k.min_level(),
                adaptive,
            },
            None => AdaptiveState {
                level: 1,
                stored_only: true,
                ewma_us: 0.0,
                has_sample: false,
                since_step: 0,
                ceil: 1,
                min_level: 1,
                adaptive: false,
            },
        }
    }
    pub fn level(&self) -> u8 {
        self.level
    }
    pub fn stored_only(&self) -> bool {
        self.stored_only
    }
    pub fn ewma_us(&self) -> f64 {
        self.ewma_us
    }
    /// Fold one encode sample into the EWMA and adapt (adaptive only).
    pub fn observe(&mut self, encode_us: u64, compressed: bool) {
        let us = encode_us as f64;
        if self.has_sample {
            self.ewma_us = 0.8 * self.ewma_us + 0.2 * us;
        } else {
            self.ewma_us = us;
            self.has_sample = true;
        }
        if !self.adaptive {
            return;
        }
        self.since_step = self.since_step.saturating_add(1);
        if self.stored_only {
            if self.ewma_us < 150.0 && self.since_step >= 64 {
                self.stored_only = false;
                self.level = self.min_level;
                self.since_step = 0;
            }
            return;
        }
        if self.ewma_us > 500.0 && self.since_step >= 8 {
            if self.level > self.min_level {
                self.level -= 1;
            } else {
                self.stored_only = true;
            }
            self.since_step = 0;
        } else if self.ewma_us < 200.0
            && compressed
            && self.level < self.ceil
            && self.since_step >= 32
        {
            self.level += 1;
            self.since_step = 0;
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BypassReason {
    #[default]
    None,
    TooSmall,
    Incompressible,
    CpuOrError,
}

/// Plain per-direction counters snapshot (status telemetry).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DirectionStatsSnapshot {
    pub original_bytes: u64,
    pub encoded_bytes: u64,
    pub metadata_bytes: u64,
    pub blocks: u64,
    pub compressed_blocks: u64,
    pub stored_blocks: u64,
    pub bypass_too_small: u64,
    pub bypass_incompressible: u64,
    pub bypass_cpu: u64,
    pub comp_us: u64,
    pub decomp_us: u64,
}

impl DirectionStatsSnapshot {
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

/// Atomic counters for one direction (counted once at admission /
/// decode-delivery; replay never recounts by construction).
#[derive(Debug, Default)]
pub struct DirectionCounters {
    original_bytes: AtomicU64,
    encoded_bytes: AtomicU64,
    metadata_bytes: AtomicU64,
    blocks: AtomicU64,
    compressed_blocks: AtomicU64,
    stored_blocks: AtomicU64,
    bypass_too_small: AtomicU64,
    bypass_incompressible: AtomicU64,
    bypass_cpu: AtomicU64,
    comp_us: AtomicU64,
    decomp_us: AtomicU64,
}

impl DirectionCounters {
    #[allow(clippy::too_many_arguments)]
    pub fn record_send(
        &self,
        original_len: usize,
        encoded_len: usize,
        metadata_len: usize,
        compressed: bool,
        bypass: BypassReason,
        comp_us: u64,
    ) {
        self.original_bytes
            .fetch_add(original_len as u64, Ordering::Relaxed);
        self.encoded_bytes
            .fetch_add(encoded_len as u64, Ordering::Relaxed);
        self.metadata_bytes
            .fetch_add(metadata_len as u64, Ordering::Relaxed);
        self.blocks.fetch_add(1, Ordering::Relaxed);
        if compressed {
            self.compressed_blocks.fetch_add(1, Ordering::Relaxed);
        } else {
            self.stored_blocks.fetch_add(1, Ordering::Relaxed);
        }
        match bypass {
            BypassReason::TooSmall => {
                self.bypass_too_small.fetch_add(1, Ordering::Relaxed);
            }
            BypassReason::Incompressible => {
                self.bypass_incompressible.fetch_add(1, Ordering::Relaxed);
            }
            BypassReason::CpuOrError => {
                self.bypass_cpu.fetch_add(1, Ordering::Relaxed);
            }
            BypassReason::None => {}
        }
        self.comp_us.fetch_add(comp_us, Ordering::Relaxed);
    }

    pub fn record_recv(
        &self,
        logical_len: usize,
        encoded_len: usize,
        metadata_len: usize,
        compressed: bool,
        decomp_us: u64,
    ) {
        self.original_bytes
            .fetch_add(logical_len as u64, Ordering::Relaxed);
        self.encoded_bytes
            .fetch_add(encoded_len as u64, Ordering::Relaxed);
        self.metadata_bytes
            .fetch_add(metadata_len as u64, Ordering::Relaxed);
        self.blocks.fetch_add(1, Ordering::Relaxed);
        if compressed {
            self.compressed_blocks.fetch_add(1, Ordering::Relaxed);
        } else {
            self.stored_blocks.fetch_add(1, Ordering::Relaxed);
        }
        self.decomp_us.fetch_add(decomp_us, Ordering::Relaxed);
    }

    /// Undo one `record_recv` (handoff failure after recording: the
    /// bytes were never delivered, so telemetry must not count them).
    pub fn rollback_recv(
        &self,
        logical_len: usize,
        encoded_len: usize,
        metadata_len: usize,
        compressed: bool,
        decomp_us: u64,
    ) {
        fn sub(counter: &AtomicU64, by: u64) {
            let mut current = counter.load(Ordering::Relaxed);
            loop {
                let next = current.saturating_sub(by);
                match counter.compare_exchange_weak(
                    current,
                    next,
                    Ordering::Relaxed,
                    Ordering::Relaxed,
                ) {
                    Ok(_) => break,
                    Err(actual) => current = actual,
                }
            }
        }
        sub(&self.original_bytes, logical_len as u64);
        sub(&self.encoded_bytes, encoded_len as u64);
        sub(&self.metadata_bytes, metadata_len as u64);
        sub(&self.blocks, 1);
        if compressed {
            sub(&self.compressed_blocks, 1);
        } else {
            sub(&self.stored_blocks, 1);
        }
        sub(&self.decomp_us, decomp_us);
    }

    pub fn snapshot(&self) -> DirectionStatsSnapshot {
        DirectionStatsSnapshot {
            original_bytes: self.original_bytes.load(Ordering::Relaxed),
            encoded_bytes: self.encoded_bytes.load(Ordering::Relaxed),
            metadata_bytes: self.metadata_bytes.load(Ordering::Relaxed),
            blocks: self.blocks.load(Ordering::Relaxed),
            compressed_blocks: self.compressed_blocks.load(Ordering::Relaxed),
            stored_blocks: self.stored_blocks.load(Ordering::Relaxed),
            bypass_too_small: self.bypass_too_small.load(Ordering::Relaxed),
            bypass_incompressible: self.bypass_incompressible.load(Ordering::Relaxed),
            bypass_cpu: self.bypass_cpu.load(Ordering::Relaxed),
            comp_us: self.comp_us.load(Ordering::Relaxed),
            decomp_us: self.decomp_us.load(Ordering::Relaxed),
        }
    }
}

/// Bond-level compression snapshot for status surfaces. From the
/// CLIENT endpoint's perspective: send = upload, recv = download.
#[derive(Debug, Clone)]
pub struct CompressionSnapshot {
    pub state: BondCompression,
    pub send: DirectionStatsSnapshot,
    pub recv: DirectionStatsSnapshot,
    /// The negotiator's last offer (client side), for requested-state UI.
    pub offer: Option<Offer>,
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

    fn dir(codec: CodecKind, level: u8) -> DirCfg {
        DirCfg::new(Some(codec), level, level, false, 1)
    }

    #[test]
    fn roundtrip_all_codecs() {
        for payload in [text(4096), text(16 * 1024), random_bytes(4096, 7)] {
            for (d, lvl) in [
                (dir(CodecKind::Zstd, 3), 3u8),
                (dir(CodecKind::Zstd, 10), 255u8),
                (dir(CodecKind::Lz4, 1), 1u8),
                (dir(CodecKind::Lz4, 9), 9u8),
            ] {
                let wire = encode_wire_payload(&payload, &d, lvl).unwrap();
                let decoded = decode_wire_payload(wire, d.codec).unwrap();
                assert_eq!(decoded, payload);
            }
        }
    }

    #[test]
    fn incompressible_and_small_are_stored() {
        let d = dir(CodecKind::Zstd, 7);
        let b = encode_block(&random_bytes(4096, 42), &d, 7).unwrap();
        assert!(b.was_stored(), "random data must bypass");
        let b = encode_block(&text(128), &d, 7).unwrap();
        assert!(b.was_stored(), "below size gate must store");
    }

    #[test]
    fn ladder_anchors_and_ceilings() {
        assert_eq!(zstd_level_for_slider(0), 1);
        assert_eq!(zstd_level_for_slider(24), 1);
        assert_eq!(zstd_level_for_slider(25), 3);
        assert_eq!(zstd_level_for_slider(50), 7);
        assert_eq!(zstd_level_for_slider(100), 10, "native operating cap");
        assert_eq!(lz4_level_for_slider(0), 1);
        assert_eq!(lz4_level_for_slider(30), 2);
        assert_eq!(lz4_level_for_slider(100), 9);
        // Hand-built DirCfg cannot widen the absolute ceiling at encode.
        let rogue = DirCfg {
            codec: Some(CodecKind::Zstd),
            max_level: 255,
            init_level: 255,
            stored_only: true,
            lz4_min_saving: 1,
        };
        assert!(encode_block(&text(8192), &rogue, 255).unwrap().was_stored());
        assert_eq!(
            DirCfg::new(Some(CodecKind::Zstd), 255, 255, false, 1).max_level,
            10
        );
        assert_eq!(
            DirCfg::new(Some(CodecKind::Lz4), 255, 255, false, 1).max_level,
            9
        );
    }

    #[test]
    fn envelope_by_rate_and_cpu_fails_closed() {
        assert_eq!(envelope(100.0, 10.0).max_zstd_level, 1);
        assert_eq!(envelope(10.0, 10.0).max_zstd_level, 7);
        assert_eq!(envelope(1.5, 10.0).max_zstd_level, 10);
        assert_eq!(envelope(1.5, 75.0).max_zstd_level, 3);
        assert!(envelope(1.5, 90.0).stored_only);
        for (link, cpu) in [(f64::NAN, 0.0), (f64::INFINITY, 0.0), (1.5, f64::NAN)] {
            assert!(envelope(link, cpu).stored_only, "non-finite must store");
        }
    }

    #[test]
    fn decoder_rejects_unnegotiated_codec() {
        let payload = text(4096);
        let zd = dir(CodecKind::Zstd, 3);
        let wire = encode_wire_payload(&payload, &zd, 3).unwrap();
        assert_eq!(wire[0], ID_ZSTD);
        assert_eq!(
            decode_wire_payload(wire.clone(), None),
            Ok(wire.clone()),
            "legacy direction passes bytes through untouched (no strip)"
        );
        assert_eq!(
            decode_wire_payload(wire.clone(), Some(CodecKind::Lz4)),
            Err(BlockError::UnsupportedForNegotiation)
        );
        let ld = dir(CodecKind::Lz4, 4);
        let lwire = encode_wire_payload(&payload, &ld, 4).unwrap();
        assert_eq!(
            decode_wire_payload(lwire, Some(CodecKind::Zstd)),
            Err(BlockError::UnsupportedForNegotiation)
        );
        assert!(decode_wire_payload(wire, Some(CodecKind::Zstd)).is_ok());
    }

    #[test]
    fn decoder_caps_and_corruption_fail_closed() {
        // 64 KiB of zeros compresses tiny but decodes beyond the cap.
        let big = vec![0u8; 64 * 1024];
        let compressed = zstd::bulk::compress(&big, 3).unwrap();
        let b = Block {
            id: ID_ZSTD,
            data: compressed,
        };
        assert!(matches!(
            decode_block(&b, Some(CodecKind::Zstd), MAX_BLOCK_OUT),
            Err(BlockError::TooLarge) | Err(BlockError::Corrupt)
        ));
        // Oversized window descriptor (1 MiB window) rejected by the
        // window ceiling — isolated from the output cap by using only
        // 8 KiB of content (Track E P2: the old 256 KiB corpus passed
        // via the output cap alone, even with no window limit).
        let data = text(8192);
        let mut enc = zstd::stream::Encoder::new(Vec::new(), 3).unwrap();
        enc.window_log(20).unwrap();
        enc.write_all(&data).unwrap();
        let compressed = enc.finish().unwrap();
        let b = Block {
            id: ID_ZSTD,
            data: compressed,
        };
        assert_eq!(
            decode_block(&b, Some(CodecKind::Zstd), MAX_BLOCK_OUT),
            Err(BlockError::Corrupt),
            "window > 32 KiB must be rejected by the ceiling, not the output cap"
        );
        // Empty compressed blocks are explicit Corrupt for both codecs
        // (Track E P2: never rely on backend behaviour for empty input).
        for (id, codec) in [(ID_ZSTD, CodecKind::Zstd), (ID_LZ4, CodecKind::Lz4)] {
            let b = Block {
                id,
                data: Vec::new(),
            };
            assert_eq!(
                decode_block(&b, Some(codec), MAX_BLOCK_OUT),
                Err(BlockError::Corrupt),
                "empty {} block must be rejected",
                codec.name()
            );
        }
        // Truncated zstd.
        let payload = text(4096);
        let zd = dir(CodecKind::Zstd, 3);
        let mut b = encode_block(&payload, &zd, 3).unwrap();
        assert!(!b.was_stored());
        b.data.truncate(10);
        assert_eq!(
            decode_block(&b, Some(CodecKind::Zstd), MAX_BLOCK_OUT),
            Err(BlockError::Corrupt)
        );
        // Unknown codec id.
        let bad = Block {
            id: 9,
            data: vec![1, 2, 3],
        };
        assert_eq!(
            decode_block(&bad, Some(CodecKind::Zstd), MAX_BLOCK_OUT),
            Err(BlockError::UnknownCodec(9))
        );
        // LZ4 BD code 7 (4 MiB blocks) rejected pre-decode.
        let mut fake = vec![0x04, 0x22, 0x4D, 0x18, 0x40, 0x70, 0xAB];
        fake.extend_from_slice(&[0u8; 16]);
        let b = Block {
            id: ID_LZ4,
            data: fake,
        };
        assert_eq!(
            decode_block(&b, Some(CodecKind::Lz4), MAX_BLOCK_OUT),
            Err(BlockError::TooLarge)
        );
        // Empty negotiated payload.
        assert_eq!(
            decode_wire_payload(vec![], Some(CodecKind::Zstd)),
            Err(BlockError::Corrupt)
        );
    }

    #[test]
    fn trailing_garbage_rejected_both_codecs() {
        let payload = text(4096);
        for (d, lvl) in [
            (dir(CodecKind::Zstd, 3), 3u8),
            (dir(CodecKind::Lz4, 4), 4u8),
        ] {
            let mut wire = encode_wire_payload(&payload, &d, lvl).unwrap();
            wire.extend_from_slice(b"GARBAGE!");
            assert_eq!(
                decode_wire_payload(wire, d.codec),
                Err(BlockError::Corrupt),
                "{} trailing bytes must be rejected",
                d.codec.unwrap().name()
            );
        }
    }

    #[test]
    fn lz4_cross_decode_with_prototype_flex_frames() {
        // Track A condition (d): standard LZ4 Frame bytes cross-decode
        // between the production C binding and the E71 pure-Rust frames.
        let payload = text(8192);
        // flex -> production decoder
        let mut flex_enc = lz4_flex::frame::FrameEncoder::new(Vec::new());
        flex_enc.write_all(&payload).unwrap();
        let flex_bytes = flex_enc.finish().unwrap();
        let b = Block {
            id: ID_LZ4,
            data: flex_bytes,
        };
        assert_eq!(
            decode_block(&b, Some(CodecKind::Lz4), MAX_BLOCK_OUT).unwrap(),
            payload
        );
        // production C -> flex decoder
        let ld = dir(CodecKind::Lz4, 9);
        let block = encode_block(&payload, &ld, 9).unwrap();
        assert_eq!(block.id, ID_LZ4);
        let mut flex_dec = lz4_flex::frame::FrameDecoder::new(&block.data[..]);
        let mut out = Vec::new();
        flex_dec.read_to_end(&mut out).unwrap();
        assert_eq!(out, payload);
    }

    #[test]
    fn ping_ext_roundtrip_and_malformed_legacy() {
        let req = CompressionRequest {
            enabled: true,
            pref: Some(CodecKind::Zstd),
            adaptive: false,
            slider: 80,
        };
        let offer = build_offer(&req, 1_250_000);
        let mut payload = vec![0u8; 16];
        payload[8..16].copy_from_slice(&1_250_000u64.to_le_bytes());
        payload.extend_from_slice(&offer_ext_bytes(&offer));
        assert_eq!(parse_ping_ext(&payload), Some(PingExt::Offer(offer)));
        // Short / no ext -> legacy None.
        assert_eq!(parse_ping_ext(&payload[..16]), None);
        assert_eq!(parse_ping_ext(&payload[..10]), None);
        // Bad magic -> None.
        let mut bad = payload.clone();
        bad[16] = b'X';
        assert_eq!(parse_ping_ext(&bad), None);
        // Accept roundtrip via server_negotiate.
        let caps = parse_server_caps("auto").unwrap();
        let neg = server_negotiate(&offer, &caps).unwrap();
        let mut pong = vec![0u8; 16];
        pong.extend_from_slice(&accept_ext_bytes(&neg));
        match parse_ping_ext(&pong) {
            Some(PingExt::Accept(body)) => {
                let validated = validate_accept(&offer, &body, false).unwrap();
                assert_eq!(validated.codec(), Some(CodecKind::Zstd));
                assert_eq!(validated.up.max_level, 10);
            }
            other => panic!("expected Accept, got {other:?}"),
        }
        // Decline roundtrip.
        let mut d = vec![0u8; 16];
        d.extend_from_slice(&decline_ext_bytes(1));
        assert_eq!(parse_ping_ext(&d), Some(PingExt::Decline(1)));
    }

    /// E73 review fix (P1-1): the aggregate goodput the sweeper puts
    /// in `Offer.rate_bps` must survive the actual wire shape —
    /// per-carrier report field in payload[8..16], offer in the ext
    /// body — and pre-fix (8-byte body) offers must still parse via
    /// the report-field fallback.
    #[test]
    fn e73_offer_ext_carries_aggregate_rate_on_wire() {
        let req = CompressionRequest {
            enabled: true,
            pref: None,
            adaptive: true,
            slider: 50,
        };
        let aggregate: u64 = 25_000_000;
        let per_carrier: u64 = 6_250_000; // 1 of 4 carriers, as the sweeper sees it
        let offer = build_offer(&req, aggregate);
        let mut payload = vec![0u8; 16];
        payload[8..16].copy_from_slice(&per_carrier.to_le_bytes());
        payload.extend_from_slice(&offer_ext_bytes(&offer));
        match parse_ping_ext(&payload) {
            Some(PingExt::Offer(parsed)) => {
                assert_eq!(parsed.rate_bps, aggregate, "ext aggregate must win");
                assert_eq!(parsed, offer);
            }
            other => panic!("expected Offer, got {other:?}"),
        }
        // Old-client shape: ext body truncated to the pre-fix 8 bytes
        // (header 6 + body 8). The report field is the only rate.
        let new_ext = offer_ext_bytes(&offer);
        let mut old_payload = vec![0u8; 16];
        old_payload[8..16].copy_from_slice(&per_carrier.to_le_bytes());
        old_payload.extend_from_slice(&new_ext[..14]); // header 6 + body 8
        match parse_ping_ext(&old_payload) {
            Some(PingExt::Offer(parsed)) => {
                assert_eq!(parsed.rate_bps, per_carrier, "old-client fallback");
            }
            other => panic!("expected Offer (fallback), got {other:?}"),
        }
    }

    #[test]
    fn negotiation_matrix() {
        let auto = CompressionRequest {
            enabled: true,
            pref: None,
            adaptive: true,
            slider: 50,
        };
        let offer = build_offer(&auto, 0);
        // Server disabled -> DECLINE(1).
        assert_eq!(server_negotiate(&offer, &ServerCaps::default()), Err(1));
        // Auto picks zstd when both offered.
        let neg = server_negotiate(&offer, &parse_server_caps("auto").unwrap()).unwrap();
        assert_eq!(neg.codec(), Some(CodecKind::Zstd));
        assert_eq!(neg.up.max_level, 10, "rate 0 -> slow-link ceiling");
        assert_eq!(neg.up.init_level, 3, "adaptive init");
        // Zstd-only server + lz4 pref -> no common.
        let lz4req = CompressionRequest {
            pref: Some(CodecKind::Lz4),
            ..auto
        };
        let loffer = build_offer(&lz4req, 0);
        assert_eq!(
            server_negotiate(&loffer, &parse_server_caps("zstd").unwrap()),
            Err(2)
        );
        // Manual slider 100 -> zstd cap 10; lz4 cap 9.
        let man = CompressionRequest {
            enabled: true,
            pref: Some(CodecKind::Lz4),
            adaptive: false,
            slider: 100,
        };
        let moffer = build_offer(&man, 0);
        let mneg = server_negotiate(&moffer, &parse_server_caps("lz4").unwrap()).unwrap();
        assert_eq!(mneg.up.max_level, 9);
        assert_eq!(mneg.up.init_level, 9, "manual: init == mapped max");
        // Widened ACCEPT level beyond offered ceiling is rejected.
        let body = AcceptBody {
            codec_up: ID_LZ4,
            codec_down: ID_LZ4,
            level_up: 12,
            level_down: 9,
            stored_up: 0,
            stored_down: 0,
            lz4_min_saving: 1,
        };
        assert!(validate_accept(&moffer, &body, false).is_none());
        let body2 = AcceptBody {
            level_up: 9,
            ..body
        };
        assert!(validate_accept(&moffer, &body2, false).is_some());
    }

    /// E73 Track C: the adaptive envelope consumes the client's
    /// AGGREGATE measured goodput (bytes/s). Bands pin the documented
    /// unknown-rate handling and the fast/mid ceilings; LZ4's ceiling
    /// is deliberately not rate-reduced (sender-local bounding), and
    /// manual mode ignores rate entirely.
    #[test]
    fn adaptive_envelope_uses_aggregate_goodput_bands() {
        let auto = CompressionRequest {
            enabled: true,
            pref: None,
            adaptive: true,
            slider: 50,
        };
        let caps = parse_server_caps("auto").unwrap();
        // 0 B/s = measured zero (pre-E74 clients) -> slow-link band,
        // not stored-only. E74 clients send RATE_UNKNOWN instead (see
        // e74_unknown_rate_starts_low_cost below).
        let neg0 = server_negotiate(&build_offer(&auto, 0), &caps).unwrap();
        assert_eq!(neg0.up.max_level, 10, "measured zero -> slow-link ceiling");
        assert!(!neg0.up.stored_only);
        // 1 MB/s goodput = 8 Mbps -> mid band.
        let neg8 = server_negotiate(&build_offer(&auto, 1_000_000), &caps).unwrap();
        assert_eq!(neg8.up.max_level, 7);
        // 25 MB/s goodput = 200 Mbps -> fast band.
        let neg200 = server_negotiate(&build_offer(&auto, 25_000_000), &caps).unwrap();
        assert_eq!(neg200.up.max_level, 1);
        // LZ4 adaptive: ceiling stays 9 at any measured rate.
        let lz4req = CompressionRequest {
            pref: Some(CodecKind::Lz4),
            ..auto
        };
        let neg_lz4 = server_negotiate(&build_offer(&lz4req, 25_000_000), &caps).unwrap();
        assert_eq!(neg_lz4.up.max_level, MAX_LZ4_LEVEL);
        // Manual mode: slider rules, rate ignored.
        let man = CompressionRequest {
            enabled: true,
            pref: Some(CodecKind::Zstd),
            adaptive: false,
            slider: 10,
        };
        let mneg = server_negotiate(&build_offer(&man, 25_000_000), &caps).unwrap();
        assert_eq!(
            mneg.up.max_level, 1,
            "slider 10 -> zstd 1 regardless of rate"
        );
        assert_eq!(mneg.up.init_level, 1);
    }

    /// E74 adaptive startup: unknown rate (RATE_UNKNOWN sentinel) must
    /// start in the conservative LOW-COST band (ceiling 1), distinct
    /// from measured-zero (ceiling 10); measured bands unchanged;
    /// stale (last measured) rate bands normally; old peers without the
    /// ext fall back to the report field and keep pre-E74 behavior;
    /// manual strength limits ignore the rate entirely; the sentinel
    /// survives the ext round-trip byte-exact (mixed-version
    /// convergence: pre-E74 servers band u64::MAX into the >=50 Mbps
    /// band -> ceiling 1, the same low-cost start).
    #[test]
    fn e74_unknown_rate_starts_low_cost() {
        let auto = CompressionRequest {
            enabled: true,
            pref: None,
            adaptive: true,
            slider: 50,
        };
        let caps = parse_server_caps("auto").unwrap();
        // Sentinel: unknown -> ceiling 1, not stored-only.
        let neg_u = server_negotiate(&build_offer(&auto, RATE_UNKNOWN), &caps).unwrap();
        assert_eq!(neg_u.up.max_level, 1, "RATE_UNKNOWN -> low-cost ceiling");
        assert!(!neg_u.up.stored_only);
        // Measured bands: 1 Mbps -> 10, 10 Mbps -> 7, 100 Mbps -> 1.
        assert_eq!(
            server_negotiate(&build_offer(&auto, 125_000), &caps)
                .unwrap()
                .up
                .max_level,
            10
        );
        assert_eq!(
            server_negotiate(&build_offer(&auto, 1_250_000), &caps)
                .unwrap()
                .up
                .max_level,
            7
        );
        assert_eq!(
            server_negotiate(&build_offer(&auto, 12_500_000), &caps)
                .unwrap()
                .up
                .max_level,
            1
        );
        // Stale rate (last measured, link now idle) bands on its value.
        assert_eq!(
            server_negotiate(&build_offer(&auto, 1_250_000), &caps)
                .unwrap()
                .up
                .max_level,
            7,
            "stale measured rate keeps its band"
        );
        // Manual mode: slider ceiling regardless of sentinel rate.
        let man = CompressionRequest {
            enabled: true,
            pref: Some(CodecKind::Zstd),
            adaptive: false,
            slider: 80,
        };
        let mneg = server_negotiate(&build_offer(&man, RATE_UNKNOWN), &caps).unwrap();
        assert_eq!(mneg.up.max_level, 10, "manual slider 80 -> zstd 10");
        assert_eq!(mneg.up.init_level, 10);
        // Sentinel round-trips through the ext body byte-exact.
        let offer = build_offer(&auto, RATE_UNKNOWN);
        let mut payload = vec![0u8; 16];
        payload.extend_from_slice(&offer_ext_bytes(&offer));
        match parse_ping_ext(&payload) {
            Some(PingExt::Offer(parsed)) => assert_eq!(parsed.rate_bps, RATE_UNKNOWN),
            other => panic!("expected Offer, got {other:?}"),
        }
    }

    /// E74: the sweeper's rate mapping — unmeasured sends the sentinel,
    /// first measurement is adopted, a later idle reading keeps the
    /// stale measurement instead of flipping to unknown/slow.
    #[test]
    fn e74_next_offer_rate_unknown_measured_stale() {
        assert_eq!(next_offer_rate(0, 0), (RATE_UNKNOWN, 0));
        assert_eq!(next_offer_rate(5_000_000, 0), (5_000_000, 5_000_000));
        assert_eq!(next_offer_rate(0, 5_000_000), (5_000_000, 5_000_000));
        assert_eq!(
            next_offer_rate(8_000_000, 5_000_000),
            (8_000_000, 8_000_000)
        );
    }

    #[test]
    fn adaptive_steps_down_up_and_stores() {
        let d = DirCfg::new(Some(CodecKind::Zstd), 10, 3, false, 1);
        let mut a = AdaptiveState::new(&d, true);
        assert_eq!(a.level(), 3);
        // Sustained hot encodes step down to the floor, then stored-only.
        for _ in 0..200 {
            a.observe(2_000, true);
        }
        assert_eq!(a.level(), 1);
        assert!(a.stored_only(), "floor + hot -> stored-only");
        // Cool samples recover after sustained quiet.
        for _ in 0..200 {
            a.observe(10, false);
        }
        assert!(!a.stored_only(), "recovered from stored-only");
        // Fast + effective steps up toward the ceiling.
        let before = a.level();
        for _ in 0..200 {
            a.observe(50, true);
        }
        assert!(a.level() > before, "steps up when cheap and effective");
        assert!(a.level() <= 10);
        // Manual never adapts.
        let mut m = AdaptiveState::new(&d, false);
        for _ in 0..200 {
            m.observe(5_000, true);
        }
        assert_eq!(m.level(), 3);
        assert!(!m.stored_only());
    }

    #[test]
    fn stats_count_once() {
        let c = DirectionCounters::default();
        c.record_send(4096, 1000, 1, true, BypassReason::None, 500);
        c.record_send(100, 100, 1, false, BypassReason::TooSmall, 0);
        let s = c.snapshot();
        assert_eq!(s.original_bytes, 4196);
        assert_eq!(s.blocks, 2);
        assert_eq!(s.compressed_blocks, 1);
        assert_eq!(s.bypass_too_small, 1);
        assert_eq!(s.bytes_saved(), 4196 - 1100 - 2);
    }

    #[test]
    fn rollback_recv_undoes_record() {
        // Track E P2: recv telemetry recorded before a failed handoff
        // must be removable so undelivered bytes are not counted.
        let c = DirectionCounters::default();
        c.record_recv(4096, 1000, 1, true, 700);
        c.rollback_recv(4096, 1000, 1, true, 700);
        assert_eq!(c.snapshot(), DirectionStatsSnapshot::default());
        // Saturating: rolling back more than recorded stays at zero.
        c.rollback_recv(10, 10, 1, false, 5);
        assert_eq!(c.snapshot(), DirectionStatsSnapshot::default());
    }

    #[test]
    fn open_bind_roundtrip_and_legacy_absence() {
        let d = dir(CodecKind::Zstd, 7);
        let target = crate::frame::encode_target(&mt_net::TargetAddr {
            host: mt_net::Host::Domain("example.com".into()),
            port: 443,
        });
        let mut payload = target.clone();
        payload.extend_from_slice(&build_open_bind(&d));
        assert_eq!(parse_open_bind(&payload, target.len()), Some((ID_ZSTD, 7)));
        assert_eq!(parse_open_bind(&target, target.len()), None);
        assert_eq!(parse_open_bind(&payload, 0), None);
    }

    #[test]
    fn seeded_mutation_never_panics_or_overcaps() {
        // E72 Track E: bounded seeded mutation campaign over valid
        // production frames from BOTH codecs (deterministic — same
        // corpus every run; this is a mutation robustness test, not a
        // libFuzzer claim). Invariants for EVERY mutated input:
        // decode never panics, never exceeds the output cap, and any
        // Ok output re-encodes/decodes as a well-formed block.
        let payload = text(4096);
        let cases: Vec<(Block, CodecKind)> = [
            (CodecKind::Zstd, 3u8),
            (CodecKind::Zstd, 10u8),
            (CodecKind::Lz4, 4u8),
            (CodecKind::Lz4, 9u8),
        ]
        .iter()
        .map(|&(codec, lvl)| {
            let d = dir(codec, lvl);
            let b = encode_block(&payload, &d, lvl).unwrap();
            assert!(!b.was_stored(), "mutation corpus must be compressed");
            (b, codec)
        })
        .collect();
        let mut state: u64 = 0xE72;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        let mut outcomes = 0usize;
        for seed in 0..512u64 {
            for (base, codec) in &cases {
                let mut data = base.data.clone();
                match (seed + next()) % 4 {
                    0 => {
                        // Single-byte flip.
                        let i = (next() as usize) % data.len().max(1);
                        if !data.is_empty() {
                            data[i] ^= (next() as u8).max(1);
                        }
                    }
                    1 => {
                        // Truncate.
                        let keep = (next() as usize) % (data.len() + 1);
                        data.truncate(keep);
                    }
                    2 => {
                        // Append garbage.
                        let extra = random_bytes((next() as usize % 32) + 1, seed ^ next());
                        data.extend_from_slice(&extra);
                    }
                    _ => {
                        // Zero a span.
                        if !data.is_empty() {
                            let i = (next() as usize) % data.len();
                            let n = (next() as usize % 16).min(data.len() - i);
                            data[i..i + n].fill(0);
                        }
                    }
                }
                let b = Block { id: base.id, data };
                match decode_block(&b, Some(*codec), MAX_BLOCK_OUT) {
                    Ok(out) => {
                        assert!(
                            out.len() <= MAX_BLOCK_OUT,
                            "decoded output exceeded cap (seed {seed})"
                        );
                        outcomes += 1;
                        // Any accepted mutated frame must round-trip:
                        // its output re-encodes and decodes to itself.
                        let d = dir(*codec, 3);
                        let re = encode_block(&out, &d, 3).unwrap();
                        let back = decode_block(&re, Some(*codec), MAX_BLOCK_OUT).unwrap();
                        assert_eq!(back, out);
                    }
                    Err(_) => {
                        outcomes += 1;
                    }
                }
            }
        }
        assert_eq!(outcomes, 512 * cases.len());
    }

    #[test]
    fn ping_ext_and_open_bind_random_never_panics() {
        // Negotiation parsers are exposed to peer-controlled bytes:
        // arbitrary/truncated/extensions must be a total function.
        let mut state: u64 = 0xBEEF;
        for len in 0..64usize {
            for _ in 0..16 {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                let mut p = random_bytes(len, state);
                if len >= 22 && state.is_multiple_of(2) {
                    p[16..20].copy_from_slice(EXT_MAGIC);
                }
                let _ = parse_ping_ext(&p);
                let _ = parse_open_bind(&p, len / 2);
                let _ = decode_wire_payload(p.clone(), Some(CodecKind::Zstd));
                let _ = decode_wire_payload(p, Some(CodecKind::Lz4));
            }
        }
    }

    /// E73 Track A: the 1-byte DATA discriminator is a hard gate —
    /// unknown ids, the WRONG negotiated codec, and empty payloads are
    /// all rejected (never passed through, never a panic), while a
    /// legacy (unnegotiated) direction keeps passing bytes untouched.
    #[test]
    fn e73_discriminator_and_codec_gating_reject_hostile_bytes() {
        let payload = text(4096);
        let z = encode_block(&payload, &dir(CodecKind::Zstd, 3), 3).unwrap();
        assert_eq!(z.id, ID_ZSTD);

        // Wrong-codec discriminator under zstd negotiation.
        let mut wire = vec![ID_LZ4];
        wire.extend_from_slice(&z.data);
        assert_eq!(
            decode_wire_payload(wire, Some(CodecKind::Zstd)),
            Err(BlockError::UnsupportedForNegotiation)
        );
        // Mirror image under lz4 negotiation.
        let l = encode_block(&payload, &dir(CodecKind::Lz4, 4), 4).unwrap();
        let mut wire = vec![ID_ZSTD];
        wire.extend_from_slice(&l.data);
        assert_eq!(
            decode_wire_payload(wire, Some(CodecKind::Lz4)),
            Err(BlockError::UnsupportedForNegotiation)
        );
        // Unknown discriminator ids name the offending byte.
        for bad_id in [3u8, 99, u8::MAX] {
            let mut wire = vec![bad_id];
            wire.extend_from_slice(&z.data);
            assert_eq!(
                decode_wire_payload(wire, Some(CodecKind::Zstd)),
                Err(BlockError::UnknownCodec(bad_id)),
                "id {bad_id}"
            );
        }
        // Empty payload on a negotiated direction is malformed.
        assert_eq!(
            decode_wire_payload(Vec::new(), Some(CodecKind::Zstd)),
            Err(BlockError::Corrupt)
        );
        assert_eq!(
            decode_wire_payload(Vec::new(), Some(CodecKind::Lz4)),
            Err(BlockError::Corrupt)
        );
        // Legacy direction: bytes (incl. empty) pass through untouched.
        assert_eq!(decode_wire_payload(Vec::new(), None), Ok(Vec::new()));
        assert_eq!(
            decode_wire_payload(payload.clone(), None),
            Ok(payload.clone())
        );
        // Stored discriminator over the cap is refused, not truncated.
        let mut big = vec![ID_STORED];
        big.resize(1 + MAX_BLOCK_OUT + 1, 0xAB);
        assert_eq!(
            decode_wire_payload(big, Some(CodecKind::Zstd)),
            Err(BlockError::TooLarge)
        );
    }

    /// E73 Track A: LZ4 Frame header variants fail closed in
    /// PRECHECK (before the C decoder allocates from the header):
    /// bad magic, wrong FLG version, BD code 0, BD codes above the
    /// 64 KiB ceiling, truncated content-size headers, and declared
    /// content sizes over the cap. Decoder-dependent flags (DictID,
    /// checksums) get the never-wrong-bytes invariant instead.
    #[test]
    fn e73_lz4_header_variants_fail_closed() {
        let payload = text(4096);
        let good = encode_block(&payload, &dir(CodecKind::Lz4, 4), 4).unwrap();
        assert_eq!(good.id, ID_LZ4);
        let dec = |data: &[u8]| {
            decode_block(
                &Block {
                    id: ID_LZ4,
                    data: data.to_vec(),
                },
                Some(CodecKind::Lz4),
                MAX_BLOCK_OUT,
            )
        };
        assert_eq!(dec(&good.data).unwrap(), payload);

        // Bad magic.
        let mut bad = good.data.clone();
        bad[0] ^= 0xFF;
        assert_eq!(dec(&bad), Err(BlockError::Corrupt));
        // FLG version bits != 01.
        let mut bad = good.data.clone();
        bad[4] = (bad[4] & 0x3F) | 0x80;
        assert_eq!(dec(&bad), Err(BlockError::Corrupt));
        // BD block-max-size code: 0 invalid; 5..=7 above the ceiling.
        for (code, too_large) in [(0u8, false), (5, true), (6, true), (7, true)] {
            let mut bad = good.data.clone();
            bad[5] = (code << 4) | (bad[5] & 0x0F);
            let expect = if too_large {
                BlockError::TooLarge
            } else {
                BlockError::Corrupt
            };
            assert_eq!(dec(&bad), Err(expect), "BD code {code}");
        }
        // Truncated precheck inputs.
        assert_eq!(
            lz4_frame_precheck(&good.data[..6], MAX_BLOCK_OUT),
            Err(BlockError::Corrupt)
        );
        let mut short = good.data[..5].to_vec();
        short[4] |= 0x08; // content-size flag, but header cut short
        assert_eq!(
            lz4_frame_precheck(&short, MAX_BLOCK_OUT),
            Err(BlockError::Corrupt)
        );
        // Declared content size over cap: refused in precheck even
        // with a valid frame body glued on behind the crafted header.
        let mut hdr = vec![0x04, 0x22, 0x4D, 0x18, 0x48, 0x40];
        hdr.extend_from_slice(&(MAX_BLOCK_OUT as u64 + 1).to_le_bytes());
        hdr.extend_from_slice(&good.data[6..]);
        assert_eq!(dec(&hdr), Err(BlockError::TooLarge));
        // Declared size AT cap with a garbage body still fails closed.
        let mut hdr = vec![0x04, 0x22, 0x4D, 0x18, 0x48, 0x40];
        hdr.extend_from_slice(&(MAX_BLOCK_OUT as u64).to_le_bytes());
        hdr.extend_from_slice(&[0xDE; 32]);
        assert!(dec(&hdr).is_err());
        // DictID / checksum FLG bits the encoder never sets: the C
        // decoder may accept (dict 0) or reject, but must NEVER hand
        // back wrong bytes.
        for flag in [0x01u8, 0x04, 0x10] {
            let mut v = good.data[..6].to_vec();
            v[4] |= flag;
            v.extend_from_slice(&[0, 0, 0, 0]);
            v.extend_from_slice(&good.data[6..]);
            // Either outcome is acceptable (reject, or accept dict-0);
            // an accept MUST be byte-exact — the Ok arm is the pin.
            if let Ok(out) = dec(&v) {
                assert_eq!(out, payload, "FLG flag {flag:#x} yielded wrong bytes");
            }
        }
    }

    /// E73 Track A: legacy-format and skippable zstd frames (magic
    /// ranges outside the standard frame format) are fail-closed
    /// inputs: never a panic, never over-cap output, and never
    /// non-empty wrong bytes smuggled past the single-frame decoder.
    #[test]
    fn e73_legacy_and_skippable_zstd_frames_fail_closed() {
        let never_wrong = |data: Vec<u8>| {
            let r = decode_block(
                &Block { id: ID_ZSTD, data },
                Some(CodecKind::Zstd),
                MAX_BLOCK_OUT,
            );
            if let Ok(out) = &r {
                assert!(out.is_empty(), "non-standard frame yielded content: {r:?}");
                assert!(out.len() <= MAX_BLOCK_OUT);
            }
        };
        // Skippable frames: magic 0x184D2A50..=0x184D2A5F (LE), size 4.
        for lo in [0x50u8, 0x5F] {
            let mut f = vec![lo, 0x2A, 0x4D, 0x18];
            f.extend_from_slice(&4u32.to_le_bytes());
            f.extend_from_slice(b"JUNK");
            never_wrong(f);
        }
        // Legacy-format magics 0xFD2FB524..=0xFD2FB527 (LE) + garbage.
        for lo in [0x24u8, 0x27] {
            let mut f = vec![lo, 0xB5, 0x2F, 0xFD];
            f.extend_from_slice(&[0xEE; 48]);
            never_wrong(f);
        }
        // Truncated standard magic.
        assert_eq!(
            decode_block(
                &Block {
                    id: ID_ZSTD,
                    data: vec![0x28, 0xB5, 0x2F],
                },
                Some(CodecKind::Zstd),
                MAX_BLOCK_OUT,
            ),
            Err(BlockError::Corrupt)
        );
        // Standard magic + truncated/off-spec header junk.
        let mut f = vec![0x28, 0xB5, 0x2F, 0xFD];
        f.extend_from_slice(&[0xFF; 24]);
        never_wrong(f);
    }

    /// E73 Track A: near-maximum negotiated blocks (16383 logical
    /// bytes = MAX_PAYLOAD - 1 for the discriminator) round-trip on
    /// both codecs; one byte over the encode ceiling is refused
    /// outright; a decode cap below the output size yields TooLarge,
    /// never partial bytes.
    #[test]
    fn e73_near_max_blocks_roundtrip_and_caps() {
        for (codec, lvl) in [(CodecKind::Zstd, 10u8), (CodecKind::Lz4, 9u8)] {
            let payload = text(MAX_BLOCK_OUT - 1);
            let wire = encode_wire_payload(&payload, &dir(codec, lvl), lvl).unwrap();
            assert!(wire.len() <= MAX_BLOCK_OUT, "wire exceeds frame budget");
            assert_eq!(decode_wire_payload(wire, Some(codec)).unwrap(), payload);
            // Incompressible near-max stays a stored block and fits.
            let rnd = random_bytes(MAX_BLOCK_OUT - 1, 9);
            let wire = encode_wire_payload(&rnd, &dir(codec, lvl), lvl).unwrap();
            assert_eq!(wire.len(), MAX_BLOCK_OUT);
            assert_eq!(wire[0], ID_STORED);
            assert_eq!(decode_wire_payload(wire, Some(codec)).unwrap(), rnd);
        }
        // Over the encode ceiling: refused, never truncated.
        assert_eq!(
            encode_block(&text(MAX_BLOCK_OUT + 1), &dir(CodecKind::Zstd, 3), 3,),
            Err(BlockError::TooLarge)
        );
        // Undersized decode caps: TooLarge on both codecs.
        for (codec, lvl) in [(CodecKind::Zstd, 3u8), (CodecKind::Lz4, 4u8)] {
            let b = encode_block(&text(4096), &dir(codec, lvl), lvl).unwrap();
            assert_eq!(
                decode_block(&b, Some(codec), 1024),
                Err(BlockError::TooLarge),
                "{codec:?}"
            );
        }
    }

    #[test]
    fn server_caps_parse() {
        assert!(!parse_server_caps("off").unwrap().enabled());
        assert!(parse_server_caps("auto").unwrap().enabled());
        assert!(parse_server_caps("zstd").unwrap().zstd);
        assert!(parse_server_caps("lz4").unwrap().lz4);
        assert!(parse_server_caps("brotli").is_none());
    }
}
