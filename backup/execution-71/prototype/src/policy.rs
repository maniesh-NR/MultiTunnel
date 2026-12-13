//! Strength ladders + adaptive envelope (D42 / E70 feasibility report §3-§4).
//! Ladders expose only benchmark-swept anchor levels. Native re-measurement
//! in E71 may revise breakpoints/ceilings.

/// Normalized 0..=100 -> Zstandard level (approved ceiling 13).
pub fn zstd_level_for_slider(slider: u32) -> i32 {
    match slider {
        0..=24 => 1,
        25..=44 => 3,
        45..=64 => 7,
        65..=84 => 10,
        _ => 13,
    }
}

/// LZ4 effort for the slider. NOTE (E71 finding): pure-Rust lz4_flex block
/// framing has a single effort point; the slider therefore maps to bypass
/// aggressiveness for LZ4 in this prototype (0 = compress whenever it
/// pays, 100 = only when savings are large). A frame-level ladder via C
/// bindings (production gate decision) would replace this mapping.
pub fn lz4_effort_for_slider(slider: u32) -> u32 {
    slider.min(100)
}

pub struct AdaptiveEnvelope {
    pub max_zstd_level: i32,
    pub stored_only: bool,
}

/// Ceiling by measured physical link rate and CPU pressure (E70 §4):
/// strong settings lose at fast links; CPU extremes force stored bias.
pub fn envelope(link_mbps: f64, cpu_pct: f64) -> AdaptiveEnvelope {
    if cpu_pct >= 85.0 {
        return AdaptiveEnvelope { max_zstd_level: 1, stored_only: true };
    }
    let cap = if link_mbps >= 50.0 {
        1
    } else if link_mbps >= 2.0 {
        7
    } else {
        13
    };
    let cap = if cpu_pct >= 70.0 { cap.min(3) } else { cap };
    AdaptiveEnvelope { max_zstd_level: cap, stored_only: false }
}

/// Pick the effective Zstd level under an envelope: never above the
/// negotiated cap; manual slider proposes, envelope disposes.
pub fn effective_zstd_level(manual_slider: u32, env: &AdaptiveEnvelope) -> i32 {
    zstd_level_for_slider(manual_slider).min(env.max_zstd_level)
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
        assert_eq!(zstd_level_for_slider(100), 13);
    }

    #[test]
    fn envelope_by_rate_and_cpu() {
        assert_eq!(envelope(100.0, 10.0).max_zstd_level, 1);
        assert_eq!(envelope(10.0, 10.0).max_zstd_level, 7);
        assert_eq!(envelope(1.5, 10.0).max_zstd_level, 13);
        assert_eq!(envelope(1.5, 75.0).max_zstd_level, 3);
        let hot = envelope(1.5, 90.0);
        assert!(hot.stored_only);
        assert_eq!(effective_zstd_level(100, &envelope(100.0, 0.0)), 1);
        assert_eq!(effective_zstd_level(100, &envelope(1.0, 0.0)), 13);
    }
}
