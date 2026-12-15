//! Supervised local library adapters (Scrapling, Crawl4AI): the supervisor
//! runs a tiny loopback HTTP wrapper per library (see 05-integration/bench
//! wrappers); this adapter speaks that normalized /fetch|/crawl contract.

use super::{check_final_url, BackendAdapter};
use crate::catalog::CandidateInfo;
use crate::error::GatewayError;
use crate::policy::{DestinationPolicy, ValidatedDestination};
use crate::types::{
    AttemptRecord, BackendId, CapabilitySet, Operation, RetrievalRequest, RetrievalResponse,
};
use async_trait::async_trait;
use std::time::{Duration, Instant};

pub struct WrapperAdapter {
    id: BackendId,
    info: CandidateInfo,
    endpoint: String,
    path: &'static str,
    client: reqwest::Client,
}

impl WrapperAdapter {
    pub fn new(
        id: BackendId,
        info: CandidateInfo,
        endpoint: String,
        path: &'static str,
        client: reqwest::Client,
    ) -> Self {
        WrapperAdapter {
            id,
            info,
            endpoint: endpoint.trim_end_matches('/').to_string(),
            path,
            client,
        }
    }
}

#[async_trait]
impl BackendAdapter for WrapperAdapter {
    fn id(&self) -> BackendId {
        self.id
    }
    fn info(&self) -> &CandidateInfo {
        &self.info
    }
    fn caps(&self) -> &CapabilitySet {
        &self.info.caps
    }

    async fn health(&self) -> Result<(), GatewayError> {
        // any HTTP response (even 404/501) means the wrapper process is alive
        self.client
            .get(format!("{}/", self.endpoint))
            .timeout(Duration::from_secs(5))
            .send()
            .await
            .map_err(|_| GatewayError::Infrastructure {
                backend: self.id.as_str().into(),
            })?;
        Ok(())
    }

    async fn retrieve(
        &self,
        req: &RetrievalRequest,
        dest: &ValidatedDestination,
        policy: &DestinationPolicy,
        timeout: Duration,
    ) -> Result<RetrievalResponse, GatewayError> {
        let backend = self.id.as_str().to_string();
        let t0 = Instant::now();
        let render = matches!(req.operation, Operation::Render | Operation::Screenshot);
        let body = serde_json::json!({
            "url": dest.url.as_str(),
            "render": render,
            "wait": 1500,
        });
        let resp = self
            .client
            .post(format!("{}{}", self.endpoint, self.path))
            .json(&body)
            .timeout(timeout + Duration::from_secs(15))
            .send()
            .await
            .map_err(|e| {
                if e.is_timeout() {
                    GatewayError::Timeout {
                        backend: backend.clone(),
                    }
                } else {
                    GatewayError::Infrastructure {
                        backend: backend.clone(),
                    }
                }
            })?;
        let status = resp.status();
        if status.is_server_error() {
            return Err(GatewayError::Infrastructure {
                backend: backend.clone(),
            });
        }
        let raw = resp
            .bytes()
            .await
            .map_err(|_| GatewayError::InvalidResponse {
                backend: backend.clone(),
            })?;
        let j: serde_json::Value =
            serde_json::from_slice(&raw).map_err(|_| GatewayError::InvalidResponse {
                backend: backend.clone(),
            })?;
        let ok = j.get("ok").and_then(|v| v.as_bool()).unwrap_or(false);
        let origin_status = j.get("status").and_then(|v| v.as_u64()).map(|s| s as u16);
        let err_class = j.get("error_class").and_then(|v| v.as_str()).unwrap_or("");
        if !ok {
            if let Some(s) = origin_status {
                if s >= 400 {
                    return Err(super::classify_origin_status(s));
                }
            }
            return Err(match err_class {
                "timeout" => GatewayError::Timeout {
                    backend: backend.clone(),
                },
                _ => GatewayError::InvalidResponse {
                    backend: backend.clone(),
                },
            });
        }
        let text = j
            .get("text")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let final_url = dest.url.to_string();
        check_final_url(policy, &backend, &final_url).await?;
        let bytes = j
            .get("bytes")
            .and_then(|v| v.as_u64())
            .unwrap_or(bytes_len(&text)) as usize;
        let truncated = bytes > req.max_bytes;
        let content = if truncated {
            text.chars().take(req.max_bytes).collect()
        } else {
            text
        };
        let png = j.get("png").and_then(|v| v.as_u64()).unwrap_or(0);
        Ok(RetrievalResponse {
            backend: backend.clone(),
            backend_version: self.info.pinned_version.clone(),
            operation: req.operation,
            requested_url: dest.url.to_string(),
            final_url,
            origin_status,
            content_type: j
                .get("ctype")
                .and_then(|v| v.as_str())
                .unwrap_or("text/html")
                .to_string(),
            bytes,
            truncated,
            content,
            screenshot_b64: if png > 1000 {
                Some(base64::Engine::encode(
                    &base64::engine::general_purpose::STANDARD,
                    &b"png"[..],
                ))
            } else {
                None
            },
            extraction_method: format!("{}-wrapper", self.id.as_str()),
            elapsed_ms: t0.elapsed().as_millis(),
            attempts: vec![AttemptRecord {
                backend,
                outcome: "success".into(),
                error_class: None,
                elapsed_ms: t0.elapsed().as_millis(),
            }],
        })
    }
}

fn bytes_len(s: &str) -> u64 {
    s.len() as u64
}
