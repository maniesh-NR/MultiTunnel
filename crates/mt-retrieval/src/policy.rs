//! E75 destination policy (§16): enforced at the gateway, which is the actual
//! network boundary every adapter goes through. Rules:
//! - only http/https schemes, no userinfo, no non-standard ports beyond the
//!   service allowlist is NOT applied here — ports are allowed but hosts are
//!   resolved and every resolved IP is checked;
//! - deny loopback, private (RFC1918 + CGNAT + ULA), link-local (incl.
//!   169.254.169.254 GCP metadata), unspecified, multicast, documentation
//!   ranges — UNLESS the host (or IP literal) is explicitly allowlisted
//!   (owner-controlled fixtures / permitted destinations);
//! - the metadata IP is denied even for allowlisted hosts (anti-rebinding);
//! - after retrieval, the backend-reported FINAL url is re-validated, so a
//!   redirect to a denied target is rejected and its content discarded.
//!
//! IMPLEMENTATION NOTES: url::Url normalizes numeric/hex/octal IPv4 literals
//! (e.g. 2130706433) to dotted form, so parsing the host as IpAddr first
//! catches those encodings. DNS is resolved with tokio and EVERY address is
//! checked; adapters pin the validated address via reqwest `resolve()` so the
//! connection cannot rebind to a different IP.

use crate::error::GatewayError;
use std::net::IpAddr;
use std::str::FromStr;
use url::Url;

/// GCP/metadata and other always-denied endpoints.
const METADATA_V4: IpAddr = IpAddr::V4(std::net::Ipv4Addr::new(169, 254, 169, 254));

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct DestinationPolicy {
    /// Hosts (or IP literals) the owner explicitly permits, e.g.
    /// "localhost", "127.0.0.1", "172.17.0.1" for the benchmark fixtures.
    #[serde(default)]
    pub allowed_hosts: Vec<String>,
    /// When false, even allowlisted hosts may not resolve to loopback/private
    /// (production default true = benchmark fixtures need it; the gateway
    /// deployment ships with the fixture hosts allowlisted ONLY in benchmark
    /// configs).
    #[serde(default = "default_true")]
    pub allow_private_for_allowed: bool,
    /// Hard cap on redirect hops the gateway itself will follow.
    #[serde(default = "default_max_redirects")]
    pub max_redirects: u8,
}

fn default_true() -> bool {
    true
}
fn default_max_redirects() -> u8 {
    5
}

impl Default for DestinationPolicy {
    fn default() -> Self {
        DestinationPolicy {
            allowed_hosts: Vec::new(),
            allow_private_for_allowed: true,
            max_redirects: 5,
        }
    }
}

/// Outcome of validating a URL: the parsed URL plus the resolved, validated
/// addresses to pin.
#[derive(Debug, Clone)]
pub struct ValidatedDestination {
    pub url: Url,
    pub host: String,
    pub port: u16,
    pub addrs: Vec<IpAddr>,
}

impl DestinationPolicy {
    fn host_allowed(&self, host: &str) -> bool {
        let h = host.to_ascii_lowercase();
        self.allowed_hosts
            .iter()
            .any(|a| a.to_ascii_lowercase() == h)
    }

    /// Is this resolved IP categorically denied (metadata/unspecified/etc.)?
    fn always_denied(ip: IpAddr) -> bool {
        if ip == METADATA_V4 {
            return true;
        }
        match ip {
            IpAddr::V4(v4) => {
                v4.is_unspecified()
                    || v4.is_multicast()
                    || v4.is_broadcast()
                    || v4.octets()[0] == 0 // 0.0.0.0/8
                    || v4.octets()[0] == 100 && (v4.octets()[1] & 0xC0) == 64 // 100.64/10 CGNAT
                    || v4.octets()[0] == 192 && v4.octets()[1] == 0 && v4.octets()[2] == 0 // 192.0.0/24
                    || v4.octets()[0] == 198 && (v4.octets()[1] == 18 || v4.octets()[1] == 19) // benchmark
                    || v4.octets()[0] == 203 && v4.octets()[1] == 0 && v4.octets()[2] == 113 // TEST-NET-3
                    || v4.octets()[0] == 192 && v4.octets()[1] == 0 && v4.octets()[2] == 2 // TEST-NET-1
                    || v4.octets()[0] == 198 && v4.octets()[1] == 51 && v4.octets()[2] == 100
                // TEST-NET-2
            }
            IpAddr::V6(v6) => v6.is_unspecified() || v6.is_multicast(),
        }
    }

