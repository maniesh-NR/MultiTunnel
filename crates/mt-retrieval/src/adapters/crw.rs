//! fastCRW adapter: speaks MCP (JSON-RPC 2.0 over stdio, newline-delimited)
//! to a supervised `npx crw-mcp` child process. Tool schemas are discovered
//! via tools/list so the gateway never hard-codes upstream argument names.

use super::{check_final_url, BackendAdapter};
use crate::catalog::CandidateInfo;
use crate::error::GatewayError;
use crate::policy::{DestinationPolicy, ValidatedDestination};
use crate::types::{
    AttemptRecord, BackendId, CapabilitySet, Operation, RetrievalRequest, RetrievalResponse,
};
use async_trait::async_trait;
use std::process::Stdio;
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::Mutex;

struct McpSession {
    child: Child,
    stdin: tokio::process::ChildStdin,
    lines: BufReader<tokio::process::ChildStdout>,
    next_id: u64,
}

impl McpSession {
    async fn spawn(cmd: &[String]) -> Result<McpSession, GatewayError> {
        let backend = "fastcrw".to_string();
        if cmd.is_empty() {
            return Err(GatewayError::BadRequest(
                "fastcrw command not configured".into(),
            ));
        }
        let mut child = Command::new(&cmd[0])
            .args(&cmd[1..])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .map_err(|_| GatewayError::Infrastructure {
                backend: backend.clone(),
            })?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| GatewayError::Infrastructure {
                backend: backend.clone(),
            })?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| GatewayError::Infrastructure {
                backend: backend.clone(),
            })?;
        Ok(McpSession {
            child,
            stdin,
            lines: BufReader::new(stdout),
            next_id: 1,
        })
    }

    async fn send(&mut self, v: serde_json::Value) -> Result<(), GatewayError> {
        let mut line = serde_json::to_vec(&v).map_err(|_| GatewayError::InvalidResponse {
            backend: "fastcrw".into(),
        })?;
        line.push(b'\n');
        self.stdin
            .write_all(&line)
            .await
            .map_err(|_| GatewayError::Infrastructure {
                backend: "fastcrw".into(),
            })?;
        self.stdin
            .flush()
            .await
            .map_err(|_| GatewayError::Infrastructure {
                backend: "fastcrw".into(),
            })?;
        Ok(())
    }

    async fn read_msg(&mut self, timeout: Duration) -> Result<serde_json::Value, GatewayError> {
        let mut line = String::new();
        let r = tokio::time::timeout(timeout, self.lines.read_line(&mut line))
            .await
            .map_err(|_| GatewayError::Timeout {
                backend: "fastcrw".into(),
            })?
            .map_err(|_| GatewayError::Infrastructure {
                backend: "fastcrw".into(),
            })?;
        if r == 0 {
            return Err(GatewayError::Infrastructure {
                backend: "fastcrw".into(),
            });
        }
        serde_json::from_str(&line).map_err(|_| GatewayError::InvalidResponse {
            backend: "fastcrw".into(),
        })
    }

    async fn call(
        &mut self,
        method: &str,
        params: serde_json::Value,
        timeout: Duration,
    ) -> Result<serde_json::Value, GatewayError> {
        let id = self.next_id;
        self.next_id += 1;
        self.send(
            serde_json::json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}),
        )
        .await?;
        loop {
            let m = self.read_msg(timeout).await?;
            if m.get("id").and_then(|v| v.as_u64()) == Some(id) {
                if let Some(err) = m.get("error") {
                    return Err(GatewayError::InvalidResponse {
                        backend: format!("fastcrw: {}", err),
                    });
                }
                return Ok(m.get("result").cloned().unwrap_or(serde_json::Value::Null));
            }
        }
    }

    async fn initialize(&mut self) -> Result<(), GatewayError> {
        self.call(
            "initialize",
            serde_json::json!({
                "protocolVersion": "2024-11-05",
                "capabilities": {},
                "clientInfo": {"name": "mt-retrieval-gateway", "version": "0.21.0"}
            }),
            Duration::from_secs(120),
        )
        .await?;
        self.send(serde_json::json!({"jsonrpc": "2.0", "method": "notifications/initialized"}))
            .await?;
        Ok(())
    }
}

pub struct CrwAdapter {
    info: CandidateInfo,
    cmd: Vec<String>,
    session: Mutex<Option<McpSession>>,
    tool: Mutex<Option<(String, String)>>, // (tool name, url field)
}

