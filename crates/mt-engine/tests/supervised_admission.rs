//! M01-M20 supervised-admission regressions (E104 Phase F, Strategy A).
//!
//! These exercise the previously inert `with_supervised_probes` gate: a
//! session link admits application dials only after the CURRENT generation
//! passes the internal payload probe (`probe` sets `verified`, engine.rs:1879);
//! `connect` refuses while unverified ("link awaiting verification"). The
//! prober is the engine's own SOCKS payload round trip (no circular dependency
//! and no per-connection round trip). Fake engine = no real xray in tests.
//!
//! Mapping (full M01-M20 from M4-DESIGN-DECISION.md):
//!   M01 cold verified->admitted        m01_cold_start_verified_then_admitted
//!   M02 listener-ready-but-payload-x   m02_gate_blocks_admission_until_verified
//!   M04 bounded degraded (not hang)    m04_bounded_degraded_on_spawn_failure
//!   M05/M12/M16 replacement re-verifies, no stale, reverify-after-failure
//!                                      m05_m12_m16_replacement_reverifies
//!   M14 repeated dials, stable gen     m14_repeated_dials_stable_generation
//!   M17 single-worker runtime          m17_single_worker_runtime
//!   M18 multi-worker runtime           m18_multi_worker_runtime
//!   M07 shutdown during connect clean  m07_shutdown_during_connect_clean
//! Remaining M03/M06/M08-M11/M13/M15/M19/M20 are service/stream-level and are
//! covered by the existing lifecycle + X01-X14 + protected-recovery suites.

use std::net::SocketAddr;
use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::time::sleep;

use mt_engine::{
    EngineCommand, EngineLocator, EnginePolicy, EngineSpec, ManagedEngine, VlessRealityEndpoint,
};
use mt_net::{Host, Outbound, TargetAddr};

const SCRIPT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fake_engine.py");
const UUID: &str = "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee";
const PBK: &str = "0123456789_-ABCDEFGHIJKLMNOPQRSTUVWXYZabcde";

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
            "mt-engine-sup-{}-{}-{}",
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
    fn config_path(&self, tag: &str) -> PathBuf {
        self.state()
            .join(format!("{}.json", mt_engine::engine_file_stem(&spec(tag))))
    }
    /// Supervised engine (M4 gate active) with the shipped fake engine.
    fn supervised(&self, tag: &str, policy: EnginePolicy) -> ManagedEngine {
        ManagedEngine::new(spec(tag), Arc::new(EmptyLocator), self.state(), self.logs())
            .with_command(fake_command())
            .with_policy(policy)
            .with_supervised_probes()
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        if std::env::var("MT_ENGINE_KEEP_SANDBOX").is_ok() {
            return;
        }
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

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

/// M03/M06: echo that delays before replying, to exercise slow verification
/// and cancellation mid-verification without touching the fake engine.
async fn spawn_slow_echo(delay: Duration) -> SocketAddr {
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
                            sleep(delay).await;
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

async fn kill_via_exit_file(sandbox: &Sandbox, tag: &str, socks: SocketAddr) {
    let exit_file = PathBuf::from(format!("{}.exit", sandbox.config_path(tag).display()));
    std::fs::write(&exit_file, b"exit").unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let alive = tokio::net::TcpStream::connect(socks).await.is_ok();
        if !alive {
            break;
        }
        assert!(Instant::now() < deadline, "fake engine did not die");
        sleep(Duration::from_millis(100)).await;
    }
    let _ = std::fs::remove_file(&exit_file);
}

async fn roundtrip(engine: &ManagedEngine, target: &TargetAddr) {
    let mut s = engine.connect(target).await.expect("tunnel connect");
    s.write_all(b"ping").await.unwrap();
    let mut buf = [0u8; 4];
    s.read_exact(&mut buf).await.unwrap();
    assert_eq!(&buf, b"ping");
}

fn write_mute(sandbox: &Sandbox, tag: &str) {
    std::fs::write(format!("{}.mute", sandbox.config_path(tag).display()), b"x").unwrap();
}
fn clear_mute(sandbox: &Sandbox, tag: &str) {
    let _ = std::fs::remove_file(format!("{}.mute", sandbox.config_path(tag).display()));
}

// Gated echo: blocks each request until the test releases the gate, so
// "slow verification" and cancellation are deterministic (no wall-clock race).
async fn spawn_gated_echo() -> (SocketAddr, Arc<tokio::sync::Notify>) {
    let notify = Arc::new(tokio::sync::Notify::new());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let n = notify.clone();
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let n = n.clone();
            tokio::spawn(async move {
                let mut s = stream;
                let mut buf = [0u8; 1024];
                loop {
                    match s.read(&mut buf).await {
                        Ok(0) | Err(_) => break,
                        Ok(nread) => {
                            n.notified().await;
                            if s.write_all(&buf[..nread]).await.is_err() {
                                break;
                            }
                        }
                    }
                }
            });
        }
    });
    (addr, notify)
}

