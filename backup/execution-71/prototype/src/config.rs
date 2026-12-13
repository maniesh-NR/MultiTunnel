//! Isolated configuration prototype (E70 owner §11 / D42): four
//! serde-defaulted fields; existing settings.json (no fields) loads with
//! compression OFF. Service-side validation rejects unknown values and
//! strength > 100 (D42 design); slider path clamps in the GUI layer.

use serde::{Deserialize, Serialize};

fn default_mode() -> String {
    "automatic".to_string()
}
fn default_algorithm() -> String {
    "automatic".to_string()
}
fn default_strength() -> u8 {
    50
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CompressionSettings {
    #[serde(default)]
    pub compression_enabled: bool,
    #[serde(default = "default_mode")]
    pub compression_mode: String, // "automatic" | "manual"
    #[serde(default = "default_algorithm")]
    pub compression_algorithm: String, // "automatic" | "zstd" | "lz4" (production v1 set)
    #[serde(default = "default_strength")]
    pub compression_strength: u8, // normalized 0..=100
}

impl Default for CompressionSettings {
    fn default() -> Self {
        CompressionSettings {
            compression_enabled: false,
            compression_mode: default_mode(),
            compression_algorithm: default_algorithm(),
            compression_strength: default_strength(),
        }
    }
}

impl CompressionSettings {
    /// Service-side validation (reject, don't silently rewrite, mirroring
    /// the settings unknown-value precedent).
    pub fn validate(&self) -> Result<(), String> {
        if !matches!(self.compression_mode.as_str(), "automatic" | "manual") {
            return Err(format!(
                "unknown compression_mode {:?}",
                self.compression_mode
            ));
        }
        if !matches!(
            self.compression_algorithm.as_str(),
            "automatic" | "zstd" | "lz4"
        ) {
            return Err(format!(
                "unknown compression_algorithm {:?}",
                self.compression_algorithm
            ));
        }
        if self.compression_strength > 100 {
            return Err(format!(
                "compression_strength {} out of range 0..=100",
                self.compression_strength
            ));
        }
        Ok(())
    }

    /// GUI slider path clamp (display-side discipline).
    pub fn clamped_strength(v: u32) -> u8 {
        v.min(100) as u8
    }

    /// Load path (Track E P2-5): parse AND validate, fail closed. A
    /// hand-edited file with an unknown algorithm or strength > 100 is
    /// rejected here (retain last-good / keep compression OFF), never
    /// silently rewritten. (strength is u8: values >255 fail JSON parse
    /// for this slice — also fail-closed, coarser granularity.)
    pub fn load_and_validate(json: &str) -> Result<Self, String> {
        let s: CompressionSettings =
            serde_json::from_str(json).map_err(|e| format!("settings parse: {e}"))?;
        s.validate()?;
        Ok(s)
    }

    /// Exhaustive-deny mapping to a concrete codec preference.
    /// "automatic" = no explicit preference (system chooses within the
    /// negotiated envelope at connection time); unknown strings error.
    pub fn explicit_codec(&self) -> Result<Option<crate::CodecKind>, String> {
        match self.compression_algorithm.as_str() {
            "automatic" => Ok(None),
            "zstd" => Ok(Some(crate::CodecKind::Zstd)),
            "lz4" => Ok(Some(crate::CodecKind::Lz4)),
            other => Err(format!("unknown compression_algorithm {other:?}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_settings_without_fields_load_off() {
        let old = r#"{"theme_seed": 7, "dark_mode": true}"#;
        // Simulate a settings file that only knows unrelated fields by
        // deserializing the compression slice from an object lacking them.
        let v: serde_json::Value = serde_json::from_str(old).unwrap();
        let obj = v.as_object().unwrap();
        let slice: CompressionSettings =
            serde_json::from_value(serde_json::Value::Object(obj.clone())).unwrap();
        assert_eq!(slice, CompressionSettings::default());
        assert!(!slice.compression_enabled);
        slice.validate().unwrap();
    }

    #[test]
    fn defaults_match_serde_and_roundtrip() {
        let s = CompressionSettings {
            compression_enabled: true,
            compression_mode: "manual".into(),
            compression_algorithm: "zstd".into(),
            compression_strength: 80,
        };
        let j = serde_json::to_string(&s).unwrap();
        assert_eq!(serde_json::from_str::<CompressionSettings>(&j).unwrap(), s);
    }

    #[test]
    fn validation_rejects_unknown_and_overrange() {
        let s = CompressionSettings {
            compression_algorithm: "brotli".into(),
            ..CompressionSettings::default()
        };
        assert!(
            s.validate().is_err(),
            "rejected-for-v1 codec must not validate"
        );
        let s = CompressionSettings {
            compression_algorithm: "zstd".into(),
            compression_strength: 250,
            ..CompressionSettings::default()
        };
        assert!(s.validate().is_err());
        assert_eq!(CompressionSettings::clamped_strength(250), 100);
    }

    #[test]
    fn load_path_validates_and_maps_exhaustively() {
        // Old file (no compression fields): loads OFF via the load path.
        let s = CompressionSettings::load_and_validate(r#"{"theme_seed": 7}"#).unwrap();
        assert_eq!(s, CompressionSettings::default());
        // Hand-edited invalid values fail closed at load.
        assert!(
            CompressionSettings::load_and_validate(r#"{"compression_algorithm": "brotli"}"#)
                .is_err()
        );
        assert!(
            CompressionSettings::load_and_validate(r#"{"compression_strength": 250}"#).is_err()
        );
        // Explicit-codec mapping is exhaustive-deny.
        let with = |algorithm: &str| CompressionSettings {
            compression_algorithm: algorithm.into(),
            ..CompressionSettings::default()
        };
        assert_eq!(
            with("automatic").explicit_codec().unwrap(),
            None,
            "automatic = no pref"
        );
        assert_eq!(
            with("zstd").explicit_codec().unwrap(),
            Some(crate::CodecKind::Zstd)
        );
        assert_eq!(
            with("lz4").explicit_codec().unwrap(),
            Some(crate::CodecKind::Lz4)
        );
        assert!(with("snappy").explicit_codec().is_err());
    }
}
