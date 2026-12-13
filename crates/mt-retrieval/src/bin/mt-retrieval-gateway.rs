//! mt-retrieval-gateway — server-mode binary (runs on the GCP VM behind
//! loopback + bearer auth). Usage:
//!   mt-retrieval-gateway --config /etc/mt-retrieval/gateway.json
//! Env: MT_RETRIEVAL_TOKEN (or MT_RETRIEVAL_TOKEN_FILE), MT_BACKEND_SECRET_<ID>.

use std::path::PathBuf;

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--gen-token") {
        // prints a fresh random bearer token; store it 0600 in the token
        // file / env — it is never written to config, logs, or reports.
        println!("{}", mt_retrieval::config::generate_token());
        return;
    }
    let mut config = std::env::var("MT_RETRIEVAL_CONFIG")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("mt-retrieval-gateway.json"));
    let mut i = 1;
    while i < args.len() {
        if args[i] == "--config" && i + 1 < args.len() {
            config = PathBuf::from(&args[i + 1]);
            i += 2;
        } else {
            i += 1;
        }
    }
    match mt_retrieval::run_from_config_path(&config).await {
        Ok(()) => {}
        Err(e) => {
            eprintln!("mt-retrieval-gateway: fatal: {e}");
            std::process::exit(1);
        }
    }
}
