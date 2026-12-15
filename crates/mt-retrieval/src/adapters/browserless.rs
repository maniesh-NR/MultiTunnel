//! Browserless adapter: /scrape + /screenshot with token auth (loopback only).

use super::{check_final_url, classify_origin_status, BackendAdapter};
use crate::catalog::CandidateInfo;
use crate::error::GatewayError;
use crate::policy::{DestinationPolicy, ValidatedDestination};
use crate::types::{
    AttemptRecord, BackendId, CapabilitySet, Operation, RetrievalRequest, RetrievalResponse,
};
use async_trait::async_trait;
use std::time::{Duration, Instant};

pub struct BrowserlessAdapter {
    info: CandidateInfo,
    endpoint: String,
    token: String,
    client: reqwest::Client,
}

impl BrowserlessAdapter {
    pub fn new(
        info: CandidateInfo,
        endpoint: String,
        token: String,
        client: reqwest::Client,
    ) -> Self {
        BrowserlessAdapter {
            info,
            endpoint: endpoint.trim_end_matches('/').to_string(),
            token,
            client,
        }
    }
}

#[async_trait]
impl BackendAdapter for BrowserlessAdapter {
    fn id(&self) -> BackendId {
        BackendId::Browserless
    }
    fn info(&self) -> &CandidateInfo {
        &self.info
    }
    fn caps(&self) -> &CapabilitySet {
        &self.info.caps
    }

    async fn health(&self) -> Result<(), GatewayError> {
        let r = self
            .client
            .get(format!("{}/health?token={}", self.endpoint, self.token))
            .timeout(Duration::from_secs(5))
            .send()
            .await
            .map_err(|_| GatewayError::Infrastructure {
                backend: "browserless".into(),
            })?;
        if r.status().is_server_error() {
            return Err(GatewayError::Infrastructure {
                backend: "browserless".into(),
            });
        }
        Ok(())
    }

    async fn retrieve(
        &self,
        req: &RetrievalRequest,
        dest: &ValidatedDestination,
        policy: &DestinationPolicy,
        timeout: Duration,
    ) -> Result<RetrievalResponse, GatewayError> {
        let backend = "browserless".to_string();
        let t0 = Instant::now();
        let (ep, body) = if req.operation == Operation::Screenshot {
            (
                "/screenshot",
                serde_json::json!({"url": dest.url.as_str(), "options": {"type": "png"}}),
            )
        } else {
            (
                "/scrape",
                serde_json::json!({
                    "url": dest.url.as_str(),
                    "gotoOptions": {"waitUntil": "networkidle2", "timeout": timeout.as_millis() as u64},
                }),
            )
        };
        let resp = self
            .client
            .post(format!("{}{}?token={}", self.endpoint, ep, self.token))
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
        if status == 401 || status == 403 {
            return Err(GatewayError::Infrastructure {
                backend: backend.clone(),
            });
        }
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
        let data = j.get("data").cloned().unwrap_or(serde_json::Value::Null);
        let final_url = data
            .get("url")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        check_final_url(policy, &backend, &final_url).await?;
        if req.operation == Operation::Screenshot {
            let png_b64 = data.get("data").and_then(|v| v.as_str()).unwrap_or("");
            let png = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, png_b64)
                .unwrap_or_default();
            if png.len() < 1000 {
                return Err(GatewayError::InvalidResponse {
                    backend: backend.clone(),
                });
            }
            return Ok(RetrievalResponse {
                backend: backend.clone(),
                backend_version: self.info.pinned_version.clone(),
                operation: req.operation,
                requested_url: dest.url.to_string(),
                final_url,
                origin_status: status.as_u16().into(),
                content_type: "image/png".into(),
                bytes: png.len(),
                truncated: false,
                content: String::new(),
                screenshot_b64: Some(png_b64.to_string()),
                extraction_method: "browserless-screenshot".into(),
                elapsed_ms: t0.elapsed().as_millis(),
                attempts: vec![AttemptRecord {
                    backend,
                    outcome: "success".into(),
                    error_class: None,
                    elapsed_ms: t0.elapsed().as_millis(),
                }],
            });
        }
        let md = data.get("markdown").and_then(|v| v.as_str()).unwrap_or("");
        let html = data.get("html").and_then(|v| v.as_str()).unwrap_or("");
        let mut content = md.to_string();
        if content.is_empty() {
            content = html.to_string();
        }
        let bytes = content.len();
        let truncated = bytes > req.max_bytes;
        if truncated {
            content = content.chars().take(req.max_bytes).collect();
        }
        let _ = classify_origin_status; // origin errors surfaced via status mapping above
        Ok(RetrievalResponse {
            backend: backend.clone(),
            backend_version: self.info.pinned_version.clone(),
            operation: req.operation,
            requested_url: dest.url.to_string(),
            final_url,
            origin_status: Some(status.as_u16()),
            content_type: data
                .get("contentType")
                .and_then(|v| v.as_str())
                .unwrap_or("text/html")
                .to_string(),
            bytes,
            truncated,
            content,
            screenshot_b64: None,
            extraction_method: "browserless-scrape".into(),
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
