//! mt-mcp — minimal secure MCP (stdio) adapter over the E117 retrieval
//! gateway. Speaks JSON-RPC 2.0 over newline-delimited JSON on stdio;
//! diagnostics go to stderr only.

use mt_retrieval::mcp::{build_state_from_env, run_stdio};
use std::sync::Arc;

#[tokio::main]
async fn main() {
    let state = Arc::new(build_state_from_env());
    run_stdio(state).await;
}
