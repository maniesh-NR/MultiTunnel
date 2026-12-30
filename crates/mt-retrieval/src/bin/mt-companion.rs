//! mt-companion — MultiTunnel client-side companion endpoint (E75 §13/§15,
//! foundation hardened in E116).
//!
//! Binds loopback only, requires its own bearer token (MT_COMPANION_TOKEN),
//! and proxies MCP/REST web-companion requests to the server-side gateway
//! (MT_COMPANION_UPSTREAM, default the ssh -L forward of 127.0.0.1:17450)
//! using the server token (MT_RETRIEVAL_TOKEN).
//!
//! The master toggle from settings.json (web_companion.enabled, default
//! OFF) is a REAL functional control: while OFF, missing, unreadable or
//! invalid, /fetch and /mcp return 503 master_off. Ordinary SOCKS/VLESS/
//! REALITY/mt-bond traffic is never touched. The server MCP gateway stays up
//! independently of this toggle. The production handler lives in
//! `mt_retrieval::companion` so tests exercise it directly.

#[tokio::main]
async fn main() {
    if let Err(e) = mt_retrieval::companion::run_from_env().await {
        eprintln!("mt-companion: fatal: {e}");
        std::process::exit(1);
    }
}
