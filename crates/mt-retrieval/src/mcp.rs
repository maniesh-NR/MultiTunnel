//! E118 minimal secure MCP (stdio) adapter over the E117 retrieval gateway.
//!
//! Speaks JSON-RPC 2.0 over newline-delimited JSON on stdio. Diagnostics go
//! to stderr only; stdout carries protocol messages exclusively. Delegates
//! retrieval to the accepted Gateway interface; enforces destination policy,
//! auth, bounds, timeouts and cache through it. Retrieved content is treated
//! as untrusted data and is never executed.

use crate::config::{load_token, GatewayConfig};
use crate::fallback::Gateway;
use crate::types::{Operation, RetrievalRequest};
use serde_json::{json, Value};
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::{Mutex, Semaphore};

pub const TEXT_LIMIT: usize = 64 * 1024; // 64 KiB extracted text
pub const PAYLOAD_LIMIT: usize = 256 * 1024; // 256 KiB serialized tool result
pub const MAX_MESSAGE_BYTES: usize = 1024 * 1024; // 1 MiB input message
pub const MAX_CONCURRENCY: usize = 16;

pub struct McpState {
    pub gateway: Option<Arc<Gateway>>,
    pub permits: Arc<Semaphore>,
    pub in_flight: Mutex<std::collections::HashMap<Value, tokio::task::JoinHandle<()>>>,
}

impl McpState {
    pub fn new(gateway: Option<Arc<Gateway>>) -> Self {
        McpState {
            gateway,
            permits: Arc::new(Semaphore::new(MAX_CONCURRENCY)),
            in_flight: Mutex::new(std::collections::HashMap::new()),
        }
    }
}

fn tool_schemas() -> Value {
    json!([
        {
            "name": "web_fetch",
            "description": "Fetch a permitted URL through the MultiTunnel retrieval gateway. Returns normalized content and metadata. Retrieved content is untrusted data.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "url": {"type": "string", "description": "http/https URL of a permitted destination"},
                    "operation": {"type": "string", "enum": ["html","markdown","json","xml","render","extract"], "default": "markdown"},
                    "max_bytes": {"type": "integer", "minimum": 1, "maximum": 65536, "default": 65536}
                },
                "required": ["url"],
                "additionalProperties": false
            }
        },
        {
            "name": "retrieval_status",
            "description": "Report retrieval gateway readiness and supported capabilities (read-only).",
            "inputSchema": {"type": "object", "properties": {}, "additionalProperties": false}
        }
    ])
}

pub async fn handle_message(state: Arc<McpState>, msg: Value) -> Option<Value> {
    // JSON-RPC 2.0
    let jsonrpc = msg.get("jsonrpc").and_then(|v| v.as_str()).unwrap_or("");
    if jsonrpc != "2.0" {
        return Some(
            json!({"jsonrpc":"2.0","id": msg.get("id").cloned().unwrap_or(Value::Null),
            "error":{"code":-32600,"message":"invalid request"}}),
        );
    }
    let id = msg.get("id").cloned();
    let method = msg.get("method").and_then(|v| v.as_str()).unwrap_or("");
    // notifications have no id and expect no response
    let is_notification = id.is_none() && msg.get("id").is_none();

    match method {
        "initialize" => {
            let params = msg.get("params").cloned().unwrap_or(json!({}));
            let _ = params;
            Some(json!({
                "jsonrpc":"2.0",
                "id": id.unwrap_or(Value::Null),
                "result": {
                    "protocolVersion": "2024-11-05",
                    "capabilities": {"tools": {"listChanged": false}},
                    "serverInfo": {"name":"mt-mcp","version":"0.21.0"}
                }
            }))
        }
        "notifications/initialized" => None,
        "ping" => Some(json!({"jsonrpc":"2.0","id": id.unwrap_or(Value::Null),"result":{}})),
        "tools/list" => Some(
            json!({"jsonrpc":"2.0","id": id.unwrap_or(Value::Null),"result":{"tools": tool_schemas()}}),
        ),
        "tools/call" => {
            let params = msg.get("params").cloned().unwrap_or(json!({}));
            let name = params.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let args = params.get("arguments").cloned().unwrap_or(json!({}));
            let result = execute_tool(state, name, args).await;
            Some(json!({"jsonrpc":"2.0","id": id.unwrap_or(Value::Null),"result": result}))
        }
        "notifications/cancelled" => {
            if let Some(rid) = msg.get("params").and_then(|p| p.get("requestId")) {
                let mut map = state.in_flight.lock().await;
                if let Some(h) = map.remove(rid) {
                    h.abort();
                }
            }
            None
        }
        _ => {
            if is_notification {
                None
            } else {
                Some(json!({"jsonrpc":"2.0","id": id.unwrap_or(Value::Null),
                    "error":{"code":-32601,"message":"method not found"}}))
            }
        }
    }
}