    fn denied_by_default(ip: IpAddr) -> bool {
        if Self::always_denied(ip) {
            return true;
        }
        match ip {
            IpAddr::V4(v4) => v4.is_loopback() || v4.is_private() || v4.is_link_local(),
            IpAddr::V6(v6) => {
                // ULA fc00::/7
                let ula = (v6.segments()[0] & 0xfe00) == 0xfc00;
                v6.is_loopback() || v6.is_unicast_link_local() || ula
            }
        }
    }

    /// Validate a destination URL. Async because of DNS resolution.
    pub async fn validate(&self, raw: &str) -> Result<ValidatedDestination, GatewayError> {
        let url = Url::parse(raw).map_err(|_| GatewayError::PolicyDenied {
            host_len: raw.len(),
            why: "unparseable url",
        })?;
        let host_len = url.host_str().map(|h| h.len()).unwrap_or(0);
        let deny = |why: &'static str| GatewayError::PolicyDenied { host_len, why };
        match url.scheme() {
            "http" | "https" => {}
            _ => return Err(deny("scheme not http/https")),
        }
        if !url.username().is_empty() || url.password().is_some() {
            return Err(deny("userinfo not allowed"));
        }
        let host = url
            .host_str()
            .ok_or_else(|| deny("missing host"))?
            .to_string();
        let port = url.port_or_known_default().ok_or_else(|| deny("no port"))?;
        // url::Url keeps the brackets on IPv6 hosts ("[::1]"); strip them for
        // IP parsing and allowlist comparison.
        let host_ip = host
            .strip_prefix('[')
            .and_then(|h| h.strip_suffix(']'))
            .unwrap_or(&host);
        // Anti-obfuscation: `url` normalizes numeric/hex/octal IPv4 literals
        // (2130706433, 0x7f000001, 0177.0.0.1) to dotted form, so compare the
        // RAW spelling from the request: if the host is an IP literal but the
        // raw spelling differs from the canonical one, deny unless the raw
        // spelling itself is allowlisted. An obfuscated encoding of an
        // allowlisted IP must never slip past the literal allowlist.
        let raw_authority = raw
            .split_once("://")
            .map(|(_, rest)| rest)
            .unwrap_or(raw)
            .split(['/', '?', '#'])
            .next()
            .unwrap_or("")
            .rsplit('@')
            .next()
            .unwrap_or("");
        let raw_host = if let Some(inner) = raw_authority.strip_prefix('[') {
            // IPv6 literal: keep the full address between the brackets
            inner.split(']').next().unwrap_or("").to_string()
        } else {
            raw_authority.split(':').next().unwrap_or("").to_string()
        };
        if IpAddr::from_str(host_ip).is_ok() && raw_host != host_ip && !self.host_allowed(&raw_host)
        {
            return Err(deny("non-canonical ip literal denied"));
        }
        let allowed = self.host_allowed(&host) || self.host_allowed(host_ip);
        // IP literal (url crate already normalized odd encodings)?
        let addrs: Vec<IpAddr> = if let Ok(ip) = IpAddr::from_str(host_ip) {
            vec![ip]
        } else {
            tokio::net::lookup_host((host.as_str(), port))
                .await
                .map_err(|_| deny("dns resolution failed"))?
                .map(|sa| sa.ip())
                .collect()
        };
        if addrs.is_empty() {
            return Err(deny("dns resolved to zero addresses"));
        }
        for ip in &addrs {
            if Self::always_denied(*ip) {
                return Err(deny("metadata/special address denied"));
            }
            if Self::denied_by_default(*ip) && !(allowed && self.allow_private_for_allowed) {
                return Err(deny("loopback/private/link-local denied"));
            }
        }
        Ok(ValidatedDestination {
            url,
            host,
            port,
            addrs,
        })
    }

