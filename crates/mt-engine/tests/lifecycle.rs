//! Lifecycle tests for `ManagedEngine` (spawn Python 3 with
//! the shipped fake engine — NO real xray in tests, per contract).
//!
//! Contract list covered here: spawn → port up → connect succeeds →
//! kill child → auto-respawn → budget exhaustion errors; kill-on-drop;
//! 0600 perms on the written config (unix); config file never appears in
//! logs. Windows requires an explicit absolute `MT_TEST_PYTHON` to
//! avoid invoking a Store alias. Tests report a skip without Python.

use std::net::SocketAddr;
use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

use mt_engine::{
    EngineCommand, EngineLocator, EnginePolicy, EngineSpec, ManagedEngine, VlessRealityEndpoint,
};
use mt_net::{Host, Outbound, TargetAddr};

const SCRIPT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fake_engine.py");
const UUID: &str = "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee";
const PBK: &str = "0123456789_-ABCDEFGHIJKLMNOPQRSTUVWXYZabcde";

/// Tiny policy so respawn/backoff tests stay fast (defaults are
/// separately asserted by the pure policy tests).
fn tiny_policy() -> EnginePolicy {
    EnginePolicy {
        max_respawns: 5,
        backoff_base: Duration::from_millis(50),
        backoff_cap: Duration::from_millis(200),
        port_wait: Duration::from_secs(5),
        log_max_bytes: 0,
        log_retained: 3,
        allow_loopback_bind: false,
    }
}

fn spec(tag: &str) -> EngineSpec {
    EngineSpec {
        tag: tag.into(),
        endpoint: VlessRealityEndpoint {
            address: "203.0.113.10".into(),
            port: 443,
            uuid: UUID.into(),
            sni: "tunnel.example.org".into(),
            public_key: PBK.into(),
            short_id: "0123abcd".into(),
            fingerprint: "chrome".into(),
            spider_x: None,
        },
        send_through: None,
        log_level: None,
    }
}

/// Locator that has NOTHING on disk (override path must win in tests).
struct EmptyLocator;

#[async_trait::async_trait]
impl EngineLocator for EmptyLocator {
    fn locate(&self) -> Option<PathBuf> {
        None
    }
    async fn ensure(&self) -> anyhow::Result<PathBuf> {
        Err(anyhow::anyhow!("no engine available (test locator)"))
    }
}

fn fake_command() -> EngineCommand {
    EngineCommand {
        program: python(),
        args: vec![SCRIPT.to_string()],
    }
}

struct Sandbox {
    root: PathBuf,
}

impl Sandbox {
    fn new(name: &str) -> Self {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .subsec_nanos();
        let root = std::env::temp_dir().join(format!(
            "mt-engine-test-{}-{}-{}",
            name,
            std::process::id(),
            nanos
        ));
        std::fs::create_dir_all(root.join("state")).unwrap();
        std::fs::create_dir_all(root.join("logs")).unwrap();
        Self { root }
    }

    fn state(&self) -> PathBuf {
        self.root.join("state")
    }

    fn logs(&self) -> PathBuf {
        self.root.join("logs")
    }

    fn engine(&self, tag: &str) -> ManagedEngine {
        ManagedEngine::new(spec(tag), Arc::new(EmptyLocator), self.state(), self.logs())
            .with_command(fake_command())
            .with_policy(tiny_policy())
    }

    fn config_path(&self, tag: &str) -> PathBuf {
        self.state()
            .join(format!("{}.json", mt_engine::engine_file_stem(&spec(tag))))
    }

    fn log_path(&self, tag: &str) -> PathBuf {
        self.logs()
            .join(format!("{}.log", mt_engine::engine_file_stem(&spec(tag))))
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        if std::env::var("MT_ENGINE_KEEP_SANDBOX").is_ok() {
            eprintln!("keeping sandbox {}", self.root.display());
            return;
        }
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn python() -> PathBuf {
    if cfg!(windows) {
        std::env::var_os("MT_TEST_PYTHON")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute() && p.is_file())
            .unwrap_or_default()
    } else {
        "python3".into()
    }
}

fn have_python3() -> bool {
    !python().as_os_str().is_empty()
        && Command::new(python())
            .arg("-c")
            .arg("import sys")
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
}

/// Loopback echo server standing in for "the internet".
async fn spawn_echo() -> SocketAddr {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut s = stream;
                let mut buf = [0u8; 1024];
                loop {
                    match s.read(&mut buf).await {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            if s.write_all(&buf[..n]).await.is_err() {
                                break;
                            }
                        }
                    }
                }
            });
        }
    });
    addr
}

