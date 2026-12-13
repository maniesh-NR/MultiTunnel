//! Firecrawl self-hosted adapter: POST /v1/scrape with self-issued bearer key.

use super::{check_final_url, classify_origin_status, BackendAdapter};
use crate::catalog::CandidateInfo;
use crate::error::GatewayError;
use crate::policy::{DestinationPolicy, ValidatedDestination};
use crate::types::{
    AttemptRecord, BackendId, CapabilitySet, Operation, RetrievalRequest, RetrievalResponse,
};
use async_trait::async_trait;
use std::time::{Duration, Instant};

pub struct FirecrawlAdapter {
    info: CandidateInfo,
    endpoint: String,
    api_key: String,
    client: reqwest::Client,
}

impl FirecrawlAdapter {
    pub fn new(
        info: CandidateInfo,
        endpoint: String,
        api_key: String,
        client: reqwest::Client,
    ) -> Self {
        FirecrawlAdapter {
            info,
            endpoint: endpoint.trim_end_matches('/').to_string(),
            api_key,
            client,
        }
    }
}

#[async_trait]
impl BackendAdapter for FirecrawlAdapter {
    fn id(&self) -> BackendId {
        BackendId::Firecrawl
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
            .get(format!("{}/", self.endpoint))
            .timeout(Duration::from_secs(5))
            .send()
            .await
            .map_err(|_| GatewayError::Infrastructure {
                backend: "firecrawl".into(),
            })?;
        if r.status().is_server_error() {
            return Err(GatewayError::Infrastructure {
                backend: "firecrawl".into(),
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
        let backend = "firecrawl".to_string();
        let t0 = Instant::now();
        let formats: Vec<&str> = match req.operation {
            Operation::Screenshot => vec!["screenshot"],
            Operation::Json => vec!["json", "markdown", "html"],
            _ => vec!["markdown", "html"],
        };
        let body = serde_json::json!({
            "url": dest.url.as_str(),
            "formats": formats,
            "timeout": timeout.as_millis() as u64,
        });
        let resp = self
            .client
            .post(format!("{}/v1/scrape", self.endpoint))
            .bearer_auth(&self.api_key)
            .json(&body)
            .timeout(timeout + Duration::from_secs(20))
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
        if !j.get("success").and_then(|v| v.as_bool()).unwrap_or(false) {
            let msg = j
                .get("error")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            if status == 429 || msg.contains("rate") {
                return Err(GatewayError::DestinationRateLimited);
            }
            if status == 402 || msg.contains("credits") {
                return Err(GatewayError::DestinationDenied {
                    status: Some(status.as_u16()),
                });
            }
            return Err(classify_origin_status(status.as_u16()));
        }
        let data = j.get("data").cloned().unwrap_or(serde_json::Value::Null);
        let meta = data
            .get("metadata")
            .cloned()
            .unwrap_or(serde_json::Value::Null);
        let final_url = meta
            .get("url")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        check_final_url(policy, &backend, &final_url).await?;
        let (content, shot, ctype, method) = if req.operation == Operation::Screenshot {
            (
                String::new(),
                data.get("screenshot")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string()),
                "image/png",
                "firecrawl-screenshot",
            )
        } else {
            let md = data.get("markdown").and_then(|v| v.as_str()).unwrap_or("");
            let html = data.get("html").and_then(|v| v.as_str()).unwrap_or("");
            let mut c = md.to_string();
            if c.is_empty() {
                c = html.to_string();
            }
            (
                c,
                None,
                data.get("metadata")
                    .and_then(|m| m.get("contentType"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("text/html"),
                "firecrawl-v1",
            )
        };
        let bytes = content.len();
        let truncated = bytes > req.max_bytes;
        let content = if truncated {
            content.chars().take(req.max_bytes).collect()
        } else {
            content
        };
        Ok(RetrievalResponse {
            backend: backend.clone(),
            backend_version: self.info.pinned_version.clone(),
            operation: req.operation,
            requested_url: dest.url.to_string(),
            final_url,
            origin_status: meta
                .get("statusCode")
                .and_then(|v| v.as_u64())
                .map(|s| s as u16),
            content_type: ctype.to_string(),
            bytes,
            truncated,
            content,
            screenshot_b64: shot,
            extraction_method: method.into(),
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
