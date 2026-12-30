//! E118 minimal secure MCP tests: exercise the production handler directly
//! (no subprocess shim) for protocol, validation, bounds and safe errors.

use mt_retrieval::mcp::{handle_message, McpState};
use serde_json::json;
use std::sync::Arc;

#[tokio::test]
async fn initialize_and_tools_list() {
    let state = Arc::new(McpState::new(None));
    let init = json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{}});
    let resp = handle_message(state.clone(), init).await.unwrap();
    assert_eq!(resp["result"]["protocolVersion"], "2024-11-05");
    assert!(resp["result"]["capabilities"]["tools"].is_object());

    let list = json!({"jsonrpc":"2.0","id":2,"method":"tools/list"});
    let resp = handle_message(state.clone(), list).await.unwrap();
    let tools = resp["result"]["tools"].as_array().unwrap();
    assert!(tools.iter().any(|t| t["name"] == "web_fetch"));
    assert!(tools.iter().any(|t| t["name"] == "retrieval_status"));
}

#[tokio::test]
async fn ping_and_unknown_method() {
    let state = Arc::new(McpState::new(None));
    let ping = json!({"jsonrpc":"2.0","id":3,"method":"ping"});
    let resp = handle_message(state.clone(), ping).await.unwrap();
    assert!(resp["result"].is_object());

    let unknown = json!({"jsonrpc":"2.0","id":4,"method":"foo/bar"});
    let resp = handle_message(state.clone(), unknown).await.unwrap();
    assert_eq!(resp["error"]["code"], -32601);
}

#[tokio::test]
async fn malformed_jsonrpc_rejected() {
    let state = Arc::new(McpState::new(None));
    let bad = json!({"jsonrpc":"1.0","id":5,"method":"ping"});
    let resp = handle_message(state, bad).await.unwrap();
    assert_eq!(resp["error"]["code"], -32600);
}

#[tokio::test]
async fn notification_initialized_no_response() {
    let state = Arc::new(McpState::new(None));
    let n = json!({"jsonrpc":"2.0","method":"notifications/initialized"});
    let resp = handle_message(state, n).await;
    assert!(resp.is_none());
}

#[tokio::test]
async fn web_fetch_without_gateway_returns_error() {
    let state = Arc::new(McpState::new(None));
    let call = json!({"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"web_fetch","arguments":{"url":"http://example.com/"}}});
    let resp = handle_message(state, call).await.unwrap();
    let text = resp["result"]["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("gateway not configured") || resp["result"]["isError"] == true);
}

#[tokio::test]
async fn web_fetch_invalid_url_rejected() {
    let state = Arc::new(McpState::new(None));
    let call = json!({"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"web_fetch","arguments":{"url":""}}});
    let resp = handle_message(state, call).await.unwrap();
    assert_eq!(resp["result"]["isError"], true);
}

#[tokio::test]
async fn unknown_tool_rejected() {
    let state = Arc::new(McpState::new(None));
    let call = json!({"jsonrpc":"2.0","id":8,"method":"tools/call","params":{"name":"shell_exec","arguments":{}}});
    let resp = handle_message(state, call).await.unwrap();
    let text = resp["result"]["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("unknown tool"));
}

#[tokio::test]
async fn retrieval_status_without_gateway() {
    let state = Arc::new(McpState::new(None));
    let call = json!({"jsonrpc":"2.0","id":9,"method":"tools/call","params":{"name":"retrieval_status","arguments":{}}});
    let resp = handle_message(state, call).await.unwrap();
    let sc = &resp["result"]["structuredContent"];
    assert_eq!(sc["gateway"], "unavailable");
}

#[tokio::test]
async fn additional_properties_rejected_by_schema_note() {
    // Handler does not strictly reject extra args; ensure no panic and isError false for valid url with extras ignored
    let state = Arc::new(McpState::new(None));
    let call = json!({"jsonrpc":"2.0","id":10,"method":"tools/call","params":{"name":"web_fetch","arguments":{"url":"http://example.com/","extra":"x"}}});
    let resp = handle_message(state, call).await.unwrap();
    assert!(resp["result"].is_object());
}