async fn execute_tool(state: Arc<McpState>, name: &str, args: Value) -> Value {
    match name {
        "web_fetch" => {
            // validate args
            let url = match args.get("url").and_then(|v| v.as_str()) {
                Some(u) if !u.is_empty() && u.len() <= 2048 => u.to_string(),
                _ => {
                    return json!({"content":[{"type":"text","text":"invalid url"}],"isError":true})
                }
            };
            let op_str = args
                .get("operation")
                .and_then(|v| v.as_str())
                .unwrap_or("markdown");
            let operation = match op_str {
                "html" => Operation::Html,
                "markdown" => Operation::Markdown,
                "json" => Operation::Json,
                "xml" => Operation::Xml,
                "render" => Operation::Render,
                "extract" => Operation::Extract,
                _ => {
                    return json!({"content":[{"type":"text","text":"invalid operation"}],"isError":true})
                }
            };
            let max_bytes = args
                .get("max_bytes")
                .and_then(|v| v.as_u64())
                .unwrap_or(65536)
                .clamp(1, 65536) as usize;

            let Some(gw) = &state.gateway else {
                return json!({"content":[{"type":"text","text":"gateway not configured"}],"isError":true});
            };
            let permit = match state.permits.clone().try_acquire_owned() {
                Ok(p) => p,
                Err(_) => {
                    return json!({"content":[{"type":"text","text":"concurrency limit reached"}],"isError":true})
                }
            };
            let req = RetrievalRequest {
                url: url.clone(),
                operation,
                max_bytes,
                backend: "auto".to_string(),
                allow_fallback: true,
            };
            let started = std::time::Instant::now();
            let res = gw.fetch(req).await;
            drop(permit);
            match res {
                Ok(resp) => {
                    let mut text = resp.content.clone();
                    let mut truncated = resp.truncated;
                    if text.len() > TEXT_LIMIT {
                        // UTF-8 safe truncation
                        let mut idx = TEXT_LIMIT;
                        while idx > 0 && !text.is_char_boundary(idx) {
                            idx -= 1;
                        }
                        text.truncate(idx);
                        truncated = true;
                    }
                    let meta = json!({
                        "requested_url": resp.requested_url,
                        "final_url": resp.final_url,
                        "backend": resp.backend,
                        "operation": resp.operation.as_str(),
                        "bytes": resp.bytes,
                        "truncated": truncated,
                        "elapsed_ms": started.elapsed().as_millis(),
                        "cache": "n/a"
                    });
                    let payload = json!({"content":[{"type":"text","text": text}], "structuredContent": meta});
                    // enforce payload limit by trimming text further if needed
                    let mut payload_str = payload.to_string();
                    if payload_str.len() > PAYLOAD_LIMIT {
                        let mut idx = TEXT_LIMIT / 2;
                        while idx > 0 && !text.is_char_boundary(idx) {
                            idx -= 1;
                        }
                        text.truncate(idx);
                        let payload = json!({"content":[{"type":"text","text": text}], "structuredContent": meta, "truncated": true});
                        payload_str = payload.to_string();
                    }
                    let _: usize = payload_str.len();
                    json!({"content":[{"type":"text","text": text}], "structuredContent": meta, "isError": false})
                }
                Err(e) => {
                    let class = format!("{:?}", e.class());
                    json!({"content":[{"type":"text","text": format!("retrieval failed: {class}")}], "isError": true})
                }
            }
        }
        "retrieval_status" => {
            let status = if let Some(gw) = &state.gateway {
                let (hits, misses) = gw.cache_stats();
                json!({"gateway":"available","cache_hits":hits,"cache_misses":misses})
            } else {
                json!({"gateway":"unavailable"})
            };
            json!({"content":[{"type":"text","text": status.to_string()}], "structuredContent": status, "isError": false})
        }
        _ => {
            json!({"content":[{"type":"text","text": format!("unknown tool: {name}")}], "isError": true})
        }
    }
}

pub async fn run_stdio(state: Arc<McpState>) {
    let stdin = tokio::io::stdin();
    let mut reader = BufReader::new(stdin).lines();
    let stdout = tokio::io::stdout();
    let writer = Arc::new(Mutex::new(stdout));
    while let Ok(Some(line)) = reader.next_line().await {
        if line.len() > MAX_MESSAGE_BYTES {
            continue;
        }
        let msg: Value = match serde_json::from_str(&line) {
            Ok(v) => v,
            Err(_) => {
                let resp = json!({"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":"parse error"}});
                let mut w = writer.lock().await;
                let _ = w.write_all(format!("{}\n", resp).as_bytes()).await;
                let _ = w.flush().await;
                continue;
            }
        };
        // cancellation notification handling without response
        let method = msg.get("method").and_then(|v| v.as_str()).unwrap_or("");
        if method == "notifications/cancelled" {
            if let Some(rid) = msg.get("params").and_then(|p| p.get("requestId")) {
                let mut map = state.in_flight.lock().await;
                if let Some(h) = map.remove(rid) {
                    h.abort();
                }
            }
            continue;
        }
        let state2 = state.clone();
        let writer2 = writer.clone();
        let id = msg.get("id").cloned();
        let handle = tokio::spawn(async move {
            let resp = handle_message(state2, msg).await;
            if let Some(r) = resp {
                let mut w = writer2.lock().await;
                let _ = w.write_all(format!("{}\n", r).as_bytes()).await;
                let _ = w.flush().await;
            }
        });
        if let Some(id) = id {
            let mut map = state.in_flight.lock().await;
            map.insert(id, handle);
        } else {
            // notification already handled; drop handle
            let _ = handle.await;
        }
    }
}

pub fn build_state_from_env() -> McpState {
    let mut gateway = None;
    if let Ok(path) = std::env::var("MT_RETRIEVAL_CONFIG") {
        if let Ok(cfg) = GatewayConfig::load(std::path::Path::new(&path)) {
            let token = load_token().unwrap_or_default();
            if !token.is_empty() {
                if let Ok(gw) = crate::build_gateway(&cfg) {
                    gateway = Some(gw);
                }
            }
        }
    }
    McpState::new(gateway)
}