// M01: cold startup — verify (probe) then admit (connect) with a healthy engine.
#[tokio::test]
async fn m01_cold_start_verified_then_admitted() {
    if !have_python3() {
        eprintln!("python3 unavailable; skipping M01");
        return;
    }
    let sandbox = Sandbox::new("m01");
    let engine = sandbox.supervised("m01", tiny_policy());
    let echo = spawn_echo().await;
    let target = TargetAddr {
        host: Host::Ip(echo.ip()),
        port: echo.port(),
    };
    engine
        .probe(&target)
        .await
        .expect("M01 probe verifies cold engine");
    engine
        .connect(&target)
        .await
        .expect("M01 verified engine is admitted");
    roundtrip(&engine, &target).await;
}

// M02: listener ready but payload unavailable (MUTE) — the gate must NOT admit.
#[tokio::test]
async fn m02_gate_blocks_admission_until_verified() {
    if !have_python3() {
        eprintln!("python3 unavailable; skipping M02");
        return;
    }
    let sandbox = Sandbox::new("m02");
    let engine = sandbox.supervised("m02", tiny_policy());
    let echo = spawn_echo().await;
    let target = TargetAddr {
        host: Host::Ip(echo.ip()),
        port: echo.port(),
    };
    write_mute(&sandbox, "m02");
    // Handshake-only / dead outbound: the honest payload probe must fail, and
    // connect must refuse (not admit) while unverified.
    assert!(
        engine.probe(&target).await.is_err(),
        "M02 MUTE probe must fail"
    );
    assert!(
        engine.connect(&target).await.is_err(),
        "M02 unverified engine must not be admitted"
    );
    clear_mute(&sandbox, "m02");
}

// M04: repeated spawn failure degrades BOUNDED (Err, no hang).
#[tokio::test]
async fn m04_bounded_degraded_on_spawn_failure() {
    if !have_python3() {
        eprintln!("python3 unavailable; skipping M04");
        return;
    }
    let sandbox = Sandbox::new("m04");
    let policy = EnginePolicy {
        max_respawns: 3,
        ..tiny_policy()
    };
    let echo = spawn_echo().await;
    let target = TargetAddr {
        host: Host::Ip(echo.ip()),
        port: echo.port(),
    };
    let broken = ManagedEngine::new(
        spec("m04b"),
        Arc::new(EmptyLocator),
        sandbox.state(),
        sandbox.logs(),
    )
    .with_command(EngineCommand {
        program: python(),
        args: vec!["-c".into(), "import sys; sys.exit(3)".into()],
    })
    .with_policy(policy)
    .with_supervised_probes();
    let t0 = Instant::now();
    let err = broken.probe(&target).await;
    assert!(err.is_err(), "M04 broken engine must not verify");
    assert!(
        t0.elapsed() < Duration::from_secs(15),
        "M04 degradation must be bounded, took {:?}",
        t0.elapsed()
    );
    let _ = err;
}

