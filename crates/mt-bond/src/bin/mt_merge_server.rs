//! `mt-merge-server` — the MultiTunnel stream-bonding merge daemon.
//!
//! Runs ON THE TUNNEL SERVER next to Xray. Carriers arrive via Xray's
//! freedom outbound (each bonded adapter's VLESS connection targets
//! 127.0.0.1:<port>); this daemon re-merges the split streams and dials
//! the real targets. Loopback-only by default — authentication happened
//! at the REALITY edge (D17 §6).
//!
//! Usage: `mt-merge-server [--listen 127.0.0.1:7443]
//!                         [--compression off|auto|zstd|lz4]`
//!
//! `--compression` (or the `MT_COMPRESSION` env var) is the server
//! operator's permission for negotiated tunnel compression (E72, Q7):
//! default `off` — no block is ever compressed unless the operator
//! opts this daemon in AND the client requests it.
//!
//! `MT_COMPRESSION_STATS_SECS=<n>` (E73) additionally prints one
//! aggregate compression-statistics line to this daemon's log every
//! n seconds (and once at shutdown): operator/SSH-visible telemetry
//! only, no listener, no payload data. Unset/0 = silent.

use std::net::SocketAddr;

use mt_bond::daemon;

fn main() {
    let mut listen: SocketAddr = "127.0.0.1:7443".parse().expect("default listen addr");
    let mut compression = std::env::var("MT_COMPRESSION").unwrap_or_else(|_| "off".into());
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--listen" => match args.next().map(|v| v.parse::<SocketAddr>()) {
                Some(Ok(addr)) => listen = addr,
                _ => {
                    eprintln!("error: --listen expects host:port (e.g. 127.0.0.1:7443)");
                    std::process::exit(2);
                }
            },
            "--compression" => match args.next() {
                Some(v) => compression = v,
                _ => {
                    eprintln!("error: --compression expects off|auto|zstd|lz4");
                    std::process::exit(2);
                }
            },
            "--help" | "-h" => {
                println!("mt-merge-server — MultiTunnel stream-bonding merge daemon");
                println!();
                println!("USAGE:");
                println!(
                    "  mt-merge-server [--listen 127.0.0.1:7443] [--compression off|auto|zstd|lz4]"
                );
                println!();
                println!("The daemon must be reachable from the local Xray (freedom");
                println!("outbound); the default binds loopback only. Client bonding");
                println!("sessions target this address through the VLESS tunnel.");
                println!();
                println!("--compression permits negotiated tunnel compression (E72):");
                println!("  off (default) | auto | zstd | lz4. Also settable via the");
                println!("  MT_COMPRESSION environment variable. Compression negotiates");
                println!("  only when BOTH this permission and the client's request");
                println!("  are present; either side off = plain legacy traffic.");
                std::process::exit(0);
            }
            other => {
                eprintln!("error: unknown argument {other:?} (try --help)");
                std::process::exit(2);
            }
        }
    }
    let caps = match mt_bond::compression::parse_server_caps(&compression) {
        Some(c) => c,
        None => {
            eprintln!("error: --compression expects off|auto|zstd|lz4 (got {compression:?})");
            std::process::exit(2);
        }
    };
    if caps.enabled() {
        eprintln!(
            "[mt-merge-server] tunnel compression permitted: {}",
            compression
        );
    }
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");
    let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);
    // Ctrl-C / SIGTERM / service stop → graceful shutdown. NOTE:
    // `tokio::signal::ctrl_c()` registers SIGINT only on Unix;
    // systemd stop and `kill` deliver SIGTERM, so Unix additionally
    // listens for terminate() — otherwise the graceful path (final
    // compression-stats line, bond teardown) never runs in service.
    // Registration must happen inside the runtime (the spawned
    // task), not here in main — the signal driver is per-runtime.
    rt.spawn(async move {
        #[cfg(unix)]
        {
            let mut term =
                tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
                    .expect("SIGTERM handler");
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {}
                _ = term.recv() => {}
            }
        }
        #[cfg(not(unix))]
        {
            let _ = tokio::signal::ctrl_c().await;
        }
        eprintln!("[mt-merge-server] signal received — shutting down");
        let _ = shutdown_tx.send(true);
    });
    let code = match rt.block_on(daemon::serve_with_caps(listen, shutdown_rx, caps)) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("[mt-merge-server] fatal: {e}");
            1
        }
    };
    std::process::exit(code);
}