impl CrwAdapter {
    pub fn new(info: CandidateInfo, cmd: Vec<String>) -> Self {
        let cmd = if cmd.is_empty() {
            vec![
                "npx".to_string(),
                "-y".to_string(),
                format!("crw-mcp@{}", info.pinned_version.trim_start_matches('v')),
            ]
        } else {
            cmd
        };
        CrwAdapter {
            info,
            cmd,
            session: Mutex::new(None),
            tool: Mutex::new(None),
        }
    }

    async fn ensure_session(&self) -> Result<(), GatewayError> {
        let mut guard = self.session.lock().await;
        if guard.is_none() {
            let mut s = McpSession::spawn(&self.cmd).await?;
            s.initialize().await?;
            let tools = s
                .call("tools/list", serde_json::json!({}), Duration::from_secs(30))
                .await?
                .get("tools")
                .cloned()
                .unwrap_or(serde_json::Value::Array(vec![]));
            let arr = tools.as_array().cloned().unwrap_or_default();
            let pick = arr
                .iter()
                .find(|t| {
                    let n = t
                        .get("name")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_lowercase();
                    ["crawl", "fetch", "scrape", "read"]
                        .iter()
                        .any(|k| n.contains(k))
                })
                .cloned()
                .or_else(|| arr.first().cloned());
            if let Some(t) = pick {
                let name = t
                    .get("name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let props = t
                    .get("inputSchema")
                    .and_then(|s| s.get("properties"))
                    .and_then(|p| p.as_object())
                    .cloned()
                    .unwrap_or_default();
                let url_field = props
                    .keys()
                    .find(|k| k.to_lowercase().contains("url"))
                    .cloned()
                    .unwrap_or_else(|| "url".to_string());
                *self.tool.lock().await = Some((name, url_field));
            }
            *guard = Some(s);
        }
        Ok(())
    }
}

#[async_trait]
impl BackendAdapter for CrwAdapter {
    fn id(&self) -> BackendId {
        BackendId::Fastcrw
    }
    fn info(&self) -> &CandidateInfo {
        &self.info
    }
    fn caps(&self) -> &CapabilitySet {
        &self.info.caps
    }

    async fn health(&self) -> Result<(), GatewayError> {
        let guard = self.session.lock().await;
        match &*guard {
            Some(s) => {
                if s.child.id().is_some() {
                    Ok(())
                } else {
                    Err(GatewayError::Infrastructure {
                        backend: "fastcrw".into(),
                    })
                }
            }
            None => Err(GatewayError::Infrastructure {
                backend: "fastcrw".into(),
            }),
        }
    }

    async fn retrieve(
        &self,
        req: &RetrievalRequest,
        dest: &ValidatedDestination,
        policy: &DestinationPolicy,
        timeout: Duration,
    ) -> Result<RetrievalResponse, GatewayError> {
        let backend = "fastcrw".to_string();
        if !self.caps().supports(req.operation) && req.operation != Operation::Html {
            return Err(GatewayError::Unsupported {
                backend: backend.clone(),
                operation: req.operation.as_str().into(),
            });
        }
        let t0 = Instant::now();
        self.ensure_session().await?;
        let (tool, url_field) =
            self.tool
                .lock()
                .await
                .clone()
                .ok_or_else(|| GatewayError::InvalidResponse {
                    backend: backend.clone(),
                })?;
        let result = {
            let mut guard = self.session.lock().await;
            let s = guard.as_mut().ok_or_else(|| GatewayError::Infrastructure {
                backend: backend.clone(),
            })?;
            s.call(
                "tools/call",
                serde_json::json!({"name": tool, "arguments": {url_field: dest.url.as_str()}}),
                timeout + Duration::from_secs(30),
            )
            .await?
        };
        let content = result
            .get("content")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        let text: String = content
            .iter()
            .filter(|c| c.get("type").and_then(|v| v.as_str()) == Some("text"))
            .filter_map(|c| c.get("text").and_then(|v| v.as_str()))
            .collect::<Vec<_>>()
            .join("\n");
        let is_error = result
            .get("isError")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        if is_error || text.len() < 20 {
            return Err(GatewayError::InvalidResponse {
                backend: backend.clone(),
            });
        }
        check_final_url(policy, &backend, dest.url.as_str()).await?;
        let bytes = text.len();
        let truncated = bytes > req.max_bytes;
        let content = if truncated {
            text.chars().take(req.max_bytes).collect()
        } else {
            text
        };
        Ok(RetrievalResponse {
            backend: backend.clone(),
            backend_version: self.info.pinned_version.clone(),
            operation: req.operation,
            requested_url: dest.url.to_string(),
            final_url: dest.url.to_string(),
            origin_status: Some(200),
            content_type: "text/markdown".into(),
            bytes,
            truncated,
            content,
            screenshot_b64: None,
            extraction_method: "crw-mcp-tools-call".into(),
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