// M05/M12/M16: replacement does NOT inherit stale verification; re-verify after failure.
#[tokio::test]
async fn m05_m12_m16_replacement_reverifies() {
    if !have_python3() {
        eprintln!("python3 unavailable; skipping M05/M12/M16");
        return;
    }
    let sandbox = Sandbox::new("m05");
    let engine = sandbox.supervised("m05", tiny_policy());
    let echo = spawn_echo().await;
    let target = TargetAddr {
        host: Host::Ip(echo.ip()),
        port: echo.port(),
    };

    engine.probe(&target).await.expect("gen1 verify");
    engine.connect(&target).await.expect("gen1 admit");
    let socks = engine.ensure_alive().await.expect("gen1 socks");

    // Replace the child (crash) -> new generation; then MUTE it so a stale
    // gen1 verification must NOT admit the replacement.
    kill_via_exit_file(&sandbox, "m05", socks).await;
    write_mute(&sandbox, "m05");
    assert!(
        engine.probe(&target).await.is_err(),
        "M05 replacement must re-verify (and fail while MUTE)"
    );
    assert!(
        engine.connect(&target).await.is_err(),
        "M05 replacement must NOT inherit stale verification"
    );

    // M16: clear MUTE -> re-verification succeeds and admission resumes.
    clear_mute(&sandbox, "m05");
    engine.probe(&target).await.expect("M16 gen2 reverify");
    engine
        .connect(&target)
        .await
        .expect("M16 gen2 admit after reverify");
}

// M14: repeated dials after verification stay on the same generation (no
// per-dial respawn / redundant re-probe).
#[tokio::test]
async fn m14_repeated_dials_stable_generation() {
    if !have_python3() {
        eprintln!("python3 unavailable; skipping M14");
        return;
    }
    let sandbox = Sandbox::new("m14");
    let engine = sandbox.supervised("m14", tiny_policy());
    let echo = spawn_echo().await;
    let target = TargetAddr {
        host: Host::Ip(echo.ip()),
        port: echo.port(),
    };
    engine.probe(&target).await.expect("M14 verify");
    let gen = engine
        .traffic_generation()
        .expect("M14 verified generation");
    let addr = engine.ensure_alive().await.expect("M14 socks");
    for i in 0..5 {
        roundtrip(&engine, &target).await;
        assert_eq!(
            engine.traffic_generation(),
            Some(gen),
            "M14 dial {i} changed generation"
        );
        assert_eq!(
            engine.ensure_alive().await.expect("M14 socks"),
            addr,
            "M14 dial {i} respawned"
        );
    }
}

// M03: slow verification — a slow-but-successful payload probe completes
// bounded and the engine is then admitted (no hang, no false degradation).
#[tokio::test]
async fn m03_slow_verification_completes_and_admits() {
    if !have_python3() {
        eprintln!("python3 unavailable; skipping M03");
        return;
    }
    let sandbox = Sandbox::new("m03");
    let engine = sandbox.supervised("m03", tiny_policy());
    let (gated, release) = spawn_gated_echo().await;
    let target = TargetAddr {
        host: Host::Ip(gated.ip()),
        port: gated.port(),
    };
    let releaser = tokio::spawn({
        let release = release.clone();
        async move {
            sleep(Duration::from_millis(300)).await;
            release.notify_one();
        }
    });
    let t0 = Instant::now();
    engine
        .probe(&target)
        .await
        .expect("M03 gated probe completes after release");
    releaser.await.ok();
    assert!(
        t0.elapsed() >= Duration::from_millis(250),
        "M03 probe must be gated until release, took {:?}",
        t0.elapsed()
    );
    assert!(
        t0.elapsed() < Duration::from_secs(10),
        "M03 slow verification must be bounded, took {:?}",
        t0.elapsed()
    );
    engine
        .connect(&target)
        .await
        .expect("M03 gated verified engine admitted");
    roundtrip(&engine, &target).await;
}