async fn port_reachable(addr: SocketAddr) -> bool {
    tokio::net::TcpStream::connect(addr).await.is_ok()
}

async fn wait_port_free(addr: SocketAddr, budget: Duration) -> bool {
    let deadline = Instant::now() + budget;
    while Instant::now() < deadline {
        if !port_reachable(addr).await {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    false
}

/// Simulate an unexpected crash: the fake engine exits when the exit
/// file (next to its config) appears; we then remove it so the respawn
/// gets a clean start.
async fn kill_via_exit_file(sandbox: &Sandbox, tag: &str, socks: SocketAddr) {
    let exit_file = PathBuf::from(format!("{}.exit", sandbox.config_path(tag).display()));
    std::fs::write(&exit_file, b"exit").unwrap();
    assert!(
        wait_port_free(socks, Duration::from_secs(5)).await,
        "fake engine did not die after exit file"
    );
    std::fs::remove_file(&exit_file).unwrap();
}

async fn roundtrip(engine: &ManagedEngine, target: &TargetAddr) {
    let mut s = engine.connect(target).await.expect("tunnel connect");
    s.write_all(b"ping").await.unwrap();
    let mut buf = [0u8; 4];
    s.read_exact(&mut buf).await.unwrap();
    assert_eq!(&buf, b"ping");
}

#[tokio::test]
async fn lifecycle_spawn_connect_kill_respawn_budget() {
    if !have_python3() {
        eprintln!("python3 unavailable; skipping lifecycle test");
        return;
    }
    let sandbox = Sandbox::new("lifecycle");
    let engine = sandbox.engine("lc");
    let echo = spawn_echo().await;
    let target = TargetAddr {
        host: Host::Ip(echo.ip()),
        port: echo.port(),
    };

    // Spawn → port up: ensure_alive returns the engine's private loopback
    // SOCKS address and the port answers.
    let socks = engine.ensure_alive().await.expect("first spawn");
    eprintln!("[dbg] spawned at {socks}");
    assert!(socks.ip().is_loopback(), "private socks is loopback");
    assert!(port_reachable(socks).await, "port up after spawn");

    // Connect succeeds and carries bytes; probe measures a real RTT.
    eprintln!("[dbg] roundtrip1 begin");
    roundtrip(&engine, &target).await;
    eprintln!("[dbg] roundtrip1 ok");
    let rtt = engine.probe(&target).await.expect("probe");
    assert!(rtt <= Duration::from_secs(5), "probe RTT sane: {rtt:?}");

    // Kill child → auto-respawn on next connect.
    eprintln!("[dbg] kill1 begin");
    kill_via_exit_file(&sandbox, "lc", socks).await;
    eprintln!("[dbg] kill1 done");
    let socks2 = engine.ensure_alive().await.expect("respawn");
    assert!(
        socks2.ip().is_loopback() && socks2.port() != 0,
        "respawn bound a fresh loopback port"
    );
    eprintln!("[dbg] roundtrip2 begin at {socks2}");
    roundtrip(&engine, &target).await;
    eprintln!("[dbg] roundtrip2 ok");

    // Budget exhaustion: a command that always dies must degrade after
    // `max_respawns` attempts, and later connects fail FAST (degraded).
    let t0 = Instant::now();
    let broken = ManagedEngine::new(
        spec("broken"),
        Arc::new(EmptyLocator),
        sandbox.state(),
        sandbox.logs(),
    )
    .with_command(EngineCommand {
        program: python(),
        args: vec!["-c".into(), "import sys; sys.exit(3)".into()],
    })
    .with_policy(EnginePolicy {
        max_respawns: 2,
        backoff_base: Duration::from_millis(30),
        backoff_cap: Duration::from_millis(60),
        port_wait: Duration::from_secs(3),
        log_max_bytes: 0,
        log_retained: 3,
        allow_loopback_bind: false,
    });
    let err = broken
        .connect(&target)
        .await
        .map(|_| ())
        .expect_err("dying child exhausts the budget");
    assert!(
        err.to_string().contains("degraded"),
        "degraded error: {err}"
    );
    // Second connect: degraded fast-path, no new attempts.
    let err2 = broken
        .connect(&target)
        .await
        .map(|_| ())
        .expect_err("degraded engine keeps failing");
    assert!(
        err2.to_string().contains("degraded"),
        "degraded error: {err2}"
    );
    assert!(
        t0.elapsed() < Duration::from_secs(15),
        "budget exhaustion stays bounded, took {:?}",
        t0.elapsed()
    );

    drop(engine);
}

#[tokio::test]
async fn kill_on_drop_terminates_child() {
    if !have_python3() {
        eprintln!("python3 unavailable; skipping kill-on-drop test");
        return;
    }
    let sandbox = Sandbox::new("killdrop");
    let engine = sandbox.engine("kd");
    let socks = engine.ensure_alive().await.expect("spawn");
    assert!(port_reachable(socks).await, "port up before drop");

    // Kill-on-drop (contract): no exit file, no stop API — the Drop impl
    // must take the child down.
    drop(engine);
    assert!(
        wait_port_free(socks, Duration::from_secs(3)).await,
        "child must not survive the engine drop"
    );
}

#[tokio::test]
async fn config_is_0600_and_never_appears_in_logs() {
    if !have_python3() {
        eprintln!("python3 unavailable; skipping perms/logs test");
        return;
    }
    let sandbox = Sandbox::new("perms");
    let engine = sandbox.engine("perm");
    let _socks = engine.ensure_alive().await.expect("spawn");

    // 0600 on the config that embeds the UUID (unix contract gate).
    let cfg_path = sandbox.config_path("perm");
    #[cfg(unix)]
    {
        let meta = std::fs::metadata(&cfg_path).expect("config written");
        use std::os::unix::fs::PermissionsExt as _;
        assert_eq!(
            meta.permissions().mode() & 0o777,
            0o600,
            "config must be 0600"
        );
    }

    // The config file (path or contents) never appears in the log.
    let log = std::fs::read_to_string(sandbox.log_path("perm")).expect("log written");
    assert!(log.contains("spawn engine instance="), "header present");
    assert!(
        !log.contains(&*cfg_path.file_name().unwrap().to_string_lossy()),
        "config file name leaked into the log"
    );
    assert!(!log.contains(&cfg_path.display().to_string()));
    assert!(!log.contains(UUID), "uuid leaked into the log");
    assert!(!log.contains(PBK), "public key leaked into the log");

    // Log dir holds the engine log; state dir holds the config — and the
    // log never grows a stray copy of the config either.
    let logs_dir = std::fs::read_dir(sandbox.logs()).unwrap();
    for entry in logs_dir.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        assert!(name.ends_with(".log"), "unexpected file in log dir: {name}");
    }

    drop(engine);
}

// --- S24 (issues #4/#5): stale-bind self-heal + honest probes -------------

/// Deterministic bind source for the refresh test (production wires
/// `AdapterBindSource` to the live adapter enumeration; the engine only
/// sees the `SendThroughSource` trait).
struct FixedBindSource(std::sync::Mutex<Option<String>>);

impl mt_engine::SendThroughSource for FixedBindSource {
    fn current_bind(&self) -> Option<String> {
        self.0.lock().unwrap().clone()
    }
}

fn spec_with_bind(tag: &str, bind: Option<&str>) -> EngineSpec {
    let mut s = spec(tag);
    s.send_through = bind.map(|b| b.to_string());
    s
}

#[tokio::test]
async fn s24_bind_signature_trips_forced_respawn() {
    if !have_python3() {
        eprintln!("python3 unavailable; skipping S24 badsig test");
        return;
    }
    let sandbox = Sandbox::new("s24badsig");
    let engine = sandbox.engine("s24sig");
    // The fake must run in BADSIG mode from spawn 1: emit the stale-bind
    // signature (5 consecutive lines) to stderr.
    std::fs::write(
        format!("{}.badsig", sandbox.config_path("s24sig").display()),
        b"x",
    )
    .unwrap();
    let echo = spawn_echo().await;
    let target = TargetAddr {
        host: Host::Ip(echo.ip()),
        port: echo.port(),
    };

    let addr1 = engine.ensure_alive().await.expect("spawn 1");
    // Give the stderr pump time to consume the signature lines (5x, over
    // the trip threshold of 3) and set the bind-broken flag.
    tokio::time::sleep(Duration::from_millis(500)).await;

    // The flag forces the respawn EVEN THOUGH the child is alive: the old
    // port must be freed (retire reaps synchronously inside the
    // episode) and a fresh child takes over.
    let _ = std::fs::remove_file(format!(
        "{}.badsig",
        sandbox.config_path("s24sig").display()
    ));
    let addr2 = engine.ensure_alive().await.expect("forced respawn");
    assert!(
        wait_port_free(addr1, Duration::from_secs(5)).await,
        "stale child was not killed by the bind-broken respawn"
    );

    let addr3 = engine.ensure_alive().await.expect("healed respawn");
    assert_eq!(addr2, addr3);
    roundtrip(&engine, &target).await;
    drop(engine);
}

#[tokio::test]
async fn s24_payload_probe_rejects_handshake_only_engine() {
    if !have_python3() {
        eprintln!("python3 unavailable; skipping S24 mute-probe test");
        return;
    }
    let sandbox = Sandbox::new("s24mute");
    let engine = sandbox.engine("s24mute");
    // The fake must run in MUTE mode: handshake success, no payload byte.
    std::fs::write(
        format!("{}.mute", sandbox.config_path("s24mute").display()),
        b"x",
    )
    .unwrap();
    let echo = spawn_echo().await;
    let target = TargetAddr {
        host: Host::Ip(echo.ip()),
        port: echo.port(),
    };

    let socks = engine.ensure_alive().await.expect("spawn");
    // Regression (issue #5): the fake engine answers the SOCKS handshake
    // with success but never sends a payload byte — exactly what Xray's
    // inbound does while the outbound dial is dead. A handshake-only
    // probe reports this engine HEALTHY; the honest payload probe must
    // FAIL.
    let err = engine
        .probe(&target)
        .await
        .expect_err("handshake-only probe must fail");
    let msg = format!("{err:#}");
    assert!(
        msg.contains("payload probe"),
        "failure should name the payload probe, got: {msg}"
    );
    drop(engine);
    let _ = socks;
}

#[tokio::test]
async fn s24_bind_source_refresh_rewrites_config_at_respawn() {
    if !have_python3() {
        eprintln!("python3 unavailable; skipping S24 refresh test");
        return;
    }
    let sandbox = Sandbox::new("s24refresh");
    let initial = "203.0.113.100";
    let source = Arc::new(FixedBindSource(std::sync::Mutex::new(Some(initial.into()))));
    let engine = ManagedEngine::new(
        spec_with_bind("s24r", Some(initial)),
        Arc::new(EmptyLocator),
        sandbox.state(),
        sandbox.logs(),
    )
    .with_command(fake_command())
    .with_policy(tiny_policy())
    .with_bind_source(source.clone());
    let echo = spawn_echo().await;
    let target = TargetAddr {
        host: Host::Ip(echo.ip()),
        port: echo.port(),
    };

    let addr1 = engine.ensure_alive().await.expect("spawn 1");
    let cfg_a = sandbox.state().join(format!(
        "{}.json",
        mt_engine::engine_file_stem(&spec_with_bind("s24r", Some(initial)))
    ));
    let body_a = std::fs::read_to_string(&cfg_a).expect("config A written");
    assert!(body_a.contains(initial), "initial adapter must be pinned");

    // The adapter re-addresses (tether restart): the source now reports a
    // NEW unicast IPv4. Kill the child → the respawn must regenerate the
    // config from the CURRENT effective bind (new stem, sendThrough set).
    *source.0.lock().unwrap() = Some("203.0.113.200".to_string());
    std::fs::write(format!("{}.exit", cfg_a.display()), b"exit").unwrap();
    assert!(wait_port_free(addr1, Duration::from_secs(5)).await);
    let addr2 = engine
        .ensure_alive()
        .await
        .expect("respawn after re-address");
    roundtrip(&engine, &target).await;

    let cfg_b = sandbox.state().join(format!(
        "{}.json",
        mt_engine::engine_file_stem(&spec_with_bind("s24r", Some("203.0.113.200")))
    ));
    let body_b =
        std::fs::read_to_string(&cfg_b).expect("config B written at the re-addressed stem");
    assert!(
        body_b.contains("203.0.113.200"),
        "respawn config must pin the NEW adapter address"
    );

    // Adapter disappears: no unpinned engine is allowed.
    *source.0.lock().unwrap() = None;
    // The child now runs from config B — the exit file must sit next to
    // ITS config path, not config A's.
    std::fs::write(format!("{}.exit", cfg_b.display()), b"exit").unwrap();
    assert!(
        wait_port_free(addr2, Duration::from_secs(5)).await,
        "engine did not die after exit file (config B)"
    );
    std::fs::remove_file(format!("{}.exit", cfg_b.display())).unwrap();
    for _ in 0..=tiny_policy().max_respawns {
        let failure = engine.ensure_alive().await.expect_err("adapter is absent");
        assert!(failure.to_string().contains("waiting for a usable IPv4"));
    }
    assert!(!sandbox.config_path("s24r").exists(), "no unpinned config");
    *source.0.lock().unwrap() = Some("203.0.113.200".to_string());
    roundtrip(&engine, &target).await;
    drop(engine);
}
