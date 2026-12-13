//! FlareSolverr-compatible /v1 adapters: FlareSolverr, Byparr, Solverr, TRAWL.
//! One implementation parameterized by backend id — the wire shape is the
//! reference API all four support.

use super::{check_final_url, classify_origin_status, BackendAdapter};
use crate::catalog::CandidateInfo;
use crate::error::GatewayError;
use crate::policy::{DestinationPolicy, ValidatedDestination};
use crate::types::{
    AttemptRecord, BackendId, CapabilitySet, Operation, RetrievalRequest, RetrievalResponse,
};
use async_trait::async_trait;
use std::time::{Duration, Instant};

pub struct FsFamilyAdapter {
    id: BackendId,
    info: CandidateInfo,
    endpoint: String,
    client: reqwest::Client,
}

impl FsFamilyAdapter {
    pub fn new(
        id: BackendId,
        info: CandidateInfo,
        endpoint: String,
        client: reqwest::Client,
    ) -> Self {
        FsFamilyAdapter {
            id,
            info,
            endpoint: endpoint.trim_end_matches('/').to_string(),
            client,
        }
    }
}

#[async_trait]
impl BackendAdapter for FsFamilyAdapter {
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
        let r = self
            .client
            .get(format!("{}/", self.endpoint))
            .timeout(Duration::from_secs(5))
            .send()
            .await
            .map_err(|_| GatewayError::Infrastructure {
                backend: self.id.as_str().into(),
            })?;
        if r.status().is_server_error() {
            return Err(GatewayError::Infrastructure {
                backend: self.id.as_str().into(),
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
        let backend = self.id.as_str().to_string();
        let t0 = Instant::now();
        let body = serde_json::json!({
            "cmd": "request.get",
            "url": dest.url.as_str(),
            "maxTimeout": timeout.as_millis() as u64,
        });
        let resp = self
            .client
            .post(format!("{}/v1", self.endpoint))
            .json(&body)
            .timeout(timeout + Duration::from_secs(10))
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
        let raw = resp
            .bytes()
            .await
            .map_err(|_| GatewayError::InvalidResponse {
                backend: backend.clone(),
            })?;
        if status.is_server_error() {
            return Err(GatewayError::Infrastructure {
                backend: backend.clone(),
            });
        }
        let j: serde_json::Value =
            serde_json::from_slice(&raw).map_err(|_| GatewayError::InvalidResponse {
                backend: backend.clone(),
            })?;
        let sol = j
            .get("solution")
            .cloned()
            .unwrap_or(serde_json::Value::Null);
        let origin_status = sol.get("status").and_then(|v| v.as_u64()).map(|s| s as u16);
        let final_url = sol
            .get("url")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        check_final_url(policy, &backend, &final_url).await?;
        match origin_status {
            Some(s) if s >= 400 => return Err(classify_origin_status(s)),
            Some(_) => {}
            None => {
                return Err(GatewayError::InvalidResponse {
                    backend: backend.clone(),
                })
            }
        }
        let html = sol
            .get("response")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let op = req.operation;
        let (content, extraction) = match op {
            Operation::Json | Operation::Xml | Operation::Html | Operation::Extract => {
                (html.clone(), "flaresolverr-v1-html")
            }
            Operation::Render => (html.clone(), "flaresolverr-v1-rendered-html"),
            Operation::Markdown => (html.clone(), "flaresolverr-v1-html-as-text"),
            Operation::Screenshot => {
                return Err(GatewayError::Unsupported {
                    backend: backend.clone(),
                    operation: op.as_str().into(),
                })
            }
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
            operation: op,
            requested_url: dest.url.to_string(),
            final_url,
            origin_status,
            content_type: "text/html".into(),
            bytes,
            truncated,
            content,
            screenshot_b64: None,
            extraction_method: extraction.into(),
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