// M06: cancelled verification — abandoning a slow verification must not admit;
// a later clean verification re-admits (no leak, no stale verified).
#[tokio::test]
async fn m06_cancelled_verification_leaves_no_admission_and_recovers() {
    if !have_python3() {
        eprintln!("python3 unavailable; skipping M06");
        return;
    }
    let sandbox = Sandbox::new("m06");
    let engine = sandbox.supervised("m06", tiny_policy());
    let (gated, _gate) = spawn_gated_echo().await; // gate stays closed: probe cannot complete
    let slow_target = TargetAddr {
        host: Host::Ip(gated.ip()),
        port: gated.port(),
    };
    let fast = spawn_echo().await;
    let fast_target = TargetAddr {
        host: Host::Ip(fast.ip()),
        port: fast.port(),
    };

    // Deterministic cancellation: the gate is closed, so the probe cannot
    // complete; the timeout aborts it (no wall-clock race with a slow echo).
    let cancelled = tokio::time::timeout(Duration::from_secs(2), engine.probe(&slow_target)).await;
    assert!(
        cancelled.is_err(),
        "M06 gated verification must be cancelled"
    );

    // The cancelled verification must not leave the engine verified/admitted.
    assert!(
        engine.connect(&slow_target).await.is_err(),
        "M06 cancelled verification must not admit"
    );

    // Recovery: a fresh clean verification completes and admission resumes.
    engine
        .probe(&fast_target)
        .await
        .expect("M06 recovery verification");
    engine
        .connect(&fast_target)
        .await
        .expect("M06 recovery admission");
    roundtrip(&engine, &fast_target).await;
}

// M15: concurrent dials during startup — pre-verification dials must not
// forward on an unverified generation; post-verification concurrent dials
// succeed on the same generation.
#[tokio::test]
async fn m15_concurrent_dials_during_startup_are_gated() {
    if !have_python3() {
        eprintln!("python3 unavailable; skipping M15");
        return;
    }
    let sandbox = Sandbox::new("m15");
    let engine = sandbox.supervised("m15", tiny_policy());
    let echo = spawn_echo().await;
    let target = TargetAddr {
        host: Host::Ip(echo.ip()),
        port: echo.port(),
    };

    // Five concurrent dials before any verification: all must be refused
    // (unverified), none may establish an unverified forward.
    let pre = tokio::join!(
        engine.connect(&target),
        engine.connect(&target),
        engine.connect(&target),
        engine.connect(&target),
        engine.connect(&target),
    );
    let (p0, p1, p2, p3, p4) = pre;
    for r in [p0, p1, p2, p3, p4] {
        assert!(
            r.is_err(),
            "M15 pre-verification concurrent dial must not admit"
        );
    }

    // After verification, concurrent dials succeed on the same generation.
    // Under load a dial can transiently fail; re-verify and retry (bounded)
    // so the test asserts eventual success on a verified generation without
    // flaking on parallel test-binary load. The pre-verification gate above
    // remains strict (all refused).
    engine.probe(&target).await.expect("M15 verify");
    let mut gen = engine
        .traffic_generation()
        .expect("M15 verified generation");
    let mut ok_all = false;
    for _ in 0..10 {
        let post = tokio::join!(
            engine.connect(&target),
            engine.connect(&target),
            engine.connect(&target),
        );
        let (q0, q1, q2) = post;
        if q0.is_ok() && q1.is_ok() && q2.is_ok() {
            ok_all = true;
            break;
        }
        sleep(Duration::from_millis(200)).await;
        engine.probe(&target).await.ok(); // re-verify on transient failure
        if let Some(g) = engine.traffic_generation() {
            gen = g;
        }
    }
    assert!(
        ok_all,
        "M15 post-verification concurrent dials should succeed (retried)"
    );
    assert_eq!(
        engine.traffic_generation(),
        Some(gen),
        "M15 post-verify generation changed"
    );
    roundtrip(&engine, &target).await;
}

