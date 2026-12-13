//! Strength ladders + adaptive envelope (D42 / E70 feasibility report §3-§4,
//! revised by E71 native measurements at real 16 KiB DATA blocks).
//! Ladders expose only benchmark-swept anchor levels.

/// Normalized 0..=100 -> Zstandard level. E71 native revision: the top
/// band maps to 10, not the E70 ceiling 13 — at ≤16 KiB blocks level 13
/// already loses end-to-end vs level 7 (3.3 ms/block on text) and ties
/// or trails at every measured link rate.
pub fn zstd_level_for_slider(slider: u32) -> i32 {
    match slider {
        0..=24 => 1,
        25..=44 => 3,
        45..=64 => 7,
        _ => 10,
    }
}

/// LZ4 minimum net saving (bytes, after the 1-byte discriminator) for the
/// slider. Pure-Rust lz4_flex block framing has a single effort point
/// (E71 finding), so for LZ4 the slider controls bypass aggressiveness:
/// 0 = compress whenever it nets ≥1 byte, 100 = only when it nets ≥801
/// bytes. A frame-level ladder via C bindings (production gate decision)
/// would replace this mapping.
pub fn lz4_min_saving_for_slider(slider: u32) -> usize {
    1 + slider.min(100) as usize * 8
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AdaptiveEnvelope {
    pub max_zstd_level: i32,
    pub stored_only: bool,
}

/// Ceiling by measured physical link rate and CPU pressure (E70 §4,
/// native-revised caps): strong settings lose at fast links; CPU extremes
/// force stored bias. Non-finite telemetry fails CLOSED (stored-only) —
/// a NaN must never widen the envelope (Track E P2-4).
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
    let cap = if link_mbps >= 50.0 {
        1
    } else if link_mbps >= 2.0 {
        7
    } else {
        10
    };
    let cap = if cpu_pct >= 70.0 { cap.min(3) } else { cap };
    AdaptiveEnvelope {
        max_zstd_level: cap,
        stored_only: false,
    }
}

/// Pick the effective Zstd level under an envelope: never above the
/// negotiated cap; manual slider proposes, envelope disposes. Under
/// `stored_only` the returned level is moot (encode stores regardless —
/// see `encode_block`), pinned to the floor here for totality.
pub fn effective_zstd_level(manual_slider: u32, env: &AdaptiveEnvelope) -> i32 {
    if env.stored_only {
        return 1;
    }
    zstd_level_for_slider(manual_slider)
        .min(env.max_zstd_level)
        .clamp(1, 10)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ladder_anchors_and_ceiling() {
        assert_eq!(zstd_level_for_slider(0), 1);
        assert_eq!(zstd_level_for_slider(24), 1);
        assert_eq!(zstd_level_for_slider(25), 3);
        assert_eq!(zstd_level_for_slider(50), 7);
        assert_eq!(zstd_level_for_slider(75), 10);
        assert_eq!(
            zstd_level_for_slider(100),
            10,
            "native-revised operating cap"
        );
    }

    #[test]
    fn envelope_by_rate_and_cpu() {
        assert_eq!(envelope(100.0, 10.0).max_zstd_level, 1);
        assert_eq!(envelope(10.0, 10.0).max_zstd_level, 7);
        assert_eq!(envelope(1.5, 10.0).max_zstd_level, 10);
        assert_eq!(envelope(1.5, 75.0).max_zstd_level, 3);
        let hot = envelope(1.5, 90.0);
        assert!(hot.stored_only);
        assert_eq!(effective_zstd_level(100, &hot), 1, "stored_only pins floor");
        assert_eq!(effective_zstd_level(100, &envelope(100.0, 0.0)), 1);
        assert_eq!(effective_zstd_level(100, &envelope(1.0, 0.0)), 10);
    }

    #[test]
    fn envelope_fails_closed_on_nonfinite_telemetry() {
        for (link, cpu) in [(f64::NAN, 0.0), (1.5, f64::NAN), (f64::INFINITY, 0.0)] {
            let e = envelope(link, cpu);
            assert!(e.stored_only, "non-finite ({link},{cpu}) must store");
        }
        assert_eq!(
            envelope(-5.0, -1.0).max_zstd_level,
            10,
            "negative clamps to 0"
        );
    }

    #[test]
    fn lz4_saving_threshold_scales_with_slider() {
        assert_eq!(lz4_min_saving_for_slider(0), 1);
        assert_eq!(lz4_min_saving_for_slider(100), 801);
        assert_eq!(lz4_min_saving_for_slider(250), 801, "clamped");
    }
}