    /// Re-validate a backend-reported final URL (redirect target check).
    pub async fn validate_final(&self, raw: &str) -> Result<(), GatewayError> {
        self.validate(raw).await.map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn policy(allowed: &[&str]) -> DestinationPolicy {
        DestinationPolicy {
            allowed_hosts: allowed.iter().map(|s| s.to_string()).collect(),
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn non_canonical_ip_literals_denied_even_when_canonical_allowlisted() {
        let p = policy(&["127.0.0.1", "localhost"]);
        // numeric / hex / octal encodings of the allowlisted 127.0.0.1
        assert!(p.validate("http://2130706433:18500/x").await.is_err());
        assert!(p.validate("http://0x7f000001:18500/x").await.is_err());
        assert!(p.validate("http://0177.0.0.1:18500/x").await.is_err());
        // canonical spelling still works
        assert!(p.validate("http://127.0.0.1:18500/x").await.is_ok());
        // IPv6 loopback not allowlisted here -> denied; allowlisted -> ok
        assert!(p.validate("http://[::1]:18500/x").await.is_err());
        let p6 = policy(&["::1"]);
        assert!(p6.validate("http://[::1]:18500/x").await.is_ok());
    }

    #[tokio::test]
    async fn metadata_denied_even_when_allowlisted() {
        let p = policy(&["169.254.169.254"]);
        let r = p.validate("http://169.254.169.254/latest/meta-data").await;
        assert!(matches!(r, Err(GatewayError::PolicyDenied { .. })));
    }

    #[tokio::test]
    async fn loopback_denied_by_default() {
        let p = policy(&[]);
        for u in [
            "http://127.0.0.1:18500/x",
            "http://2130706433:18500/x", // numeric 127.0.0.1
            "http://0x7f000001:18500/x",
            "http://localhost:18500/x",
            "http://[::1]:18500/x",
        ] {
            assert!(p.validate(u).await.is_err(), "should deny {u}");
        }
    }

    #[tokio::test]
    async fn allowlisted_fixture_hosts_pass() {
        let p = policy(&["127.0.0.1", "172.17.0.1", "localhost"]);
        assert!(p
            .validate("http://127.0.0.1:18500/static.html")
            .await
            .is_ok());
        assert!(p
            .validate("http://172.17.0.1:18500/data.json")
            .await
            .is_ok());
        assert!(p.validate("http://localhost:18500/x").await.is_ok());
    }

    #[tokio::test]
    async fn private_rfc1918_denied_unless_allowlisted() {
        let p = policy(&[]);
        assert!(p.validate("http://10.0.0.5/").await.is_err());
        assert!(p.validate("http://192.168.1.1/").await.is_err());
        assert!(p.validate("http://172.16.0.9/").await.is_err());
        let p2 = policy(&["10.0.0.5"]);
        assert!(p2.validate("http://10.0.0.5/").await.is_ok());
    }

    #[tokio::test]
    async fn scheme_and_userinfo_rejected() {
        let p = policy(&["127.0.0.1"]);
        assert!(p.validate("file:///etc/passwd").await.is_err());
        assert!(p
            .validate("http://user:pass@127.0.0.1:18500/")
            .await
            .is_err());
        assert!(p.validate("not a url").await.is_err());
    }

    #[tokio::test]
    async fn public_documentation_ip_denied() {
        // RFC 5737 TEST-NET must never be a real destination.
        let p = policy(&[]);
        assert!(p.validate("http://203.0.113.10/").await.is_err());
    }
}