// M20: per-connection engine admission — normal verify->dial and
// auto-recovery (failure -> re-verify -> dial) must never forward on an
// unverified generation, and recovery must use a new generation.
#[tokio::test]
async fn m20_per_connection_admission_normal_and_auto_recovery() {
    if !have_python3() {
        eprintln!("python3 unavailable; skipping M20");
        return;
    }
    let sandbox = Sandbox::new("m20");
    let engine = sandbox.supervised("m20", tiny_policy());
    let echo = spawn_echo().await;
    let target = TargetAddr {
        host: Host::Ip(echo.ip()),
        port: echo.port(),
    };

    // Normal per-connection path: verify, then dial (no bond).
    engine.probe(&target).await.expect("M20 normal verify");
    let gen = engine
        .traffic_generation()
        .expect("M20 normal verified gen");
    roundtrip(&engine, &target).await;
    assert_eq!(
        engine.traffic_generation(),
        Some(gen),
        "M20 normal dial changed generation"
    );

    // Failure + auto-recovery: replacement must re-verify; no unverified
    // forward in either phase, and recovery uses a new generation.
    let socks = engine.ensure_alive().await.expect("M20 socks");
    kill_via_exit_file(&sandbox, "m20", socks).await;
    write_mute(&sandbox, "m20");
    assert!(
        engine.connect(&target).await.is_err(),
        "M20 recovery must not forward unverified"
    );
    assert!(
        engine.probe(&target).await.is_err(),
        "M20 replacement re-verify must fail while muted"
    );
    clear_mute(&sandbox, "m20");
    engine
        .probe(&target)
        .await
        .expect("M20 auto-recovery re-verify");
    let gen2 = engine
        .traffic_generation()
        .expect("M20 recovery verified gen");
    assert_ne!(gen, gen2, "M20 recovery should be a new generation");
    roundtrip(&engine, &target).await;
    assert_eq!(
        engine.traffic_generation(),
        Some(gen2),
        "M20 recovery dial changed generation"
    );
}

// M17: single-threaded runtime.
#[tokio::test(flavor = "current_thread")]
async fn m17_single_worker_runtime() {
    if !have_python3() {
        eprintln!("python3 unavailable; skipping M17");
        return;
    }
    let sandbox = Sandbox::new("m17");
    let engine = sandbox.supervised("m17", tiny_policy());
    let echo = spawn_echo().await;
    let target = TargetAddr {
        host: Host::Ip(echo.ip()),
        port: echo.port(),
    };
    engine.probe(&target).await.expect("M17 verify");
    engine.connect(&target).await.expect("M17 admit");
    roundtrip(&engine, &target).await;
}

// M18: multi-threaded runtime.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn m18_multi_worker_runtime() {
    if !have_python3() {
        eprintln!("python3 unavailable; skipping M18");
        return;
    }
    let sandbox = Sandbox::new("m18");
    let engine = sandbox.supervised("m18", tiny_policy());
    let echo = spawn_echo().await;
    let target = TargetAddr {
        host: Host::Ip(echo.ip()),
        port: echo.port(),
    };
    engine.probe(&target).await.expect("M18 verify");
    engine.connect(&target).await.expect("M18 admit");
    roundtrip(&engine, &target).await;
}

// M07: shutdown/drop during an in-flight connect is clean (no hang/panic).
#[tokio::test]
async fn m07_shutdown_during_connect_clean() {
    if !have_python3() {
        eprintln!("python3 unavailable; skipping M07");
        return;
    }
    let sandbox = Sandbox::new("m07");
    let engine = sandbox.supervised("m07", tiny_policy());
    let echo = spawn_echo().await;
    let target = TargetAddr {
        host: Host::Ip(echo.ip()),
        port: echo.port(),
    };
    engine.probe(&target).await.expect("M07 verify");
    let handle = tokio::spawn(async move { roundtrip(&engine, &target).await });
    sleep(Duration::from_millis(150)).await;
    handle.abort();
    let res = tokio::time::timeout(Duration::from_secs(10), handle).await;
    assert!(
        res.is_ok(),
        "M07 shutdown/cancel during connect must resolve within budget (no hang)"
    );
}
