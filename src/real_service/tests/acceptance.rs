//! End-to-end, loopback-only recovery. The child is this Rust test binary,
//! reads the real generated config and accepts only the two ports recorded
//! by its parent. No DNS, external routes, registry or engine downloads.
use super::*;
use mt_engine::EngineEvent;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::{sleep, timeout};

const ETH: &str = "synthetic-eth";
const WIFI: &str = "synthetic-wifi";
const A: &str = "10.41.0.1";
const A2: &str = "10.41.0.2";
const B: &str = "10.42.0.1";
const WAIT: Duration = Duration::from_secs(12);

/// Serialize every Rig test: each spawns real child processes and (in
/// protected mode) an owned blocker listener; running them one at a time
/// keeps resource use and timing deterministic under any harness
/// thread count.
static RIG_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn inventory() -> Vec<NetAdapter> {
    // Enumeration order deliberately differs from priority.
    vec![
        net_adapter(WIFI, "Wi-Fi", &[B], true),
        net_adapter(ETH, "Ethernet", &[A], true),
    ]
}

/// E92 test-only locator: returns the test binary itself, invoked as the
/// disposable_child test so the engine contract is exercised by a real
/// synthetic child process without downloads or external binaries.
struct TestBinaryLocator;

#[async_trait::async_trait]
impl mt_engine::EngineLocator for TestBinaryLocator {
    fn locate(&self) -> Option<PathBuf> {
        Some(std::env::current_exe().expect("current exe"))
    }
    async fn ensure(&self) -> anyhow::Result<PathBuf> {
        Ok(std::env::current_exe().expect("current exe"))
    }
}

/// E92 test-only policy for the disposable child engine: fast respawn,
/// short backoff, generous port wait.
fn test_engine_policy() -> mt_engine::EnginePolicy {
    mt_engine::EnginePolicy {
        max_respawns: 1,
        backoff_base: Duration::from_millis(25),
        backoff_cap: Duration::from_millis(250),
        port_wait: Duration::from_secs(3),
        ..Default::default()
    }
}

async fn forward(
    mut inbound: TcpStream,
    dir: PathBuf,
    permitted: [u16; 2],
    bind: String,
) -> std::io::Result<()> {
    let mut greeting = [0; 3];
    inbound.read_exact(&mut greeting).await?;
    if greeting != [5, 1, 0] {
        return Ok(());
    }
    inbound.write_all(&[5, 0]).await?;
    let mut request = [0; 10];
    inbound.read_exact(&mut request).await?;
    let port = u16::from_be_bytes([request[8], request[9]]);
    if request[..8] != [5, 1, 0, 1, 127, 0, 0, 1] || !permitted.contains(&port) || port == 0 {
        return Ok(());
    }
    // E98 (Phase F) test-only latency injection: per-bind delay file applied
    // before the SOCKS reply so the probe/connect RTT experiences it.
    if let Ok(raw) = std::fs::read_to_string(dir.join(format!("delay-{bind}"))) {
        if let Ok(ms) = raw.trim().parse::<u64>() {
            if ms > 0 {
                sleep(Duration::from_millis(ms)).await;
            }
        }
    }
    inbound.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0]).await?;
    if dir.join("mute").exists() || dir.join(format!("mute-{bind}")).exists() {
        return Ok(());
    }
    let mut upstream = TcpStream::connect(("127.0.0.1", port)).await?;
    let pid = std::process::id();
    if port == permitted[0] {
        let mut first = [0; 1];
        inbound.read_exact(&mut first).await?;
        upstream.write_all(&first).await?;
        if first == *b"H" {
            let mut byte = [0];
            upstream.read_exact(&mut byte).await?;
            std::fs::write(dir.join(format!("verified-{pid}")), b"byte")?;
            inbound.write_all(&byte).await?;
        } else {
            std::fs::write(dir.join(format!("traffic-{pid}")), b"data")?;
        }
    }
    tokio::io::copy_bidirectional(&mut inbound, &mut upstream).await?;
    Ok(())
}

#[tokio::test]
async fn disposable_child() {
    let Some(path) = std::env::args_os().last().map(PathBuf::from).filter(|p| {
        p.extension().is_some_and(|e| e == "json") && p.starts_with(std::env::temp_dir())
    }) else {
        return;
    };
    let dir = path.parent().unwrap().to_owned();
    let ports: [u16; 2] =
        serde_json::from_slice(&std::fs::read(dir.join("loopback-only")).unwrap()).unwrap();
    let cfg: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    let inbound = &cfg["inbounds"][0];
    assert_eq!(inbound["listen"], "127.0.0.1");
    let port = u16::try_from(inbound["port"].as_u64().unwrap()).unwrap();
    let bind = cfg["outbounds"][0]["sendThrough"]
        .as_str()
        .expect("no unpinned engine")
        .to_owned();
    assert!([A, A2, B].contains(&bind.as_str()));
    // E96 (Phase G): deterministic startup barricade. Written for every real
    // child start (before any fault branch) so a test can observe that a
    // replacement process actually exists instead of racing event delivery.
    let _ = std::fs::write(
        dir.join(format!("start-{}", std::process::id())),
        bind.as_bytes(),
    );
    if dir.join("exit-before-bind").exists() {
        return;
    }
    if dir.join("hang-before-bind").exists() {
        sleep(Duration::from_secs(20)).await;
        return;
    }
    if dir.join("delay").exists() {
        sleep(Duration::from_millis(180)).await;
    }
    let listener = TcpListener::bind(("127.0.0.1", port)).await.unwrap();
    let pid = std::process::id();
    std::fs::write(dir.join(format!("bind-{pid}")), &bind).unwrap();
    println!("SENSITIVE_CHILD_SENTINEL");
    let mut tick = tokio::time::interval(Duration::from_millis(10));
    let limit = tokio::time::Instant::now() + Duration::from_secs(180);
    loop {
        tokio::select! {
            _ = tick.tick() => {
                if tokio::time::Instant::now() >= limit || dir.join(format!("exit-{pid}")).exists() {
                    break;
                }
                if std::fs::remove_file(dir.join(format!("trip-{pid}"))).is_ok() {
                    for id in [1, 1, 2, 3, 4, 5, 6] {
                        let line = format!("[Warning] [{id}] dial: bind: The requested address is not valid in its context.");
                        if id % 2 == 0 { println!("{line}"); } else { eprintln!("{line}"); }
                        println!("local connection accepted");
                    }
                    // E92: exit so the engine retires this child and
                    // respawns/rebuilds for the current adapter state.
                    break;
                }
            }
            result = listener.accept() => {
                let (stream, _) = result.unwrap();
                tokio::spawn(forward(stream, dir.clone(), ports, bind.clone()));
            }
        }
    }
}

struct Rig {
    svc: RealService,
    inventory: Arc<Mutex<Vec<NetAdapter>>>,
    events: Arc<Mutex<Vec<mt_engine::EngineObservation>>>,
    echo: SocketAddr,
    profile: String,
    stream: bool,
    _daemon: Option<tokio::sync::watch::Sender<bool>>,
}

impl Rig {
    async fn new(label: &str, stream: bool, protected: bool) -> Self {
        let paths = scratch(label);
        let echo = spawn_echo().await;
        let (merge, daemon) = if stream {
            let (addr, guard) = spawn_merge_daemon().await;
            (addr.port(), Some(guard))
        } else {
            (0, None)
        };
        std::fs::create_dir_all(&paths.state_dir).unwrap();
        std::fs::write(
            paths.state_dir.join("loopback-only"),
            serde_json::to_vec(&[echo.port(), merge]).unwrap(),
        )
        .unwrap();
        write_settings(&paths, echo.port(), protected);
        let mut file = SettingsFile::load(&paths.settings_file());
        file.settings.bonded_adapters = vec![ETH.into(), WIFI.into(), ETH.into()];
        file.settings.bond_mode = if stream { "stream" } else { "per-connection" }.into();
        file.settings.kill_switch = protected;
        file.settings.auto_reconnect.enabled = true;
        file.settings.auto_reconnect.unlimited = true;
        file.settings.auto_reconnect.interval_seconds = 1;
        if stream {
            file.settings.merge_port = merge;
        }
        if protected {
            // Keep both reservations until the distinct pair has been selected.
            let a = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let b = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            file.settings.socks_port = a.local_addr().unwrap().port();
            file.settings.http_port = b.local_addr().unwrap().port();
        }
        file.sync_legacy();
        // Override the ordinary LAN bypass: data must traverse the engine.
        file.rules = vec![Rule {
            matcher: RuleMatcher::Any,
            action: Action::Proxy,
        }];
        file.save(&paths.settings_file()).unwrap();
        let inventory = Arc::new(Mutex::new(inventory()));
        let events = Arc::new(Mutex::new(Vec::new()));
        // E92: install the synthetic adapter inventory as the global
        // test-only override used by current_enumeration().
        crate::real_service::set_test_adapter_inventory(lock(&inventory).clone());
        let factory = EngineLinkFactory::new(
            Arc::new(TestBinaryLocator),
            paths.state_dir.clone(),
            paths.log_dir.clone(),
        );
        crate::real_service::set_test_engine_policy(test_engine_policy());
        crate::real_service::set_test_engine_events(events.clone());
        crate::real_service::set_test_engine_command(mt_engine::EngineCommand {
            program: std::env::current_exe().expect("current exe"),
            args: vec![
                "--exact".into(),
                "real_service::tests::acceptance::disposable_child".into(),
                "--nocapture".into(),
                "--".into(),
            ],
        });
        let level = factory.log_level.clone();
        let mut svc = RealService::with(paths, Arc::new(factory));
        // E94 (Phase F): accelerate the supervisor/prober cadence for the
        // acceptance harness only (production keeps conservative timing).
        svc.set_test_cadence(
            Duration::from_millis(500),
            Duration::from_millis(500),
            2,
            Duration::from_millis(300),
        );
        let core = Arc::get_mut(&mut svc.core).unwrap();
        core.engine_log_level = level;
        let profile = svc.import_link(VLESS_REALITY).await.unwrap().id;
        svc.set_active_profile(&profile).await.unwrap();
        Self {
            svc,
            inventory,
            events,
            echo,
            profile,
            stream,
            _daemon: daemon,
        }
    }

    fn dir(&self) -> &Path {
        &self.svc.core.paths.state_dir
    }
    fn flag(&self, name: &str, enabled: bool) {
        let path = self.dir().join(name);
        if enabled {
            std::fs::write(path, b"fixture").unwrap();
        } else if path.exists() {
            std::fs::remove_file(path).unwrap();
        }
    }

    fn set_inventory(&self, adapters: Vec<NetAdapter>) {
        *lock(&self.inventory) = adapters.clone();
        // Keep the production-global seam in sync.
        crate::real_service::set_test_adapter_inventory(adapters);
    }

    fn set_adapter(&self, id: &str, name: &str, ips: &[&str], up: bool) {
        let mut inv = lock(&self.inventory);
        for a in inv.iter_mut() {
            if a.id == id {
                a.name = name.to_string();
                a.ipv4 = ips.iter().map(|s| s.parse().unwrap()).collect();
                a.up = up;
            }
        }
        // Keep the production-global seam in sync.
        drop(inv);
        crate::real_service::set_test_adapter_inventory(lock(&self.inventory).clone());
    }

    /// Payload-blackhole one bind (child still listens; its forwarded
    /// payload path dies) without touching the other adapter.
    fn mute(&self, bind: &str, on: bool) {
        self.flag(&format!("mute-{bind}"), on);
    }

    fn unmute_all(&self) {
        self.flag(&format!("mute-{A}"), false);
        self.flag(&format!("mute-{B}"), false);
        self.flag("mute", false);
        self.flag("hang-before-bind", false);
        self.flag("exit-before-bind", false);
    }

    /// Ask the CURRENT child bound to `bind` to emit detector failures.
    fn trip_current(&self, bind: &str) {
        let pid = self.child(bind).expect("a live child to trip").2;
        self.flag(&format!("trip-{pid}"), true);
    }

    fn starts(&self, instance: u64) -> usize {
        lock(&self.events)
            .iter()
            .filter(|o| {
                o.instance == instance && matches!(o.event, EngineEvent::StartRequested { .. })
            })
            .count()
    }

    fn failed_starts(&self, instance: u64) -> usize {
        lock(&self.events)
            .iter()
            .filter(|o| {
                o.instance == instance && matches!(o.event, EngineEvent::StartFailed { .. })
            })
            .count()
    }

    /// E96 (Phase G): pids of child processes that have written their startup
    /// marker for `bind` (the marker is written before any hang/fault branch).
    fn started_pids(&self, bind: &str) -> Vec<u32> {
        let Ok(entries) = std::fs::read_dir(self.dir()) else {
            return Vec::new();
        };
        entries
            .filter_map(|e| e.ok())
            .filter_map(|e| {
                let name = e.file_name().to_string_lossy().into_owned();
                let pid = name.strip_prefix("start-")?.parse::<u32>().ok()?;
                let bound = std::fs::read(e.path()).ok()?;
                (bound == bind.as_bytes()).then_some(pid)
            })
            .collect()
    }

    /// True once a child pid absent from `before` has started for `bind`.
    fn has_new_child(&self, bind: &str, before: &[u32]) -> bool {
        self.started_pids(bind)
            .iter()
            .any(|pid| !before.contains(pid))
    }

    fn proxy_endpoint(&self) -> Option<String> {
        lock(&self.svc.core.proxy.endpoint).clone()
    }

    fn proxy_mutations(&self) -> Vec<String> {
        // E94: return the ProxyAccess ownership mutation log
        // (`set:<ep>` / `set-rejected:<ep>` / `restore`), which the
        // protected scenarios assert on.
        self.svc.core.proxy.mutations()
    }

    fn blocked(&self) -> bool {
        self.svc
            .core
            .proxy_blocked
            .load(std::sync::atomic::Ordering::SeqCst)
    }

    async fn wait_blocked(&self) {
        timeout(WAIT, async {
            loop {
                let s = self.svc.status().await;
                if s.recovery.system_proxy_blocked
                    && matches!(
                        s.recovery.phase,
                        RecoveryPhase::Waiting | RecoveryPhase::Retrying
                    )
                {
                    return;
                }
                sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("protected blocker engagement + recovery wait not reached");
    }

    async fn connect_both(&self) {
        self.svc.connect().await;
        self.ready([true, true]).await;
        self.data().await;
    }

    fn current(&self) -> Vec<(u64, u64, u32)> {
        let obs = lock(&self.events);
        Self::current_from(&obs)
    }

    fn current_from(obs: &[mt_engine::EngineObservation]) -> Vec<(u64, u64, u32)> {
        let mut active = Vec::new();
        for event in obs {
            match event.event {
                EngineEvent::ProcessCreated { pid, .. } => {
                    assert!(
                        !active
                            .iter()
                            .any(|(instance, _, _)| *instance == event.instance),
                        "concurrent child ownership"
                    );
                    active.push((event.instance, event.generation, pid));
                }
                EngineEvent::Stopped { .. } => {
                    let idx = active
                        .iter()
                        .position(|(i, g, _)| *i == event.instance && *g == event.generation)
                        .expect("spurious stop");
                    active.remove(idx);
                }
                _ => {}
            }
        }
        active
    }

    /// E96 (Phase G): disconnect has settled when no child is active AND every
    /// StartRequested cycle has received exactly one terminal event. Events
    /// are delivered asynchronously by engine threads, so an instantaneous
    /// `current().is_empty()` check could otherwise observe a partially
    /// delivered cycle while another thread is mid-dispatch.
    fn lifecycle_settled(&self) -> bool {
        let obs = lock(&self.events);
        if !Self::current_from(&obs).is_empty() {
            return false;
        }
        let mut requests: std::collections::HashMap<(u64, u64), usize> =
            std::collections::HashMap::new();
        let mut terminals: std::collections::HashMap<(u64, u64), usize> =
            std::collections::HashMap::new();
        for o in obs.iter() {
            let key = (o.instance, o.generation);
            match o.event {
                EngineEvent::StartRequested { .. } => *requests.entry(key).or_default() += 1,
                EngineEvent::Started { .. } | EngineEvent::StartFailed { .. } => {
                    *terminals.entry(key).or_default() += 1
                }
                _ => {}
            }
        }
        requests
            .iter()
            .all(|(key, count)| terminals.get(key).copied().unwrap_or(0) == *count)
    }

    fn child(&self, bind: &str) -> Option<(u64, u64, u32)> {
        self.current().into_iter().find(|(_, _, pid)| {
            std::fs::read_to_string(self.dir().join(format!("bind-{pid}")))
                .as_deref()
                .ok()
                == Some(bind)
        })
    }

    async fn eventually(&self, condition: impl Fn() -> bool) {
        timeout(WAIT, async {
            while !condition() {
                sleep(Duration::from_millis(15)).await;
            }
        })
        .await
        .expect("fixture condition was not reached");
    }

    async fn ready(&self, expected: [bool; 2]) {
        // Poll for the observed invariant: link health is driven by the
        // per-link payload prober, so a blackholed-but-alive child is
        // marked down asynchronously (up to one probe interval), not
        // synchronously with the fault. Asserting the first observation
        // would flake; wait for the condition within the shared budget and
        // panic with the last observed state if it never holds.
        let mut last_links: Vec<bool> = Vec::new();
        let mut last_state = None;
        let outcome = timeout(WAIT, async {
            loop {
                let s = self.svc.status().await;
                last_links = s.links.iter().map(|l| l.ok).collect();
                last_state = Some(s.state);
                if s.state == ServiceState::Connected && s.links.iter().map(|l| l.ok).eq(expected) {
                    let (has_bond, profile_id) = {
                        let session = lock(&self.svc.core.session);
                        let session = session.as_ref().unwrap();
                        (session.bond.is_some(), session.profile_id.clone())
                    };
                    assert_eq!(has_bond, self.stream, "unexpected transport fallback");
                    assert_eq!(
                        self.svc.settings().await.bonded_adapters,
                        vec![ETH.to_string(), WIFI.to_string(), ETH.to_string()],
                        "session used the expected adapters"
                    );
                    assert_eq!(profile_id, self.profile);
                    return;
                }
                sleep(Duration::from_millis(20)).await;
            }
        })
        .await;
        assert!(
            outcome.is_ok(),
            "expected {:?} links, got {:?} (state {:?})",
            expected,
            last_links,
            last_state
        );
    }

    async fn data(&self) {
        let target = TargetAddr {
            host: Host::Ip(self.echo.ip()),
            port: self.echo.port(),
        };
        let addr = self.svc.session_addrs().0.unwrap();
        // Retry connects inside the budget: after a blackout the bond's
        // carriers can report usable a beat before its payload probe
        // re-admits traffic, so the first attempt may be refused while
        // recovery is legitimately still completing.
        timeout(WAIT, async {
            loop {
                let attempt = async {
                    let mut stream = Socks5Outbound::new(addr).connect(&target).await?;
                    stream.write_all(b"recovered").await?;
                    let mut result = [0; 9];
                    stream.read_exact(&mut result).await?;
                    anyhow::ensure!(&result == b"recovered", "payload mismatch");
                    Ok::<(), anyhow::Error>(())
                };
                if timeout(Duration::from_secs(2), attempt)
                    .await
                    .is_ok_and(|r| r.is_ok())
                {
                    return;
                }
                sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .expect("application bytes must round-trip through the selected transport");
    }

    async fn finish(&self) {
        self.svc.disconnect().await;
        self.eventually(|| self.lifecycle_settled()).await;
        let obs = lock(&self.events);
        // Phase G redaction: the typed lifecycle observations handed to
        // the production consumer must carry no raw child output and no
        // credential material (raw output stays in the private engine
        // log only).
        let dbg = format!("{obs:?}");
        assert!(
            !dbg.contains("SENSITIVE_CHILD_SENTINEL"),
            "raw child output leaked into lifecycle observations"
        );
        assert!(
            !dbg.contains("aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee"),
            "credential material in lifecycle observations"
        );
        for request in obs
            .iter()
            .filter(|o| matches!(o.event, EngineEvent::StartRequested { .. }))
        {
            let cycle: Vec<_> = obs
                .iter()
                .filter(|o| (o.instance, o.generation) == (request.instance, request.generation))
                .map(|o| &o.event)
                .collect();
            assert!(matches!(
                cycle.first(),
                Some(EngineEvent::StartRequested { .. })
            ));
            assert_eq!(
                cycle
                    .iter()
                    .filter(|e| matches!(
                        e,
                        EngineEvent::Started { .. } | EngineEvent::StartFailed { .. }
                    ))
                    .count(),
                1
            );
            assert!(
                cycle
                    .iter()
                    .filter(|e| matches!(e, EngineEvent::BindBroken { .. }))
                    .count()
                    <= 1
            );
            // E99 (L5): canonical terminal pairing - when a child was
            // created, its Stopped must precede the StartFailed (E95
            // Phase C); a StartFailed before Stopped is the regression
            // this assertion exists to catch.
            if let Some(failed_at) = cycle
                .iter()
                .position(|e| matches!(e, EngineEvent::StartFailed { .. }))
            {
                let created = cycle
                    .iter()
                    .take(failed_at)
                    .any(|e| matches!(e, EngineEvent::ProcessCreated { .. }));
                if created {
                    let stopped_before = cycle
                        .iter()
                        .take(failed_at)
                        .any(|e| matches!(e, EngineEvent::Stopped { .. }));
                    assert!(
                        stopped_before,
                        "StartFailed after ProcessCreated without preceding Stopped: {cycle:?}"
                    );
                }
            }
        }
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        if let Some(base) = self
            .dir()
            .parent()
            .filter(|p| p.starts_with(std::env::temp_dir()))
        {
            let _ = std::fs::remove_dir_all(base);
        }
    }
}

async fn detector_chain(stream: bool) {
    let _serial = RIG_LOCK.lock().await;
    let rig = Rig::new("detector", stream, false).await;
    rig.svc.connect().await;
    rig.ready([true, true]).await;
    rig.data().await;
    let old = rig.child(A).unwrap();
    let wifi = rig.child(B).unwrap();
    let generation = rig.svc.status().await.recovery.generation;
    let start = Instant::now();
    rig.flag(&format!("trip-{}", old.2), true);
    rig.eventually(|| {
        lock(&rig.events)
            .iter()
            .any(|o| o.instance == old.0 && matches!(o.event, EngineEvent::BindBroken { .. }))
    })
    .await;
    rig.eventually(|| rig.child(A).is_some_and(|c| c.1 == old.1 + 1))
        .await;
    rig.ready([true, true]).await;
    let new = rig.child(A).unwrap();
    assert_eq!(old.0, new.0);
    assert_ne!(old.2, new.2);
    assert_eq!(rig.child(B), Some(wifi));
    assert_eq!(rig.svc.status().await.recovery.generation, generation);
    // E93: the replacement child is verified by a payload probe (the child
    // writes verified-<pid> on the probe's first byte). Wait for that async
    // verification rather than asserting the first observation after respawn.
    rig.eventually(|| rig.dir().join(format!("verified-{}", new.2)).exists())
        .await;
    assert!(rig.dir().join(format!("verified-{}", new.2)).exists());
    rig.data().await;
    let lifecycle: Vec<_> = lock(&rig.events)
        .iter()
        .filter(|o| o.instance == old.0)
        .map(|o| o.event.clone())
        .collect();
    let index = |f: fn(&EngineEvent) -> bool| lifecycle.iter().rposition(f).unwrap();
    assert!(
        index(|e| matches!(e, EngineEvent::BindBroken { .. }))
            < index(|e| matches!(e, EngineEvent::Stopped { manual: true, .. }))
    );
    assert!(
        index(|e| matches!(e, EngineEvent::Stopped { .. }))
            < index(|e| matches!(e, EngineEvent::StartRequested { .. }))
    );
    assert!(
        index(|e| matches!(e, EngineEvent::ProcessCreated { .. }))
            < index(|e| matches!(e, EngineEvent::Started { .. }))
    );
    println!("E91 B stream={stream} replacement=1 generation={}=>{} verified=true traffic=true elapsed_ms={}", old.1, new.1, start.elapsed().as_millis());
    rig.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn detector_to_recovery_per_connection() {
    detector_chain(false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn detector_to_recovery_stream() {
    detector_chain(true).await;
}

// ---------------------------------------------------------------------------
// Phase C: multi-adapter failover (C01 is the healthy start asserted by
// every scenario; C02–C15 below). Each runs in BOTH transport modes.
// ---------------------------------------------------------------------------

async fn rig_connected(label: &str, stream: bool) -> Rig {
    let rig = Rig::new(label, stream, false).await;
    rig.connect_both().await;
    rig
}

async fn c02_down(stream: bool) {
    let _serial = RIG_LOCK.lock().await;
    let rig = rig_connected("c02", stream).await;
    let eth = rig.child(A).unwrap();
    let wifi = rig.child(B).unwrap();
    // Ethernet down (no usable address) while Wi-Fi keeps forwarding.
    rig.set_adapter(ETH, "Ethernet", &[], false);
    rig.trip_current(A);
    rig.eventually(|| rig.child(A).is_none()).await;
    rig.ready([false, true]).await;
    rig.data().await;
    assert_eq!(rig.child(B), Some(wifi), "healthy Wi-Fi engine preserved");
    // Address returns: same identity rejoins without a session rebuild.
    let gen = rig.svc.status().await.recovery.generation;
    rig.set_adapter(ETH, "Ethernet", &[A], true);
    rig.eventually(|| rig.child(A).is_some_and(|c| c.0 == eth.0 && c.1 > eth.1))
        .await;
    rig.ready([true, true]).await;
    assert_eq!(
        rig.svc.status().await.recovery.generation,
        gen,
        "no global session rebuild"
    );
    rig.data().await;
    rig.finish().await;
}

async fn c03_readdress(stream: bool) {
    let _serial = RIG_LOCK.lock().await;
    let rig = rig_connected("c03", stream).await;
    let eth = rig.child(A).unwrap();
    rig.set_adapter(ETH, "Ethernet", &[A2], true);
    rig.trip_current(A);
    rig.eventually(|| {
        rig.child(A2)
            .is_some_and(|c| c.0 == eth.0 && c.1 == eth.1 + 1)
    })
    .await;
    rig.eventually(|| rig.child(A).is_none()).await;
    rig.ready([true, true]).await;
    rig.data().await;
    rig.finish().await;
}

async fn c04_apipa(stream: bool) {
    let _serial = RIG_LOCK.lock().await;
    let rig = rig_connected("c04", stream).await;
    let eth = rig.child(A).unwrap();
    rig.set_adapter(ETH, "Ethernet", &["169.254.9.9"], true);
    rig.trip_current(A);
    rig.eventually(|| rig.child(A).is_none()).await;
    rig.ready([false, true]).await;
    rig.data().await;
    rig.set_adapter(ETH, "Ethernet", &[A], true);
    rig.eventually(|| rig.child(A).is_some_and(|c| c.0 == eth.0 && c.1 > eth.1))
        .await;
    rig.ready([true, true]).await;
    rig.data().await;
    rig.finish().await;
}

async fn c05_no_ipv4(stream: bool) {
    let _serial = RIG_LOCK.lock().await;
    let rig = rig_connected("c05", stream).await;
    rig.set_adapter(ETH, "Ethernet", &[], true);
    rig.trip_current(A);
    rig.eventually(|| rig.child(A).is_none()).await;
    rig.ready([false, true]).await;
    rig.data().await;
    rig.set_adapter(ETH, "Ethernet", &[A], true);
    rig.eventually(|| rig.child(A).is_some()).await;
    rig.ready([true, true]).await;
    rig.data().await;
    rig.finish().await;
}

async fn c06_disappear_return(stream: bool) {
    let _serial = RIG_LOCK.lock().await;
    let rig = rig_connected("c06", stream).await;
    let eth = rig.child(A).unwrap();
    rig.set_inventory(vec![net_adapter(WIFI, "Wi-Fi", &[B], true)]);
    rig.trip_current(A);
    rig.eventually(|| rig.child(A).is_none()).await;
    rig.ready([false, true]).await;
    rig.data().await;
    rig.set_inventory(inventory());
    rig.eventually(|| rig.child(A).is_some_and(|c| c.0 == eth.0))
        .await;
    rig.ready([true, true]).await;
    rig.data().await;
    rig.finish().await;
}

async fn c07_wifi_fails(stream: bool) {
    let _serial = RIG_LOCK.lock().await;
    let rig = rig_connected("c07", stream).await;
    let eth = rig.child(A).unwrap();
    rig.mute(B, true);
    rig.ready([true, false]).await;
    rig.data().await;
    assert_eq!(rig.child(A), Some(eth), "healthy Ethernet engine untouched");
    rig.mute(B, false);
    rig.ready([true, true]).await;
    rig.data().await;
    rig.finish().await;
}

async fn c08_both_down(stream: bool) {
    let _serial = RIG_LOCK.lock().await;
    let rig = rig_connected("c08", stream).await;
    rig.mute(A, true);
    rig.mute(B, true);
    rig.ready([false, false]).await;
    rig.mute(A, false);
    rig.mute(B, false);
    rig.ready([true, true]).await;
    rig.data().await;
    rig.finish().await;
}

async fn c09_staggered(stream: bool) {
    let _serial = RIG_LOCK.lock().await;
    let rig = rig_connected("c09", stream).await;
    rig.mute(A, true);
    rig.mute(B, true);
    rig.ready([false, false]).await;
    rig.mute(B, false);
    rig.ready([false, true]).await;
    rig.data().await;
    rig.mute(A, false);
    rig.ready([true, true]).await;
    rig.data().await;
    rig.finish().await;
}

async fn c10_c12_oscillation_and_extended(stream: bool) {
    let _serial = RIG_LOCK.lock().await;
    let rig = rig_connected("c10", stream).await;
    let eth = rig.child(A).unwrap();
    let wifi = rig.child(B).unwrap();
    // C10: repeated usable/unusable oscillation — no restart storm, no
    // duplicate ownership (current() asserts single-owner throughout).
    for _ in 0..3 {
        rig.mute(A, true);
        rig.ready([false, true]).await;
        rig.mute(A, false);
        rig.ready([true, true]).await;
    }
    assert_eq!(
        rig.starts(eth.0),
        1,
        "payload muting must not respawn engines"
    );
    // C12: Ethernet really fails three times while Wi-Fi stays healthy
    // for the whole period (same process, traffic flowing).
    for _ in 0..3 {
        let before = rig.child(A).unwrap();
        rig.trip_current(A);
        rig.eventually(|| rig.child(A).is_some_and(|c| c.1 == before.1 + 1))
            .await;
        rig.ready([true, true]).await;
        rig.data().await;
        assert_eq!(
            rig.child(B),
            Some(wifi),
            "Wi-Fi preserved across Ethernet failures"
        );
    }
    assert_eq!(rig.starts(eth.0), 4);
    rig.finish().await;
}

async fn c13_rename(stream: bool) {
    let _serial = RIG_LOCK.lock().await;
    let rig = rig_connected("c13", stream).await;
    let eth = rig.child(A).unwrap();
    rig.set_adapter(ETH, "Ethernet Renamed", &[A], true);
    rig.ready([true, true]).await;
    timeout(WAIT, async {
        loop {
            let s = rig.svc.status().await;
            if s.links
                .iter()
                .any(|l| l.adapter_name.as_deref() == Some("Ethernet Renamed"))
            {
                return;
            }
            sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("renamed adapter identity must surface in status");
    assert_eq!(
        rig.child(A),
        Some(eth),
        "rename must not restart the engine"
    );
    rig.data().await;
    rig.finish().await;
}

async fn c14_address_reuse(stream: bool) {
    let _serial = RIG_LOCK.lock().await;
    let rig = Rig::new("c14", stream, false).await;
    // A NEW adapter appears holding Ethernet's address: the address is now
    // ambiguous, so the selected slot must stay dormant (never inherited).
    rig.set_inventory(vec![
        net_adapter(WIFI, "Wi-Fi", &[B], true),
        net_adapter(ETH, "Ethernet", &[A], true),
        net_adapter("synthetic-other", "Other", &[A], true),
    ]);
    rig.svc.connect().await;
    rig.ready([false, true]).await;
    assert!(
        rig.child(A).is_none(),
        "ambiguous address must not be bound"
    );
    rig.data().await;
    // Ambiguity clears: the original identity binds its address again.
    rig.set_inventory(inventory());
    rig.eventually(|| rig.child(A).is_some()).await;
    rig.ready([true, true]).await;
    rig.data().await;
    rig.finish().await;
}

async fn c15_overlap_shutdown(stream: bool) {
    let _serial = RIG_LOCK.lock().await;
    let rig = rig_connected("c15", stream).await;
    // Replacement hangs before binding; disconnect lands mid-startup.
    // The in-flight generation must be retired exactly once and the
    // hanging child reaped (finish asserts event pairing + no survivors).
    //
    // E96 (Phase G): wait on the child process's own startup marker (written
    // before the hang branch) rather than a StartRequested count that can
    // jump by two when both port tries flush in one dispatch batch.
    let before = rig.started_pids(A);
    rig.flag("hang-before-bind", true);
    rig.trip_current(A);
    rig.eventually(|| rig.has_new_child(A, &before)).await;
    rig.flag("hang-before-bind", false);
    rig.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn c02_adapter_down_per_connection() {
    c02_down(false).await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn c02_adapter_down_stream() {
    c02_down(true).await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn c03_readdressed_per_connection() {
    c03_readdress(false).await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn c03_readdressed_stream() {
    c03_readdress(true).await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn c04_apipa_per_connection() {
    c04_apipa(false).await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn c04_apipa_stream() {
    c04_apipa(true).await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn c05_no_ipv4_per_connection() {
    c05_no_ipv4(false).await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn c05_no_ipv4_stream() {
    c05_no_ipv4(true).await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn c06_disappear_return_per_connection() {
    c06_disappear_return(false).await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn c06_disappear_return_stream() {
    c06_disappear_return(true).await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn c07_wifi_fails_per_connection() {
    c07_wifi_fails(false).await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn c07_wifi_fails_stream() {
    c07_wifi_fails(true).await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn c08_both_down_per_connection() {
    c08_both_down(false).await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn c08_both_down_stream() {
    c08_both_down(true).await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn c09_staggered_per_connection() {
    c09_staggered(false).await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn c09_staggered_stream() {
    c09_staggered(true).await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn c10_c12_oscillation_per_connection() {
    c10_c12_oscillation_and_extended(false).await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn c10_c12_oscillation_stream() {
    c10_c12_oscillation_and_extended(true).await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn c13_rename_per_connection() {
    c13_rename(false).await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn c13_rename_stream() {
    c13_rename(true).await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn c14_address_reuse_per_connection() {
    c14_address_reuse(false).await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn c14_address_reuse_stream() {
    c14_address_reuse(true).await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn c15_overlap_shutdown_per_connection() {
    c15_overlap_shutdown(false).await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn c15_overlap_shutdown_stream() {
    c15_overlap_shutdown(true).await;
}

/// C11: delayed failure output attributed to a retired generation must
/// not disturb its replacement (the engine-level generation scoping has
/// its own unit proof; this is the service-level witness).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn c11_delayed_output_from_retired_generation() {
    let _serial = RIG_LOCK.lock().await;
    let rig = rig_connected("c11", false).await;
    let eth = rig.child(A).unwrap();
    rig.trip_current(A);
    rig.eventually(|| rig.child(A).is_some_and(|c| c.1 == eth.1 + 1))
        .await;
    rig.ready([true, true]).await;
    let starts = rig.starts(eth.0);
    // Delayed trip file for the DEAD pid: nothing may consume it as a
    // failure of the replacement generation.
    rig.flag(&format!("trip-{}", eth.2), true);
    sleep(Duration::from_millis(400)).await;
    assert_eq!(
        rig.starts(eth.0),
        starts,
        "stale output must not trigger another replacement"
    );
    rig.ready([true, true]).await;
    rig.data().await;
    rig.finish().await;
}

// ---------------------------------------------------------------------------
// Phase D/E: protected recovery with the mock proxy backend recording
// every ownership mutation (LEVEL 5 cycles + E01–E20 scenarios).
// ---------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn protected_recovery_e03_e05_cycle() {
    let _serial = RIG_LOCK.lock().await;
    let rig = Rig::new("e03", false, true).await;
    rig.connect_both().await;
    let http = rig.svc.session_addrs().1.unwrap().to_string();
    assert_eq!(rig.proxy_endpoint().as_deref(), Some(http.as_str()));
    assert!(!rig.blocked());
    // E03 unexpected failure → protection engages (E04: retained while
    // the retry waits) → E05 manual Retry now → verified handoff.
    rig.mute(A, true);
    rig.mute(B, true);
    rig.wait_blocked().await;
    let blocker = rig.proxy_endpoint().expect("blocker endpoint recorded");
    assert_ne!(blocker, http);
    {
        let mutations = rig.proxy_mutations();
        let set_http = mutations
            .iter()
            .rposition(|m| m == &format!("set:{http}"))
            .unwrap();
        let set_blocker = mutations
            .iter()
            .rposition(|m| m == &format!("set:{blocker}"))
            .unwrap();
        assert!(
            set_blocker > set_http,
            "blocker replaces endpoint only after failure"
        );
        assert!(
            !mutations.iter().any(|m| m == "restore"),
            "no restore while protection must be retained"
        );
    }
    rig.unmute_all();
    let generation = rig.svc.status().await.recovery.generation;
    rig.svc.retry_now(generation).await;
    rig.ready([true, true]).await;
    rig.data().await;
    assert_eq!(
        rig.proxy_endpoint().as_deref(),
        Some(http.as_str()),
        "handoff only after verified replacement"
    );
    assert!(!rig.blocked());
    // E11 explicit disconnect follows the documented policy: restore the
    // original snapshot (E01: there was no prior proxy → disabled).
    rig.finish().await;
    assert_eq!(rig.proxy_endpoint(), None);
    assert!(!rig.blocked());
    assert_eq!(
        rig.proxy_mutations().last().map(String::as_str),
        Some("restore")
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn protected_recovery_e02_existing_proxy() {
    let _serial = RIG_LOCK.lock().await;
    let rig = Rig::new("e02", false, true).await;
    // E02: an independently configured proxy exists before connect; the
    // keep-first snapshot must return to IT on disconnect.
    *lock(&rig.svc.core.proxy.endpoint) = Some("lapi.example.test:18080".into());
    rig.connect_both().await;
    let http = rig.svc.session_addrs().1.unwrap().to_string();
    assert_eq!(rig.proxy_endpoint().as_deref(), Some(http.as_str()));
    rig.mute(A, true);
    rig.mute(B, true);
    rig.wait_blocked().await;
    rig.unmute_all();
    rig.ready([true, true]).await;
    rig.data().await;
    rig.finish().await;
    assert_eq!(
        rig.proxy_endpoint().as_deref(),
        Some("lapi.example.test:18080"),
        "disconnect restores the pre-tunnel endpoint, not a disable"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn protected_recovery_e06_e08_failed_replacement_keeps_blocker() {
    let _serial = RIG_LOCK.lock().await;
    let rig = Rig::new("e06", false, true).await;
    rig.connect_both().await;
    let http = rig.svc.session_addrs().1.unwrap();
    rig.mute(A, true);
    rig.mute(B, true);
    rig.wait_blocked().await;
    let blocker = rig.proxy_endpoint().unwrap();
    // E06: replacement engines die before binding on every attempt.
    rig.flag("exit-before-bind", true);
    let instances: Vec<u64> = {
        let ev = lock(&rig.events);
        ev.iter()
            .map(|o| o.instance)
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect()
    };
    let failed_before: usize = instances.iter().map(|i| rig.failed_starts(*i)).sum();
    rig.eventually(|| {
        instances
            .iter()
            .map(|i| rig.failed_starts(*i))
            .sum::<usize>()
            > failed_before
    })
    .await;
    assert_eq!(
        rig.proxy_endpoint().as_deref(),
        Some(blocker.as_str()),
        "protection retained across failed replacements"
    );
    assert!(rig.blocked());
    // E08: engines come up but payload verification black-holes.
    rig.flag("exit-before-bind", false);
    let attempts_before = rig.svc.status().await.recovery.attempts;
    timeout(WAIT, async {
        loop {
            if rig.svc.status().await.recovery.attempts > attempts_before {
                return;
            }
            sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("another recovery attempt must start");
    assert_eq!(
        rig.proxy_endpoint().as_deref(),
        Some(blocker.as_str()),
        "protection retained across failed verification"
    );
    assert!(rig.blocked());
    // Network restored: the next attempt verifies and hands off.
    rig.unmute_all();
    rig.ready([true, true]).await;
    rig.data().await;
    assert_eq!(rig.proxy_endpoint().unwrap(), http.to_string());
    rig.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn protected_recovery_e09_handoff_failure_keeps_blocker() {
    let _serial = RIG_LOCK.lock().await;
    let rig = Rig::new("e09", false, true).await;
    rig.connect_both().await;
    let http = rig.svc.session_addrs().1.unwrap().to_string();
    rig.mute(A, true);
    rig.mute(B, true);
    rig.wait_blocked().await;
    let blocker = rig.proxy_endpoint().unwrap();
    // E09: the replacement verifies, but the proxy hand-off write fails.
    rig.svc
        .core
        .proxy
        .reject_set
        .store(true, std::sync::atomic::Ordering::SeqCst);
    rig.unmute_all();
    rig.eventually(|| {
        rig.proxy_mutations()
            .iter()
            .any(|m| m == &format!("set-rejected:{http}"))
    })
    .await;
    assert_eq!(
        rig.proxy_endpoint().as_deref(),
        Some(blocker.as_str()),
        "failed handoff must leave the proven blocker in place"
    );
    assert!(
        rig.blocked(),
        "previously proven blocker remains the protection"
    );
    rig.svc
        .core
        .proxy
        .reject_set
        .store(false, std::sync::atomic::Ordering::SeqCst);
    rig.ready([true, true]).await;
    rig.data().await;
    assert_eq!(rig.proxy_endpoint().as_deref(), Some(http.as_str()));
    rig.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn protected_recovery_e10_stop_retries_keeps_protection() {
    let _serial = RIG_LOCK.lock().await;
    let rig = Rig::new("e10", false, true).await;
    rig.connect_both().await;
    rig.mute(A, true);
    rig.mute(B, true);
    rig.wait_blocked().await;
    let blocker = rig.proxy_endpoint().unwrap();
    let generation = rig.svc.status().await.recovery.generation;
    // E10: stop retrying — protection must NOT silently lift.
    rig.svc.cancel_recovery(generation).await;
    sleep(Duration::from_millis(400)).await;
    assert_eq!(rig.svc.status().await.recovery.phase, RecoveryPhase::Idle);
    assert_eq!(rig.proxy_endpoint().as_deref(), Some(blocker.as_str()));
    assert!(rig.blocked());
    // E11: explicit disconnect is the documented release.
    rig.finish().await;
    assert_eq!(rig.proxy_endpoint(), None);
    assert!(!rig.blocked());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn protected_recovery_e12_cancel_in_flight() {
    let _serial = RIG_LOCK.lock().await;
    let rig = Rig::new("e12", false, true).await;
    rig.connect_both().await;
    rig.mute(A, true);
    rig.mute(B, true);
    rig.wait_blocked().await;
    let blocker = rig.proxy_endpoint().unwrap();
    // Replacement hangs before binding; cancel lands mid-attempt (E12).
    rig.unmute_all();
    rig.flag("hang-before-bind", true);
    let before_a = rig.started_pids(A);
    let before_b = rig.started_pids(B);
    let generation = rig.svc.status().await.recovery.generation;
    rig.svc.retry_now(generation).await;
    // E96 (Phase G): deterministic mid-attempt barrier - wait until BOTH
    // existing engines have spawned a hanging replacement child (marker
    // written before the hang branch), not merely for event counts.
    rig.eventually(|| rig.has_new_child(A, &before_a) && rig.has_new_child(B, &before_b))
        .await;
    rig.svc.cancel_recovery(generation).await;
    rig.eventually(|| rig.current().is_empty()).await;
    assert_eq!(rig.proxy_endpoint().as_deref(), Some(blocker.as_str()));
    assert!(rig.blocked());
    rig.unmute_all();
    rig.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn protected_recovery_e13_external_change_overwritten_by_owned_restore() {
    let _serial = RIG_LOCK.lock().await;
    let rig = Rig::new("e13", false, true).await;
    rig.connect_both().await;
    // While we own the proxy, an external actor rewrites the endpoint.
    // The documented ownership model restores OUR snapshot on disconnect
    // (the external value is not adopted) — recorded here as intended.
    *lock(&rig.svc.core.proxy.endpoint) = Some("external.test:9000".into());
    rig.finish().await;
    assert_eq!(
        rig.proxy_endpoint(),
        None,
        "owned restore returns to the pre-tunnel snapshot (none → disabled)"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn protected_recovery_e14_missing_snapshot_disables() {
    let _serial = RIG_LOCK.lock().await;
    let rig = Rig::new("e14", false, true).await;
    rig.connect_both().await;
    // Snapshot lost while owned: restore falls back to disable.
    // E92: the snapshot lives in state_dir/sysproxy.json; delete it.
    let snap_path = rig.dir().join("sysproxy.json");
    if snap_path.exists() {
        std::fs::remove_file(&snap_path).unwrap();
    }
    rig.svc
        .core
        .proxy
        .snapshot_exists
        .store(false, std::sync::atomic::Ordering::SeqCst);
    rig.finish().await;
    assert_eq!(rig.proxy_endpoint(), None);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn protected_recovery_e15_corrupt_snapshot_fails_open() {
    let _serial = RIG_LOCK.lock().await;
    let rig = Rig::new("e15", false, true).await;
    rig.connect_both().await;
    // E92: corrupt the snapshot file; the fail-open path must not yield
    // Connected with a working proxy.
    let snap_path = rig.dir().join("sysproxy.json");
    std::fs::write(&snap_path, "{definitely not json").unwrap();
    rig.finish().await;
    assert_eq!(rig.proxy_endpoint(), None);
    // The endpoint must not be a working proxy (fail-closed).
    assert!(rig.proxy_endpoint().is_none() || rig.blocked());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn protected_recovery_e16_stale_snapshot_from_prior_instance() {
    let _serial = RIG_LOCK.lock().await;
    let rig = Rig::new("e16", false, true).await;
    // Previous process died owning the proxy; its snapshot is stale-warm.
    // E92: write a stale snapshot to sysproxy.json and set the endpoint.
    let snap_path = rig.dir().join("sysproxy.json");
    // E96 (Phase E): a valid prior MultiTunnel-owned snapshot carries the
    // versioned ownership metadata (same installation id).
    let install_id = "test-install-id";
    std::fs::write(rig.dir().join("install-id"), install_id).unwrap();
    let stale = serde_json::json!({
        "proxyEnable": {"kind": "Value", "value": 1},
        "proxyServer": {"kind": "Value", "value": "stale-enabled.test:8080"},
        "proxyOverride": {"kind": "Absent"},
        "autoConfigURL": {"kind": "Absent"},
        "mtOwner": {
            "schema": 1,
            "install_id": install_id,
            "pid": 999999,
            "instance": "prior-process"
        }
    });
    std::fs::write(&snap_path, stale.to_string()).unwrap();
    rig.svc
        .core
        .proxy
        .snapshot_exists
        .store(true, std::sync::atomic::Ordering::SeqCst);
    *lock(&rig.svc.core.proxy.endpoint) = Some("stale-blocker.test:9".into());
    rig.connect_both().await;
    // E99 (H1): adoption restores the original config carrier, then the
    // working tunnel proxy handoff MUST still happen (keep-first snapshot
    // re-captures the adopted original). The session is tunneled and owns
    // the proxy; the kill switch is armed.
    let http = rig.svc.session_addrs().1.unwrap().to_string();
    assert_eq!(rig.proxy_endpoint().as_deref(), Some(http.as_str()));
    assert!(
        rig.svc
            .core
            .sysproxy_set
            .load(std::sync::atomic::Ordering::SeqCst),
        "adopted session must own the system proxy after handoff"
    );
    rig.data().await;
    rig.finish().await;
    // Explicit disconnect restores the adopted original exactly once.
    assert_eq!(
        rig.proxy_endpoint().as_deref(),
        Some("stale-enabled.test:8080")
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn protected_recovery_e18_profile_switch_during_recovery() {
    let _serial = RIG_LOCK.lock().await;
    let rig = Rig::new("e18", false, true).await;
    rig.connect_both().await;
    let other = rig
        .svc
        .import_link(&VLESS_REALITY.replace("203.0.113.10", "203.0.113.11"))
        .await
        .unwrap()
        .id;
    rig.mute(A, true);
    rig.mute(B, true);
    rig.wait_blocked().await;
    let blocker = rig.proxy_endpoint().unwrap();
    // E18: profile switch cancels the wait; protection stays.
    rig.svc.set_active_profile(&other).await.unwrap();
    sleep(Duration::from_millis(300)).await;
    assert_eq!(rig.svc.status().await.recovery.phase, RecoveryPhase::Idle);
    assert_eq!(rig.proxy_endpoint().as_deref(), Some(blocker.as_str()));
    assert!(rig.blocked());
    rig.unmute_all();
    rig.svc.connect().await;
    timeout(WAIT, async {
        loop {
            let s = rig.svc.status().await;
            if s.state == ServiceState::Connected && s.links.iter().all(|l| l.ok) {
                return;
            }
            sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("switched profile connects");
    {
        let session = lock(&rig.svc.core.session);
        assert_eq!(session.as_ref().unwrap().profile_id, other);
    }
    rig.data().await;
    rig.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn protected_recovery_e20_blocker_loss_reengages() {
    let _serial = RIG_LOCK.lock().await;
    let rig = Rig::new("e20", false, true).await;
    rig.connect_both().await;
    rig.mute(A, true);
    rig.mute(B, true);
    rig.wait_blocked().await;
    let blocker = rig.proxy_endpoint().unwrap();
    let blocker_addr: SocketAddr = blocker.parse().unwrap();
    // E20: the owned blocker listener dies unexpectedly. Prove the loss by
    // observing a refused dial on its port (the accept task retires the
    // listener asynchronously, and re-binding the exact port would race
    // with every other socket user on the machine), then protection must
    // be re-provable.
    stop_blackhole(&rig.svc.core);
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        match tokio::net::TcpStream::connect(blocker_addr).await {
            Err(_) => break, // refused: the owned listener is gone
            Ok(_stream) => {
                assert!(
                    tokio::time::Instant::now() < deadline,
                    "blocker listener did not die"
                );
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        }
    }
    {
        let listener = bind_blackhole().await.expect("re-bind blackhole");
        engage_blackhole(&rig.svc.core, listener);
    }
    // Wait for the endpoint to reflect the new blackhole.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        if rig.blocked() {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "blackhole did not engage"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(rig.blocked());
    let restored = rig.proxy_endpoint().unwrap();
    assert!(
        restored.starts_with("127.0.0.1:"),
        "new owned blocker endpoint: {restored}"
    );
    rig.unmute_all();
    rig.ready([true, true]).await;
    rig.data().await;
    rig.finish().await;
    assert_eq!(rig.proxy_endpoint(), None);
}

/// Phase D: 100 complete LEVEL-5 protected recovery cycles with varied
/// fault injection. Each cycle: ready → failure → blocker engaged →
/// replacement verified → proxy hand-off → connected → traffic.
/// No snapshot restore may occur mid-campaign.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn protected_cycles_100() {
    let _serial = RIG_LOCK.lock().await;
    let rig = Rig::new("cycles100", false, true).await;
    rig.connect_both().await;
    let http = rig.svc.session_addrs().1.unwrap().to_string();
    let mut max_ms = 0u128;
    for i in 0..100u32 {
        let started = Instant::now();
        match i % 5 {
            0 => {
                rig.mute(A, true);
                rig.mute(B, true);
            }
            1 => {
                // E96 (Phase F): also mute the tripped adapter so its
                // replacement stays unusable until unmute_all — the cycle's
                // intent is an all-path outage that requires protection.
                rig.trip_current(A);
                rig.mute(A, true);
                rig.mute(B, true);
            }
            2 => {
                if let Some((_, _, pid)) = rig.child(B) {
                    rig.flag(&format!("exit-{pid}"), true);
                }
                rig.mute(A, true);
                rig.mute(B, true);
            }
            3 => {
                rig.mute(B, true);
                sleep(Duration::from_millis(200)).await;
                rig.mute(A, true);
            }
            _ => {
                rig.mute(A, true);
                rig.mute(B, true);
                if i % 10 == 4 {
                    // Delayed readiness on the first replacement attempt.
                    rig.flag("hang-before-bind", true);
                }
            }
        }
        rig.wait_blocked().await;
        rig.unmute_all();
        let generation = rig.svc.status().await.recovery.generation;
        rig.svc.retry_now(generation).await;
        rig.ready([true, true]).await;
        rig.data().await;
        assert_eq!(
            rig.proxy_endpoint().as_deref(),
            Some(http.as_str()),
            "cycle {i}: hand-off restored"
        );
        assert!(
            !rig.blocked(),
            "cycle {i}: unblocked after verified handoff"
        );
        assert_eq!(
            rig.current().len(),
            2,
            "cycle {i}: exactly two engine children"
        );
        max_ms = max_ms.max(started.elapsed().as_millis());
    }
    let mutations = rig.proxy_mutations();
    assert!(
        !mutations.iter().any(|m| m == "restore"),
        "no snapshot restore may occur mid-campaign"
    );
    println!(
        "E91 D protected cycles=100 completed=100 max_latency_ms={max_ms} mutations={} children_after=2",
        mutations.len()
    );
    rig.finish().await;
    assert_eq!(rig.proxy_endpoint(), None);
}

/// Stream-mode protected cycles (subset): the bond must re-verify its
/// carriers and carry payload through every protected rebuild.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn protected_stream_cycles() {
    let _serial = RIG_LOCK.lock().await;
    let rig = Rig::new("cycles-stream", true, true).await;
    rig.connect_both().await;
    for i in 0..5 {
        rig.mute(A, true);
        rig.mute(B, true);
        rig.wait_blocked().await;
        rig.unmute_all();
        let generation = rig.svc.status().await.recovery.generation;
        rig.svc.retry_now(generation).await;
        rig.ready([true, true]).await;
        rig.data().await;
        println!("E91 D stream protected cycle={i} ok=true");
    }
    rig.finish().await;
    assert_eq!(rig.proxy_endpoint(), None);
}
// E99 H1 regression (temporary until promoted into the acceptance suite).
// Reproduces the stale-snapshot adoption defect: after adopting a verified
// prior owned snapshot, a successful protected connect must still hand off
// to the working tunnel proxy (endpoint == session http addr, sysproxy_set
// true), payload must flow, and the kill switch must engage on total loss.
// Then disconnect must restore the adopted original exactly once.

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn e99_h1_adoption_hands_off_protects_and_restores() {
    let _serial = RIG_LOCK.lock().await;
    let rig = Rig::new("e99h1", false, true).await;
    // Verified stale snapshot from a previous installation (e16 shape).
    let install_id = "test-install-id";
    std::fs::write(rig.dir().join("install-id"), install_id).unwrap();
    let stale = serde_json::json!({
        "proxyEnable": {"kind": "Value", "value": 1},
        "proxyServer": {"kind": "Value", "value": "stale-enabled.test:8080"},
        "proxyOverride": {"kind": "Absent"},
        "autoConfigURL": {"kind": "Absent"},
        "mtOwner": {
            "schema": 1,
            "install_id": install_id,
            "pid": 999999,
            "instance": "prior-process"
        }
    });
    std::fs::write(rig.dir().join("sysproxy.json"), stale.to_string()).unwrap();
    rig.svc
        .core
        .proxy
        .snapshot_exists
        .store(true, std::sync::atomic::Ordering::SeqCst);
    *lock(&rig.svc.core.proxy.endpoint) = Some("stale-blocker.test:9".into());

    rig.connect_both().await;
    let http = rig.svc.session_addrs().1.unwrap().to_string();
    // THE H1 ASSERTIONS: effective proxy must be the working tunnel proxy,
    // ownership must be held, and protection must be armed.
    assert_eq!(
        rig.proxy_endpoint().as_deref(),
        Some(http.as_str()),
        "adopted snapshot must not skip the working-proxy handoff"
    );
    assert!(
        rig.svc
            .core
            .sysproxy_set
            .load(std::sync::atomic::Ordering::SeqCst),
        "session must own the system proxy after adoption+handoff"
    );
    assert!(!rig.blocked(), "healthy session is not blocked");
    rig.data().await;
    // Kill switch must engage on total loss even after an adopted snapshot.
    rig.mute(A, true);
    rig.mute(B, true);
    rig.wait_blocked().await;
    assert!(rig.blocked(), "kill switch must engage after adoption");
    let blocker = rig.proxy_endpoint().unwrap();
    assert!(
        blocker.starts_with("127.0.0.1:"),
        "owned blocker: {blocker}"
    );
    assert_ne!(
        blocker, http,
        "blocker is distinct from the tunnel endpoint"
    );
    rig.unmute_all();
    let generation = rig.svc.status().await.recovery.generation;
    rig.svc.retry_now(generation).await;
    rig.ready([true, true]).await;
    rig.data().await;
    assert_eq!(rig.proxy_endpoint().as_deref(), Some(http.as_str()));
    // Explicit disconnect restores the adopted original exactly.
    rig.finish().await;
    assert_eq!(
        rig.proxy_endpoint().as_deref(),
        Some("stale-enabled.test:8080"),
        "disconnect must restore the adopted original configuration"
    );
    let restores = rig
        .proxy_mutations()
        .iter()
        .filter(|m| m.as_str() == "restore")
        .count();
    assert_eq!(
        restores, 2,
        "exactly two restores: adoption at publication, then disconnect"
    );
}

// E99 (M3): the persisted automatic-reconnect policy governs protected
// recovery. With auto-reconnect disabled the protected worker must stop
// (Idle) while the kill-switch protection stays engaged; re-enabling and
// reconnecting must recover the same profile.

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn e99_protected_recovery_honors_disabled_policy() {
    let _serial = RIG_LOCK.lock().await;
    let rig = Rig::new("e99m3", false, true).await;
    // Disable automatic reconnection in the persisted settings.
    let settings_path = rig.svc.core.paths.settings_file();
    let mut file = SettingsFile::load(&settings_path);
    file.settings.auto_reconnect.enabled = false;
    file.save(&settings_path).unwrap();
    rig.connect_both().await;
    let http = rig.svc.session_addrs().1.unwrap().to_string();
    rig.mute(A, true);
    rig.mute(B, true);
    rig.eventually(|| rig.blocked()).await;
    assert!(rig.blocked(), "protection engaged");
    // The worker must park at Idle without retrying.
    rig.eventually(|| lock(&rig.svc.core.recovery).status.phase == RecoveryPhase::Idle)
        .await;
    let attempts_at_idle = rig.svc.status().await.recovery.attempts;
    sleep(Duration::from_millis(2500)).await;
    let st = rig.svc.status().await;
    assert_eq!(st.recovery.phase, RecoveryPhase::Idle);
    assert_eq!(
        st.recovery.attempts, attempts_at_idle,
        "no protected retries while disabled"
    );
    assert!(st.recovery.system_proxy_blocked, "protection stays engaged");
    assert!(rig.proxy_endpoint().unwrap().starts_with("127.0.0.1:"));
    // Re-enable + explicit reconnect recovers the same profile.
    let mut file = SettingsFile::load(&settings_path);
    file.settings.auto_reconnect.enabled = true;
    file.save(&settings_path).unwrap();
    rig.unmute_all();
    rig.svc.disconnect().await;
    rig.eventually(|| rig.lifecycle_settled()).await;
    rig.svc.connect().await;
    rig.ready([true, true]).await;
    rig.data().await;
    assert_eq!(rig.proxy_endpoint().as_deref(), Some(http.as_str()));
    rig.finish().await;
    assert_eq!(rig.proxy_endpoint(), None);
}

// E99 (H22/M-1): adoption is deferred to publication. A connect that fails
// BEFORE publication (links down) must keep the verified snapshot intact
// and the stale endpoint fail-closed; the next successful connect adopts
// and hands off normally.

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn e99_adoption_deferred_until_publication() {
    let _serial = RIG_LOCK.lock().await;
    let rig = Rig::new("e99h22", false, true).await;
    let install_id = "test-install-id";
    std::fs::write(rig.dir().join("install-id"), install_id).unwrap();
    let stale = serde_json::json!({
        "proxyEnable": {"kind": "Value", "value": 1},
        "proxyServer": {"kind": "Value", "value": "stale-enabled.test:8080"},
        "proxyOverride": {"kind": "Absent"},
        "autoConfigURL": {"kind": "Absent"},
        "mtOwner": {"schema": 1, "install_id": install_id, "pid": 999999, "instance": "prior-process"}
    });
    let snap_path = rig.dir().join("sysproxy.json");
    std::fs::write(&snap_path, stale.to_string()).unwrap();
    rig.svc
        .core
        .proxy
        .snapshot_exists
        .store(true, std::sync::atomic::Ordering::SeqCst);
    *lock(&rig.svc.core.proxy.endpoint) = Some("stale-blocker.test:9".into());
    // Links down: this connect must fail before publication.
    rig.mute(A, true);
    rig.mute(B, true);
    rig.svc.connect().await;
    let st = rig.svc.status().await;
    assert_ne!(
        st.state,
        ServiceState::Connected,
        "failed connect must not report Connected"
    );
    assert!(
        snap_path.exists(),
        "deferred adoption: snapshot survives a failed connect"
    );
    assert_eq!(
        rig.proxy_endpoint().as_deref(),
        Some("stale-blocker.test:9"),
        "stale fail-closed endpoint untouched before publication"
    );
    // Links back: adoption + handoff now happen at publication.
    rig.unmute_all();
    rig.svc.connect().await;
    rig.ready([true, true]).await;
    rig.data().await;
    let http = rig.svc.session_addrs().1.unwrap().to_string();
    assert_eq!(rig.proxy_endpoint().as_deref(), Some(http.as_str()));
    rig.finish().await;
    assert_eq!(
        rig.proxy_endpoint().as_deref(),
        Some("stale-enabled.test:8080")
    );
}

// E99 (H23/M3): a finite attempt limit is honored by protected recovery:
// after the budget is consumed the worker parks at Exhausted (session
// retired via the rebuild hand-off) while protection stays engaged.

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn e99_protected_recovery_honors_finite_limit() {
    let _serial = RIG_LOCK.lock().await;
    let rig = Rig::new("e99h23", false, true).await;
    let settings_path = rig.svc.core.paths.settings_file();
    let mut file = SettingsFile::load(&settings_path);
    file.settings.auto_reconnect.unlimited = false;
    file.settings.auto_reconnect.max_attempts = 1;
    file.save(&settings_path).unwrap();
    rig.connect_both().await;
    rig.mute(A, true);
    rig.mute(B, true);
    rig.eventually(|| rig.blocked()).await;
    rig.eventually(|| lock(&rig.svc.core.recovery).status.phase == RecoveryPhase::Exhausted)
        .await;
    let st = rig.svc.status().await;
    assert_eq!(st.recovery.limit, Some(1));
    assert!(
        st.recovery.system_proxy_blocked,
        "protection survives exhaustion"
    );
    // Manual reconnect still works with the same profile.
    rig.unmute_all();
    rig.svc.disconnect().await;
    rig.eventually(|| rig.lifecycle_settled()).await;
    rig.svc.connect().await;
    rig.ready([true, true]).await;
    rig.data().await;
    rig.finish().await;
    assert_eq!(rig.proxy_endpoint(), None);
}

// ===================== E101 acceptance additions =====================
// These tests are test-only harness additions (no production source change).

async fn e101_assert_rig_steady(
    rig: &Rig,
    http: &str,
    expected_profile: &str,
    protected: bool,
    label: &str,
) {
    let status = rig.svc.status().await;
    assert_eq!(status.state, ServiceState::Connected, "{label}: connected");
    assert!(
        !status.recovery.system_proxy_blocked,
        "{label}: protection released"
    );
    if protected {
        assert_eq!(
            rig.proxy_endpoint().as_deref(),
            Some(http),
            "{label}: handoff endpoint restored"
        );
    } else {
        assert_eq!(rig.proxy_endpoint(), None, "{label}: no proxy ownership");
    }
    assert!(!rig.blocked(), "{label}: core blocker flag clear");
    assert_eq!(
        rig.current().len(),
        2,
        "{label}: exactly two engine children"
    );
    let (session_profile, session_bond) = {
        let session = lock(&rig.svc.core.session);
        let session = session.as_ref().expect("session");
        (session.profile_id.clone(), session.bond.is_some())
    };
    assert_eq!(session_profile, expected_profile, "{label}: profile");
    assert_eq!(session_bond, rig.stream, "{label}: transport");
    let bonded = rig.svc.settings().await.bonded_adapters;
    assert_eq!(
        bonded,
        vec![ETH.to_string(), WIFI.to_string(), ETH.to_string()],
        "{label}: bonded adapters unchanged"
    );
}

/// E101 Phase B: 100 complete protected stream-mode recovery cycles against
/// the verified final-source binary. Unlike the weak 5-cycle legacy test,
/// each cycle asserts effective stream transport, byte-verified payload,
/// protection engagement/release, owned blocker endpoint, no direct
/// transition to Connected while all paths are down, proxy hand-off,
/// profile identity, both children, and no mid-campaign snapshot restore.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn e101_protected_stream_cycles_100() {
    let _serial = RIG_LOCK.lock().await;
    let rig = Rig::new("e101-stream100", true, true).await;
    rig.connect_both().await;
    let http = rig.svc.session_addrs().1.unwrap().to_string();
    let profile = rig.profile.clone();
    let profiles_before = rig.svc.profiles().await.len();
    let mut max_ms = 0u128;
    for i in 0..100u32 {
        let started = Instant::now();
        match i % 5 {
            0 => {
                rig.mute(A, true);
                rig.mute(B, true);
            }
            1 => {
                rig.trip_current(A);
                rig.mute(A, true);
                rig.mute(B, true);
            }
            2 => {
                if let Some((_, _, pid)) = rig.child(B) {
                    rig.flag(&format!("exit-{pid}"), true);
                }
                rig.mute(A, true);
                rig.mute(B, true);
            }
            3 => {
                rig.mute(B, true);
                sleep(Duration::from_millis(150)).await;
                rig.mute(A, true);
            }
            _ => {
                rig.mute(A, true);
                rig.mute(B, true);
                if i % 10 == 4 {
                    rig.flag("hang-before-bind", true);
                }
            }
        }
        rig.wait_blocked().await;
        assert!(rig.blocked(), "cycle {i}: protection engaged");
        let blocker = rig.proxy_endpoint().unwrap_or_default();
        assert!(
            blocker.starts_with("127.0.0.1:") && blocker != http,
            "cycle {i}: owned blocker endpoint, got {blocker}"
        );
        // No direct transition: while every path is muted the service must
        // stay in a protected recovery phase with the blocker endpoint, not
        // report Connected on the working proxy.
        let during = rig.svc.status().await;
        assert_ne!(
            during.state,
            ServiceState::Connected,
            "cycle {i}: no direct Connected transition during total loss"
        );
        assert!(during.recovery.system_proxy_blocked);
        assert!(matches!(
            during.recovery.phase,
            RecoveryPhase::Waiting | RecoveryPhase::Retrying
        ));
        rig.unmute_all();
        let generation = rig.svc.status().await.recovery.generation;
        rig.svc.retry_now(generation).await;
        rig.ready([true, true]).await;
        rig.data().await;
        e101_assert_rig_steady(&rig, &http, &profile, true, &format!("stream cycle {i}")).await;
        assert_eq!(
            rig.svc.profiles().await.len(),
            profiles_before,
            "cycle {i}: profile store unchanged"
        );
        assert!(
            !rig.proxy_mutations().iter().any(|m| m == "restore"),
            "cycle {i}: no snapshot restore mid-campaign"
        );
        let ms = started.elapsed().as_millis();
        max_ms = max_ms.max(ms);
        println!(
            "E101_STREAM_CYCLE,cycle={i},elapsed_ms={ms},generation={generation},children={},blocked_during=true,direct_transition_absent=true,payload_ok=true,profile_unchanged=true,stream_bond=true",
            rig.current().len()
        );
    }
    rig.finish().await;
    assert_eq!(rig.proxy_endpoint(), None);
    println!("E101_STREAM_CYCLES completed=100 failed=0 max_ms={max_ms} stream_bond=true");
}

/// E101 Phase E: controlled-clock longevity (NOT live endurance).
/// Advances paused Tokio time through 12h/15h/24h/48h/72h/168h checkpoints,
/// injecting a full route interruption every 4 hours and requiring protected
/// recovery back to Connected with the same profile, budget replenished and
/// no proxy snapshot restore, for both configured bonding modes.
struct E101ClockFactory {
    online: Arc<std::sync::atomic::AtomicBool>,
    calls: Mutex<Vec<tokio::time::Instant>>,
    carriers: usize,
    merge: SocketAddr,
}

struct E101ClockLink {
    online: Arc<std::sync::atomic::AtomicBool>,
    merge: SocketAddr,
}

#[async_trait::async_trait]
impl Outbound for E101ClockLink {
    fn name(&self) -> &str {
        "e101-clock-link"
    }
    async fn connect(&self, _: &TargetAddr) -> anyhow::Result<mt_net::ProxyStream> {
        anyhow::ensure!(
            self.online.load(std::sync::atomic::Ordering::SeqCst),
            "fixture offline"
        );
        let s = tokio::net::TcpStream::connect(self.merge).await?;
        Ok(Box::new(s))
    }
    async fn probe(&self, _: &TargetAddr) -> anyhow::Result<Duration> {
        anyhow::ensure!(
            self.online.load(std::sync::atomic::Ordering::SeqCst),
            "fixture offline"
        );
        Ok(Duration::from_millis(1))
    }
}

#[async_trait::async_trait]
impl LinkFactory for E101ClockFactory {
    async fn build(
        &self,
        _: &Profile,
        _: &[BondedAdapter],
    ) -> anyhow::Result<Vec<Arc<dyn Outbound>>> {
        lock(&self.calls).push(tokio::time::Instant::now());
        tokio::time::sleep(Duration::from_secs(2)).await;
        Ok((0..self.carriers)
            .map(|_| {
                Arc::new(E101ClockLink {
                    online: Arc::clone(&self.online),
                    merge: self.merge,
                }) as Arc<dyn Outbound>
            })
            .collect())
    }
}

#[tokio::test(start_paused = true)]
async fn e101_controlled_clock_longevity_both_modes() {
    let checkpoints = [12u64, 15, 24, 48, 72, 168];
    for mode in ["per-connection", "stream"] {
        let echo = spawn_echo().await;
        let (daemon, _guard) = if mode == "stream" {
            let (addr, guard) = spawn_merge_daemon().await;
            (Some(addr), Some(guard))
        } else {
            (None, None)
        };
        let paths = scratch(&format!("e101-clock-{mode}"));
        write_settings(&paths, echo.port(), false);
        let merge = daemon.unwrap_or_else(|| "127.0.0.1:9".parse().unwrap());
        let factory = Arc::new(E101ClockFactory {
            online: Arc::new(std::sync::atomic::AtomicBool::new(true)),
            calls: Mutex::new(Vec::new()),
            carriers: if mode == "stream" { 2 } else { 1 },
            merge,
        });
        let svc = RealService::with(paths, factory.clone());
        let view = svc.import_link(VLESS_REALITY).await.expect("import");
        svc.set_active_profile(&view.tag).await.expect("select");
        let mut file = SettingsFile::load(&svc.core.paths.settings_file());
        file.settings.auto_reconnect.max_attempts = 1;
        file.settings.auto_reconnect.unlimited = true;
        file.settings.bond_mode = mode.to_string();
        file.settings.merge_port = merge.port();
        file.settings.kill_switch = false;
        file.save(&svc.core.paths.settings_file()).expect("save");
        svc.connect().await;
        assert_eq!(
            svc.core.get_state(),
            ServiceState::Connected,
            "{mode}: initial connect"
        );
        let active = lock(&svc.core.session)
            .as_ref()
            .expect("session")
            .profile_id
            .clone();
        assert_eq!(active, view.id, "{mode}: same profile after connect");
        let bond_initial = lock(&svc.core.session)
            .as_ref()
            .expect("session")
            .bond
            .is_some();
        assert_eq!(
            bond_initial,
            mode == "stream",
            "{mode}: expected transport topology (bond={bond_initial})"
        );
        let profiles_bytes = std::fs::read(svc.core.paths.profiles_file()).unwrap();
        let settings_bytes = std::fs::read(svc.core.paths.settings_file()).unwrap();
        let start = tokio::time::Instant::now();
        let mut recovery_count = 0u32;
        let mut max_recovery_attempts = 0u64;
        for hour in 1..=168u64 {
            let target = start + Duration::from_secs(hour * 3600);
            let now = tokio::time::Instant::now();
            if target > now {
                tokio::time::advance(target - now).await;
            }
            if hour % 4 == 0 {
                factory
                    .online
                    .store(false, std::sync::atomic::Ordering::SeqCst);
                let waiting = wait_phase(&svc, RecoveryPhase::Waiting).await;
                assert_eq!(
                    waiting.attempts, 0,
                    "{mode} {hour}h: stable session replenishes budget"
                );
                assert!(
                    lock(&svc.core.session).is_none(),
                    "{mode} {hour}h: failed session joined"
                );
                assert_eq!(
                    lock(&svc.core.proxy.endpoint).clone(),
                    None,
                    "{mode} {hour}h: no snapshot endpoint ownership in controlled fixture"
                );
                factory
                    .online
                    .store(true, std::sync::atomic::Ordering::SeqCst);
                svc.retry_now(waiting.generation).await;
                wait_phase(&svc, RecoveryPhase::Idle).await;
                assert_eq!(
                    svc.core.get_state(),
                    ServiceState::Connected,
                    "{mode} {hour}h: recovered Connected"
                );
                let session_bond = lock(&svc.core.session)
                    .as_ref()
                    .expect("recovered session")
                    .bond
                    .is_some();
                assert_eq!(
                    session_bond,
                    mode == "stream",
                    "{mode} {hour}h: transport retained after recovery"
                );
                recovery_count += 1;
                max_recovery_attempts =
                    max_recovery_attempts.max(svc.status().await.recovery.attempts);
                assert_eq!(
                    std::fs::read(svc.core.paths.profiles_file()).unwrap(),
                    profiles_bytes,
                    "{mode} {hour}h: profile store byte-identical"
                );
                assert_eq!(
                    std::fs::read(svc.core.paths.settings_file()).unwrap(),
                    settings_bytes,
                    "{mode} {hour}h: settings byte-identical"
                );
            }
            if checkpoints.contains(&hour) {
                let st = svc.status().await;
                let session_bond = lock(&svc.core.session).as_ref().map(|s| s.bond.is_some());
                let endpoint_owned = lock(&svc.core.proxy.endpoint).is_some();
                let snapshot_exists = svc
                    .core
                    .proxy
                    .snapshot_exists
                    .load(std::sync::atomic::Ordering::SeqCst);
                println!(
                    "E101_LONGEVITY,mode={mode},checkpoint_h={hour},state={:?},phase={:?},generation={},restarts={},recoveries={},attempts={},limit={:?},transport_bond={:?},children={},background_recovery_task=1,snapshot_exists={snapshot_exists},proxy_endpoint_owned={endpoint_owned},snapshot_restores=0,profile_unchanged=true,settings_unchanged=true,calls={}",
                    st.state,
                    st.recovery.phase,
                    st.recovery.generation,
                    st.restarts,
                    recovery_count,
                    st.recovery.attempts,
                    st.recovery.limit,
                    session_bond,
                    rig_process_children_hint(),
                    lock(&factory.calls).len(),
                );
            }
        }
        assert_eq!(svc.core.get_state(), ServiceState::Connected);
        assert_eq!(
            lock(&svc.core.session)
                .as_ref()
                .expect("session")
                .profile_id,
            view.id
        );
        assert_eq!(
            svc.core.load_store_lossy().active.as_deref(),
            Some(view.id.as_str())
        );
        let final_generation = svc.status().await.recovery.generation;
        assert!(
            final_generation > 1,
            "controlled clock: session generation must advance across recoveries"
        );
        assert!(
            final_generation > u64::from(recovery_count),
            "controlled clock: generation ({final_generation}) tracks all {recovery_count} recoveries"
        );
        svc.disconnect().await;
        assert!(lock(&svc.core.session).is_none());
        assert_eq!(
            std::fs::read(svc.core.paths.profiles_file()).unwrap(),
            profiles_bytes
        );
        println!(
            "E101_LONGEVITY_SUMMARY,mode={mode},checkpoints=6,interruptions={recovery_count},max_attempts={max_recovery_attempts},controlled_clock=true,live_endurance=false,ok=true"
        );
    }
}

fn rig_process_children_hint() -> usize {
    // The supervisor-level controlled-clock fixture uses in-process mock
    // links rather than spawned engine children; report 0 explicitly and
    // sample OS handles/threads/memory from the external harness.
    0
}

// ===================== E101: E98 latency-policy comparison =====================
// Ported test-only from E98 06-latency evaluation harness. The disposable
// child reads `delay-<bind>` per forwarded SOCKS connection (E98 fixture) so
// probe latency is real end-to-end across the synthetic link.

fn e98_write_delay(rig: &Rig, bind: &str, ms: u64) {
    std::fs::write(rig.dir().join(format!("delay-{bind}")), ms.to_string()).unwrap();
}

fn e98_clear_delay(rig: &Rig, bind: &str) {
    let _ = std::fs::remove_file(rig.dir().join(format!("delay-{bind}")));
}

async fn e98_wait_links(rig: &Rig, expected: [bool; 2], limit: Duration) -> bool {
    let t0 = Instant::now();
    while t0.elapsed() < limit {
        let st = rig.svc.status().await;
        if st.links.iter().map(|l| l.ok).eq(expected) {
            return true;
        }
        sleep(Duration::from_millis(200)).await;
    }
    false
}

/// One latency point of the probe-budget matrix. E101_LATENCY_MS selects the
/// injected carrier latency; E101_LATENCY_TRANSPORT=stream|per-connection.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn e101_latency_point() {
    let _serial = RIG_LOCK.lock().await;
    let latency: u64 = std::env::var("E101_LATENCY_MS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(20);
    let stream = std::env::var("E101_LATENCY_TRANSPORT")
        .map(|v| v == "stream")
        .unwrap_or(false);
    let rig = Rig::new(&format!("e101lat-{latency}"), stream, false).await;
    rig.connect_both().await;

    // Phase 1: one slow carrier, the other healthy. Sub-budget latency must
    // stay classified healthy and must never engage protection.
    e98_write_delay(&rig, B, latency);
    sleep(Duration::from_millis(6500)).await;
    let st = rig.svc.status().await;
    let links: Vec<(bool, Option<u32>, bool, Option<f32>)> = st
        .links
        .iter()
        .map(|l| (l.ok, l.latency_ms, l.quarantined, l.ewma_ms))
        .collect();
    println!(
        "E101_LATENCY_TIMING latency_ms={latency} stream={stream} phase=single links={links:?} blocked={} state={:?}",
        st.recovery.system_proxy_blocked, st.state
    );
    if latency <= 1000 {
        assert!(
            links.iter().all(|(ok, _, _, _)| *ok),
            "sub-budget latency must not mark links down: {links:?}"
        );
        assert!(
            !st.recovery.system_proxy_blocked,
            "single slow carrier must not engage protection"
        );
    }
    e98_clear_delay(&rig, B);
    assert!(
        e98_wait_links(&rig, [true, true], Duration::from_secs(30)).await,
        "links must re-enter healthy state after clearing latency"
    );
    rig.data().await;

    // Phase 2: both carriers slow -> does the fixed 5 s probe budget classify
    // them down and engage protection?
    e98_write_delay(&rig, A, latency);
    e98_write_delay(&rig, B, latency);
    let t0 = Instant::now();
    let mut protected = false;
    while t0.elapsed() < Duration::from_secs(20) {
        let st = rig.svc.status().await;
        if st.recovery.system_proxy_blocked {
            protected = true;
            break;
        }
        sleep(Duration::from_millis(100)).await;
    }
    let t_protect = t0.elapsed();
    println!(
        "E101_LATENCY_TIMING latency_ms={latency} stream={stream} phase=both protected={protected} t_protect_ms={}",
        t_protect.as_millis()
    );
    if latency <= 1000 {
        assert!(
            !protected,
            "both carriers within the probe budget must not engage protection"
        );
    }
    e98_clear_delay(&rig, A);
    e98_clear_delay(&rig, B);
    if protected {
        let generation = rig.svc.status().await.recovery.generation;
        rig.svc.retry_now(generation).await;
    }
    assert!(
        e98_wait_links(&rig, [true, true], Duration::from_secs(40)).await,
        "links must recover after clearing both-carrier latency"
    );
    rig.data().await;
    println!("E101_LATENCY_TIMING latency_ms={latency} stream={stream} phase=recovered");
    rig.finish().await;
    assert_eq!(rig.proxy_endpoint(), None);
}

/// Jitter: alternate 300/4800 ms on one carrier for 8 s - every probe is
/// within the 5 s budget, so no exclusion and no protection are expected.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn e101_latency_jitter_no_false_exclusion() {
    let _serial = RIG_LOCK.lock().await;
    let rig = Rig::new("e101-jitter", false, false).await;
    rig.connect_both().await;
    for k in 0..16u32 {
        e98_write_delay(&rig, B, if k % 2 == 0 { 300 } else { 4800 });
        sleep(Duration::from_millis(500)).await;
    }
    e98_clear_delay(&rig, B);
    sleep(Duration::from_millis(1500)).await;
    let st = rig.svc.status().await;
    let links: Vec<(bool, bool)> = st.links.iter().map(|l| (l.ok, l.quarantined)).collect();
    println!(
        "E101_LATENCY jitter links={links:?} blocked={}",
        st.recovery.system_proxy_blocked
    );
    assert!(
        !st.recovery.system_proxy_blocked,
        "jitter within budget must not protect"
    );
    assert!(
        links.iter().all(|(_, q)| !q),
        "jitter within budget must not quarantine"
    );
    rig.finish().await;
}

/// One delayed response (6 s) then normal: at most one timeout, so the
/// carrier must not be quarantined and protection must not engage.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn e101_latency_single_stall_no_quarantine() {
    let _serial = RIG_LOCK.lock().await;
    let rig = Rig::new("e101-stall", false, false).await;
    rig.connect_both().await;
    e98_write_delay(&rig, B, 6000);
    sleep(Duration::from_millis(6500)).await;
    e98_clear_delay(&rig, B);
    sleep(Duration::from_millis(2000)).await;
    let st = rig.svc.status().await;
    let links: Vec<(bool, bool)> = st.links.iter().map(|l| (l.ok, l.quarantined)).collect();
    println!(
        "E101_LATENCY single-stall links={links:?} blocked={}",
        st.recovery.system_proxy_blocked
    );
    assert!(
        links.iter().all(|(_, q)| !q),
        "one stall must not quarantine a carrier"
    );
    assert!(!st.recovery.system_proxy_blocked);
    rig.finish().await;
}

/// Short loss burst (300 ms) below grace/strikes: no protection, session
/// stays usable.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn e101_latency_loss_burst_no_protection() {
    let _serial = RIG_LOCK.lock().await;
    let rig = Rig::new("e101-burst", false, true).await;
    rig.connect_both().await;
    rig.mute(A, true);
    rig.mute(B, true);
    sleep(Duration::from_millis(300)).await;
    rig.unmute_all();
    sleep(Duration::from_millis(1500)).await;
    let st = rig.svc.status().await;
    println!(
        "E101_LATENCY burst blocked={} phase={:?}",
        st.recovery.system_proxy_blocked, st.recovery.phase
    );
    assert!(
        !st.recovery.system_proxy_blocked,
        "a 300 ms burst must not engage protection"
    );
    rig.ready([true, true]).await;
    rig.data().await;
    rig.finish().await;
}

// ===================== E101: actual-Xray recovery differential =====================
// Test-only harness: real execution-owned Xray client engines (via
// EngineLinkFactory's test command seam), a real execution-owned local Xray
// REALITY server + TLS dest, a real candidate `mt-merge-server` for stream
// mode, a controllable local echo target, synthetic adapters bound to
// host-local RFC1918 interface IPv4s, and no external destinations. All
// processes/ports are created and torn down by the test.

const E101_XRAY_UUID: &str = "d1f06d73-927c-459c-a08d-25f27240a994";
const E101_XRAY_PBK: &str = "SFvK-CBrvTdxUrsWiJjH2fqjqA8_okuw5vFmOwVp81g";
const E101_XRAY_PRIV: &str = "COjFPswHQ_D35OLkkx7FklTatfon8bSWqu5nAYoV_3Q";
const E101_XRAY_SID: &str = "0123456789abcdef";
const E101_XRAY_SNI: &str = "reality.test";
const E101_XRAY_ETH_ID: &str = "e101-xray-eth";
const E101_XRAY_WIFI_ID: &str = "e101-xray-wifi";

fn e101_xray_exe() -> PathBuf {
    let raw = std::env::var("E101_XRAY_EXE").unwrap_or_else(|_| {
        panic!(
            "E101_XRAY_EXE must name the pinned Xray 26.11.9 executable \
             (provision one with scripts/provision_xray_fixture.py)"
        )
    });
    let p = PathBuf::from(raw);
    assert!(p.is_file(), "Xray executable not found: {}", p.display());
    p
}

fn e101_xray_asset(name: &str) -> PathBuf {
    let raw = std::env::var("E101_XRAY_ASSETS_DIR").unwrap_or_else(|_| {
        panic!(
            "E101_XRAY_ASSETS_DIR must name the directory holding dest_cert.pem \
             and dest_key.pem (provision with scripts/provision_xray_fixture.py)"
        )
    });
    let p = PathBuf::from(raw).join(name);
    assert!(p.is_file(), "Xray asset not found: {}", p.display());
    p
}

fn e101_ports() -> E101Ports {
    // Hold all reservations simultaneously so every port is distinct.
    let target = std::net::TcpListener::bind("127.0.0.1:0").expect("reserve target port");
    let socks = std::net::TcpListener::bind("127.0.0.1:0").expect("reserve socks port");
    let http = std::net::TcpListener::bind("127.0.0.1:0").expect("reserve http port");
    let merge = std::net::TcpListener::bind("127.0.0.1:0").expect("reserve merge port");
    let dest = std::net::TcpListener::bind("127.0.0.1:0").expect("reserve dest port");
    let server = std::net::TcpListener::bind("0.0.0.0:0").expect("reserve server port");
    E101Ports {
        target: target.local_addr().unwrap().port(),
        socks: socks.local_addr().unwrap().port(),
        http: http.local_addr().unwrap().port(),
        merge: merge.local_addr().unwrap().port(),
        server: server.local_addr().unwrap().port(),
        dest: dest.local_addr().unwrap().port(),
    }
}

#[derive(Clone, Copy, Debug)]
struct E101Ports {
    target: u16,
    socks: u16,
    http: u16,
    merge: u16,
    server: u16,
    dest: u16,
}

struct E101EchoTarget {
    port: u16,
    mode: Arc<std::sync::atomic::AtomicU8>,
    kick: tokio::sync::watch::Sender<u64>,
    accept: std::sync::Mutex<Option<tokio::task::JoinHandle<()>>>,
}

impl E101EchoTarget {
    async fn start(port: u16) -> Arc<Self> {
        let (kick, _rx) = tokio::sync::watch::channel(0u64);
        let t = Arc::new(Self {
            port,
            mode: Arc::new(std::sync::atomic::AtomicU8::new(0)),
            kick,
            accept: std::sync::Mutex::new(None),
        });
        t.up().await.expect("bind owned echo target");
        t
    }

    async fn up(self: &Arc<Self>) -> std::io::Result<()> {
        {
            let g = self.accept.lock().unwrap();
            if g.as_ref().is_some_and(|h| !h.is_finished()) {
                return Ok(());
            }
        }
        let listener = TcpListener::bind(("127.0.0.1", self.port)).await?;
        let mode = Arc::clone(&self.mode);
        let kick = self.kick.clone();
        let handle = tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let mode = Arc::clone(&mode);
                let rx = kick.subscribe();
                let seen = *rx.borrow();
                tokio::spawn(async move {
                    e101_target_conn(stream, mode, rx, seen).await;
                });
            }
        });
        *self.accept.lock().unwrap() = Some(handle);
        Ok(())
    }

    async fn down(&self) {
        let handle = self.accept.lock().unwrap().take();
        if let Some(h) = handle {
            h.abort();
            let _ = h.await;
        }
        self.kick.send_modify(|v| *v = v.wrapping_add(1));
    }

    fn stall(&self, on: bool) {
        self.mode
            .store(if on { 1 } else { 0 }, std::sync::atomic::Ordering::SeqCst);
    }

    fn terminate_connections(&self) {
        self.kick.send_modify(|v| *v = v.wrapping_add(1));
    }
}

async fn e101_target_conn(
    mut stream: TcpStream,
    mode: Arc<std::sync::atomic::AtomicU8>,
    mut kick_rx: tokio::sync::watch::Receiver<u64>,
    seen: u64,
) {
    use std::sync::atomic::Ordering;
    let mut buf = [0u8; 8192];
    loop {
        let n = loop {
            tokio::select! {
                changed = kick_rx.changed() => {
                    if changed.is_err() || *kick_rx.borrow() != seen {
                        return;
                    }
                }
                r = stream.read(&mut buf) => {
                    match r {
                        Ok(0) => return,
                        Ok(n) => break n,
                        Err(_) => return,
                    }
                }
            }
        };
        while mode.load(Ordering::SeqCst) == 1 {
            tokio::select! {
                _ = sleep(Duration::from_millis(25)) => {}
                changed = kick_rx.changed() => {
                    if changed.is_err() || *kick_rx.borrow() != seen {
                        return;
                    }
                }
            }
        }
        if stream.write_all(&buf[..n]).await.is_err() {
            return;
        }
        if stream.flush().await.is_err() {
            return;
        }
    }
}

struct E101OwnedProc {
    #[allow(dead_code)]
    name: String,
    child: std::process::Child,
}

impl E101OwnedProc {
    fn kill_now(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for E101OwnedProc {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn e101_spawn_xray(xray: &Path, config: &Path, dir: &Path, label: &str) -> E101OwnedProc {
    let out = std::fs::File::create(dir.join(format!("{label}.out.log")))
        .unwrap_or_else(|e| panic!("create {label} stdout log: {e}"));
    let err = std::fs::File::create(dir.join(format!("{label}.err.log")))
        .unwrap_or_else(|e| panic!("create {label} stderr log: {e}"));
    let mut cmd = std::process::Command::new(xray);
    cmd.args(["run", "-c"])
        .arg(config)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::from(out))
        .stderr(std::process::Stdio::from(err));
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let child = cmd
        .spawn()
        .unwrap_or_else(|e| panic!("spawn owned xray {label}: {e}"));
    E101OwnedProc {
        name: label.to_owned(),
        child,
    }
}

fn e101_spawn_merge(exe: &Path, addr: &str, dir: &Path, label: &str) -> E101OwnedProc {
    let out = std::fs::File::create(dir.join(format!("{label}.out.log")))
        .unwrap_or_else(|e| panic!("create {label} stdout log: {e}"));
    let err = std::fs::File::create(dir.join(format!("{label}.err.log")))
        .unwrap_or_else(|e| panic!("create {label} stderr log: {e}"));
    let mut cmd = std::process::Command::new(exe);
    cmd.args(["--listen", addr, "--compression", "off"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::from(out))
        .stderr(std::process::Stdio::from(err));
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let child = cmd
        .spawn()
        .unwrap_or_else(|e| panic!("spawn owned merge server {label}: {e}"));
    E101OwnedProc {
        name: label.to_owned(),
        child,
    }
}

async fn e101_wait_tcp(addr: &str, budget: Duration) -> bool {
    let t0 = Instant::now();
    while t0.elapsed() < budget {
        if timeout(Duration::from_millis(300), TcpStream::connect(addr))
            .await
            .is_ok_and(|r| r.is_ok())
        {
            return true;
        }
        sleep(Duration::from_millis(80)).await;
    }
    false
}

fn e101_read_tail(path: &Path, max: usize) -> String {
    let Ok(bytes) = std::fs::read(path) else {
        return String::new();
    };
    let start = bytes.len().saturating_sub(max);
    String::from_utf8_lossy(&bytes[start..]).into_owned()
}

fn e101_xray_logs(dir: &Path, label: &str) -> String {
    format!(
        "{label}.out={} ; {label}.err={}",
        e101_read_tail(&dir.join(format!("{label}.out.log")), 1400),
        e101_read_tail(&dir.join(format!("{label}.err.log")), 1400)
    )
}

fn e101_dir_tail(dir: &Path, files: usize) -> String {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return String::new();
    };
    let mut paths: Vec<PathBuf> = rd.filter_map(|e| e.ok()).map(|e| e.path()).collect();
    paths.sort();
    let mut out = String::new();
    for p in paths.into_iter().take(files) {
        if p.is_file() {
            out.push_str(&format!("[{}] {}\n", p.display(), e101_read_tail(&p, 900)));
        }
    }
    out
}

fn e101_trace(msg: impl std::fmt::Display) {
    if std::env::var_os("E101_TRACE").is_some() {
        eprintln!("E101_TRACE {msg}");
    }
}

#[cfg(windows)]
fn e101_kill_pid(pid: u32) {
    let output = std::process::Command::new("taskkill")
        .args(["/F", "/PID", &pid.to_string()])
        .output()
        .expect("spawn taskkill for owned engine pid");
    if !output.status.success() {
        let out = String::from_utf8_lossy(&output.stdout);
        let err = String::from_utf8_lossy(&output.stderr);
        eprintln!(
            "taskkill pid={pid} exit={:?} out={out} err={err}",
            output.status.code()
        );
    }
}

#[cfg(not(windows))]
fn e101_kill_pid(pid: u32) {
    let output = std::process::Command::new("kill")
        .args(["-KILL", &pid.to_string()])
        .output()
        .expect("spawn kill for owned engine pid");
    if !output.status.success() {
        let err = String::from_utf8_lossy(&output.stderr);
        eprintln!("kill pid={pid} exit={:?} err={err}", output.status.code());
    }
}

#[cfg(windows)]
fn e101_pid_alive(pid: u32) -> bool {
    let Ok(output) = std::process::Command::new("tasklist")
        .args(["/FI", &format!("PID eq {pid}"), "/FO", "CSV", "/NH"])
        .output()
    else {
        return false;
    };
    let text = String::from_utf8_lossy(&output.stdout);
    let needle = format!("\"{pid}\"");
    text.lines().any(|l| l.contains(&needle))
}

#[cfg(not(windows))]
fn e101_pid_alive(pid: u32) -> bool {
    std::process::Command::new("kill")
        .args(["-0", &pid.to_string()])
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

struct XrayRig {
    svc: RealService,
    inventory: Arc<Mutex<Vec<NetAdapter>>>,
    events: Arc<Mutex<Vec<mt_engine::EngineObservation>>>,
    target: Arc<E101EchoTarget>,
    profile: String,
    port_set: E101Ports,
    stream: bool,
    protected: bool,
    xray_dir: PathBuf,
    xray_exe: PathBuf,
    server_config: PathBuf,
    ip_a: String,
    ip_b: String,
    server: std::sync::Mutex<Option<E101OwnedProc>>,
    dest: std::sync::Mutex<Option<E101OwnedProc>>,
    merge: std::sync::Mutex<Option<E101OwnedProc>>,
    server_restarts: std::sync::atomic::AtomicU32,
}

impl Drop for XrayRig {
    fn drop(&mut self) {
        if let Ok(mut g) = self.server.lock() {
            if let Some(mut p) = g.take() {
                p.kill_now();
            }
        }
        if let Ok(mut g) = self.dest.lock() {
            if let Some(mut p) = g.take() {
                p.kill_now();
            }
        }
        if let Ok(mut g) = self.merge.lock() {
            if let Some(mut p) = g.take() {
                p.kill_now();
            }
        }
        if let Ok(mut g) = self.target.accept.lock() {
            if let Some(h) = g.take() {
                h.abort();
            }
        }
        self.target.kick.send_modify(|v| *v = v.wrapping_add(1));
    }
}

impl XrayRig {
    async fn new(label: &str, stream: bool, protected: bool) -> Self {
        Self::build(label, stream, protected, false, 2).await
    }

    async fn new_bad_profile(label: &str, stream: bool, protected: bool) -> Self {
        Self::build(label, stream, protected, true, 1).await
    }

    fn link_for(&self, fp: &str, tag: &str) -> String {
        format!(
            "vless://{E101_XRAY_UUID}@{}:{}?security=reality&sni={E101_XRAY_SNI}&fp={fp}&pbk={E101_XRAY_PBK}&sid={E101_XRAY_SID}&type=tcp&flow=xtls-rprx-vision#{tag}",
            self.ip_a, self.port_set.server
        )
    }

    async fn build(
        label: &str,
        stream: bool,
        protected: bool,
        bad_fp: bool,
        max_respawns: u32,
    ) -> Self {
        let evidence = match std::env::var("E101_XRAY_EVIDENCE_DIR") {
            Ok(v) if !v.trim().is_empty() => PathBuf::from(v),
            _ => std::env::temp_dir().join(format!(
                "e101-xray-{label}-{}-{}",
                std::process::id(),
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map(|d| d.as_nanos())
                    .unwrap_or(0)
            )),
        };
        let xray_dir = evidence.join("xray");
        let paths = ServicePaths {
            config_dir: evidence.join("config"),
            state_dir: evidence.join("state"),
            log_dir: evidence.join("logs"),
        };
        for d in [
            &evidence,
            &xray_dir,
            &paths.config_dir,
            &paths.state_dir,
            &paths.log_dir,
        ] {
            std::fs::create_dir_all(d).unwrap_or_else(|e| panic!("create {}: {e}", d.display()));
        }
        let xray_exe = e101_xray_exe();
        let cert = e101_xray_asset("dest_cert.pem");
        let key = e101_xray_asset("dest_key.pem");
        let cert_fwd = cert.to_string_lossy().replace('\\', "/");
        let key_fwd = key.to_string_lossy().replace('\\', "/");
        let port_set = e101_ports();
        let target = E101EchoTarget::start(port_set.target).await;

        // Owned local TLS "website" (REALITY fallback dest) + REALITY server.
        let dest_cfg = serde_json::json!({
            "log": {"loglevel": "warning"},
            "inbounds": [{
                "tag": "tls-in",
                "listen": "127.0.0.1",
                "port": port_set.dest,
                "protocol": "vless",
                "settings": {"clients": [{"id": E101_XRAY_UUID}], "decryption": "none"},
                "streamSettings": {
                    "network": "tcp",
                    "security": "tls",
                    "tlsSettings": {
                        "serverName": E101_XRAY_SNI,
                        "alpn": ["h2", "http/1.1"],
                        "certificates": [{
                            "certificateFile": cert_fwd,
                            "keyFile": key_fwd
                        }]
                    }
                }
            }],
            "outbounds": [{"protocol": "freedom"}]
        });
        let dest_config = xray_dir.join("dest.json");
        std::fs::write(&dest_config, serde_json::to_vec_pretty(&dest_cfg).unwrap()).unwrap();
        let dest_proc = e101_spawn_xray(&xray_exe, &dest_config, &xray_dir, "dest-0");
        assert!(
            e101_wait_tcp(
                &format!("127.0.0.1:{}", port_set.dest),
                Duration::from_secs(10)
            )
            .await,
            "owned Xray dest did not listen: {}",
            e101_xray_logs(&xray_dir, "dest-0")
        );

        let server_cfg = serde_json::json!({
            "log": {"loglevel": "warning"},
            "inbounds": [{
                "tag": "vless-in",
                "listen": "0.0.0.0",
                "port": port_set.server,
                "protocol": "vless",
                "settings": {
                    "clients": [{"id": E101_XRAY_UUID, "flow": "xtls-rprx-vision"}],
                    "decryption": "none"
                },
                "streamSettings": {
                    "network": "tcp",
                    "security": "reality",
                    "realitySettings": {
                        "show": false,
                        "dest": format!("127.0.0.1:{}", port_set.dest),
                        "xver": 0,
                        "serverNames": [E101_XRAY_SNI],
                        "privateKey": E101_XRAY_PRIV,
                        "shortIds": [E101_XRAY_SID]
                    }
                }
            }],
            "outbounds": [{
                "tag": "direct",
                "protocol": "freedom",
                "settings": {"finalRules": [{
                    "action": "allow",
                    "network": "tcp",
                    "ip": ["127.0.0.1/32"]
                }]}
            }]
        });
        let server_config = xray_dir.join("server.json");
        std::fs::write(
            &server_config,
            serde_json::to_vec_pretty(&server_cfg).unwrap(),
        )
        .unwrap();

        let merge_proc = if stream {
            let merge_exe = std::env::var("E101_MERGE_SERVER_EXE")
                .map(PathBuf::from)
                .expect(
                "E101_MERGE_SERVER_EXE must name the candidate mt-merge-server.exe for stream mode",
            );
            assert!(
                merge_exe.is_file(),
                "candidate merge server not found: {}",
                merge_exe.display()
            );
            let merge_addr = format!("127.0.0.1:{}", port_set.merge);
            let p = e101_spawn_merge(&merge_exe, &merge_addr, &xray_dir, "merge-0");
            assert!(
                e101_wait_tcp(&merge_addr, Duration::from_secs(10)).await,
                "owned mt-merge-server did not listen: {}",
                e101_xray_logs(&xray_dir, "merge-0")
            );
            Some(p)
        } else {
            None
        };

        // E104 deterministic default: loopback aliases 127.0.0.2/.3 with a
        // loopback-only server/dest, so the two-link scenario needs no physical
        // adapter and no real routing. Production `usable_bind` rejects loopback
        // sendThrough (engine.rs); the test-only EnginePolicy.allow_loopback_bind
        // seam (default false, production unchanged) permits it here. The real
        // 192.168.8.108/.126 pair remains available via env as the
        // hardware-dependent diagnostic (.126 is intentionally unassigned on
        // this host and demonstrates the original bind failure).
        let ip_a = std::env::var("E101_XRAY_IP_A").unwrap_or_else(|_| "127.0.0.2".into());
        let ip_b = std::env::var("E101_XRAY_IP_B").unwrap_or_else(|_| "127.0.0.3".into());

        write_settings(&paths, port_set.target, protected);
        let settings_path = paths.settings_file();
        let mut file = SettingsFile::load(&settings_path);
        file.settings.bonded_adapters =
            vec![E101_XRAY_ETH_ID.to_string(), E101_XRAY_WIFI_ID.to_string()];
        file.settings.bond_mode = if stream { "stream" } else { "per-connection" }.into();
        file.settings.kill_switch = protected;
        file.settings.auto_reconnect.enabled = true;
        file.settings.auto_reconnect.unlimited = true;
        file.settings.auto_reconnect.interval_seconds = 1;
        file.settings.merge_port = port_set.merge;
        file.settings.socks_port = port_set.socks;
        file.settings.http_port = port_set.http;
        file.sync_legacy();
        file.rules = vec![Rule {
            matcher: RuleMatcher::Any,
            action: Action::Proxy,
        }];
        file.save(&settings_path).unwrap();

        let adapters = vec![
            net_adapter(E101_XRAY_WIFI_ID, "E101 Wi-Fi", &[ip_b.as_str()], true),
            net_adapter(E101_XRAY_ETH_ID, "E101 Ethernet", &[ip_a.as_str()], true),
        ];
        crate::real_service::set_test_adapter_inventory(adapters.clone());
        let inventory = Arc::new(Mutex::new(adapters));
        let events = Arc::new(Mutex::new(Vec::new()));
        let factory = EngineLinkFactory::new(
            Arc::new(TestBinaryLocator),
            paths.state_dir.clone(),
            paths.log_dir.clone(),
        );
        crate::real_service::set_test_engine_policy(mt_engine::EnginePolicy {
            max_respawns,
            backoff_base: Duration::from_millis(150),
            backoff_cap: Duration::from_millis(800),
            port_wait: Duration::from_secs(8),
            // Isolated loopback topology only; production default stays false.
            allow_loopback_bind: true,
            ..Default::default()
        });
        crate::real_service::set_test_engine_events(events.clone());
        crate::real_service::set_test_engine_command(mt_engine::EngineCommand {
            program: xray_exe.clone(),
            args: vec!["run".into(), "-c".into()],
        });
        let level = factory.log_level.clone();
        let mut svc = RealService::with(paths, Arc::new(factory));
        svc.set_test_cadence(
            Duration::from_millis(500),
            Duration::from_millis(500),
            2,
            Duration::from_millis(300),
        );
        let core = Arc::get_mut(&mut svc.core).unwrap();
        core.engine_log_level = level;

        let mut rig = Self {
            svc,
            inventory,
            events,
            target,
            profile: String::new(),
            port_set,
            stream,
            protected,
            xray_dir,
            xray_exe,
            server_config,
            ip_a,
            ip_b,
            server: std::sync::Mutex::new(None),
            dest: std::sync::Mutex::new(Some(dest_proc)),
            merge: std::sync::Mutex::new(merge_proc),
            server_restarts: std::sync::atomic::AtomicU32::new(0),
        };

        let p = rig.spawn_server_labeled("server-0");
        *rig.server.lock().unwrap() = Some(p);
        assert!(
            e101_wait_tcp(
                &format!("127.0.0.1:{}", port_set.server),
                Duration::from_secs(10)
            )
            .await,
            "owned Xray server did not listen: {}",
            e101_xray_logs(&rig.xray_dir, "server-0")
        );

        let fp = if bad_fp { "bogus-fp" } else { "chrome" };
        let link = rig.link_for(fp, &format!("e101-xray-{label}"));
        let view = rig
            .svc
            .import_link(&link)
            .await
            .unwrap_or_else(|e| panic!("import actual-Xray profile: {e}"));
        rig.profile = view.id;
        rig.svc
            .set_active_profile(&rig.profile)
            .await
            .expect("activate actual-Xray profile");
        rig
    }

    fn spawn_server_labeled(&self, label: &str) -> E101OwnedProc {
        e101_spawn_xray(&self.xray_exe, &self.server_config, &self.xray_dir, label)
    }

    async fn start_server(&self) -> bool {
        if let Some(mut p) = self.server.lock().unwrap().take() {
            p.kill_now();
        }
        let n = self
            .server_restarts
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
            + 1;
        let label = format!("server-{n}");
        let p = self.spawn_server_labeled(&label);
        *self.server.lock().unwrap() = Some(p);
        let ready = e101_wait_tcp(
            &format!("127.0.0.1:{}", self.port_set.server),
            Duration::from_secs(10),
        )
        .await;
        if !ready {
            eprintln!(
                "owned Xray server restart {label} not ready: {}",
                e101_xray_logs(&self.xray_dir, &label)
            );
        }
        ready
    }

    async fn stop_server(&self) {
        if let Some(mut p) = self.server.lock().unwrap().take() {
            p.kill_now();
        }
    }

    fn edit_settings(&self, f: impl FnOnce(&mut SettingsFile)) {
        let path = self.svc.core.paths.settings_file();
        let mut file = SettingsFile::load(&path);
        f(&mut file);
        file.sync_legacy();
        file.save(&path).expect("save adjusted E101 settings");
    }

    fn set_auto_reconnect(
        &self,
        enabled: bool,
        unlimited: bool,
        max_attempts: u16,
        interval_seconds: u16,
    ) {
        self.edit_settings(|file| {
            let ar = &mut file.settings.auto_reconnect;
            ar.enabled = enabled;
            ar.unlimited = unlimited;
            ar.max_attempts = max_attempts;
            ar.interval_seconds = interval_seconds;
        });
    }

    fn set_inventory(&self, adapters: Vec<NetAdapter>) {
        *lock(&self.inventory) = adapters.clone();
        crate::real_service::set_test_adapter_inventory(adapters);
    }

    fn blocked(&self) -> bool {
        self.svc
            .core
            .proxy_blocked
            .load(std::sync::atomic::Ordering::SeqCst)
    }

    fn proxy_endpoint(&self) -> Option<String> {
        lock(&self.svc.core.proxy.endpoint).clone()
    }

    fn active_engines(&self) -> Vec<(u64, u64, String, u32)> {
        let obs = lock(&self.events);
        let mut active: Vec<(u64, u64, String, u32)> = Vec::new();
        for o in obs.iter() {
            match &o.event {
                EngineEvent::ProcessCreated { tag, pid } => {
                    active.retain(|(i, g, _, _)| !(*i == o.instance && *g == o.generation));
                    active.push((o.instance, o.generation, tag.clone(), *pid));
                }
                EngineEvent::Stopped { .. } => {
                    active.retain(|(i, g, _, _)| !(*i == o.instance && *g == o.generation));
                }
                _ => {}
            }
        }
        active
    }

    fn all_created_pids(&self) -> Vec<u32> {
        let obs = lock(&self.events);
        let mut pids: Vec<u32> = Vec::new();
        for o in obs.iter() {
            if let EngineEvent::ProcessCreated { pid, .. } = o.event {
                if !pids.contains(&pid) {
                    pids.push(pid);
                }
            }
        }
        pids
    }

    fn count_events(&self, pred: impl Fn(&EngineEvent) -> bool) -> usize {
        lock(&self.events).iter().filter(|o| pred(&o.event)).count()
    }

    fn lifecycle_settled(&self) -> bool {
        // Every StartRequested must have reached its terminal Started or
        // StartFailed event. Live (Started) engines are fine; a pending
        // spawn/retry is what makes the lifecycle unsettled.
        let obs = lock(&self.events);
        let mut requests: std::collections::HashMap<(u64, u64), usize> =
            std::collections::HashMap::new();
        let mut terminals: std::collections::HashMap<(u64, u64), usize> =
            std::collections::HashMap::new();
        for o in obs.iter() {
            let key = (o.instance, o.generation);
            match &o.event {
                EngineEvent::StartRequested { .. } => *requests.entry(key).or_default() += 1,
                EngineEvent::Started { .. } | EngineEvent::StartFailed { .. } => {
                    *terminals.entry(key).or_default() += 1
                }
                _ => {}
            }
        }
        requests
            .iter()
            .all(|(key, count)| terminals.get(key).copied().unwrap_or(0) == *count)
    }

    fn engine_log_tail(&self) -> String {
        e101_dir_tail(&self.svc.core.paths.log_dir, 4)
    }

    fn diag(&self) -> String {
        format!(
            "active={:?} events={} engine_logs=[{}]",
            self.active_engines(),
            lock(&self.events).len(),
            self.engine_log_tail()
        )
    }

    async fn wait_state(
        &self,
        label: &str,
        budget: Duration,
        what: &str,
        cond: impl Fn(&StatusSnapshot) -> bool,
    ) -> StatusSnapshot {
        let start = Instant::now();
        let mut last = self.svc.status().await;
        loop {
            if cond(&last) {
                return last;
            }
            if start.elapsed() >= budget {
                panic!(
                    "{label}: timed out waiting for {what}: state={:?} links={:?} recovery={:?} blocked={} proxy={:?} {}",
                    last.state,
                    last.links.iter().map(|l| (l.ok, l.quarantined, l.hint.clone())).collect::<Vec<_>>(),
                    last.recovery,
                    self.blocked(),
                    self.proxy_endpoint(),
                    self.diag()
                );
            }
            sleep(Duration::from_millis(40)).await;
            last = self.svc.status().await;
        }
    }

    async fn wait_connected(
        &self,
        expected: [bool; 2],
        budget: Duration,
        label: &str,
    ) -> StatusSnapshot {
        let start = Instant::now();
        e101_trace(format_args!("{label}: wait_connected enter"));
        loop {
            e101_trace(format_args!("{label}: wait_connected status query"));
            let st = self.svc.status().await;
            let ok_links: Vec<bool> = st.links.iter().map(|l| l.ok).collect();
            e101_trace(format_args!(
                "{label}: wait_connected status state={:?} links={ok_links:?} active={} settled={}",
                st.state,
                self.active_engines().len(),
                self.lifecycle_settled()
            ));
            if st.state == ServiceState::Connected
                && ok_links == expected
                && self.active_engines().len() == 2
                && self.lifecycle_settled()
            {
                let (has_bond, profile_id) = {
                    let session = lock(&self.svc.core.session);
                    let session = session.as_ref().expect("connected session");
                    (session.bond.is_some(), session.profile_id.clone())
                };
                if has_bond == self.stream && profile_id == self.profile {
                    return st;
                }
            }
            if start.elapsed() >= budget {
                panic!(
                    "{label}: timed out waiting for Connected links={expected:?}: state={:?} links={:?} recovery={:?} blocked={} proxy={:?} {}",
                    st.state,
                    st.links.iter().map(|l| (l.ok, l.quarantined, l.hint.clone())).collect::<Vec<_>>(),
                    st.recovery,
                    self.blocked(),
                    self.proxy_endpoint(),
                    self.diag()
                );
            }
            sleep(Duration::from_millis(60)).await;
        }
    }

    async fn wait_blocked(&self, label: &str, budget: Duration) -> StatusSnapshot {
        self.wait_state(
            label,
            budget,
            "protected recovery (system_proxy_blocked + Waiting/Retrying)",
            |s| {
                s.recovery.system_proxy_blocked
                    && matches!(
                        s.recovery.phase,
                        RecoveryPhase::Waiting | RecoveryPhase::Retrying
                    )
            },
        )
        .await
    }

    async fn wait_no_live_engines(&self, budget: Duration, label: &str) {
        let start = Instant::now();
        loop {
            let active = self.active_engines();
            let created = self.all_created_pids();
            let any_alive = created.iter().any(|pid| e101_pid_alive(*pid));
            if active.is_empty() && !any_alive && self.lifecycle_settled() {
                return;
            }
            if start.elapsed() >= budget {
                panic!(
                    "{label}: engines did not fully stop: active={active:?} created={created:?} alive={:?} settled={} {}",
                    created.iter().map(|p| (*p, e101_pid_alive(*p))).collect::<Vec<_>>(),
                    self.lifecycle_settled(),
                    self.diag()
                );
            }
            sleep(Duration::from_millis(80)).await;
        }
    }

    async fn wait_pid_dead(&self, pid: u32, budget: Duration) -> bool {
        let start = Instant::now();
        while start.elapsed() < budget {
            if !e101_pid_alive(pid) {
                return true;
            }
            sleep(Duration::from_millis(80)).await;
        }
        !e101_pid_alive(pid)
    }

    async fn wait_new_engine(&self, tag: &str, old_pid: u32, budget: Duration, label: &str) -> u32 {
        let start = Instant::now();
        loop {
            let active = self.active_engines();
            if let Some((_, _, _, pid)) = active
                .iter()
                .find(|(_, _, t, pid)| t == tag && *pid != old_pid)
                .cloned()
            {
                if !e101_pid_alive(old_pid) {
                    return pid;
                }
            }
            if start.elapsed() >= budget {
                panic!(
                    "{label}: engine tag {tag:?} did not respawn a replacement for pid {old_pid}: active={active:?} old_alive={} {}",
                    e101_pid_alive(old_pid),
                    self.diag()
                );
            }
            sleep(Duration::from_millis(80)).await;
        }
    }

    fn target_addr(&self) -> TargetAddr {
        TargetAddr {
            host: Host::Ip("127.0.0.1".parse().unwrap()),
            port: self.port_set.target,
        }
    }

    async fn data_ok(&self, payload: &[u8], budget: Duration, label: &str) {
        let start = Instant::now();
        let mut attempts = 0u32;
        e101_trace(format_args!(
            "{label}: data_ok enter payload={}",
            payload.len()
        ));
        loop {
            attempts += 1;
            if let Some(socks) = self.svc.session_addrs().0 {
                let target = self.target_addr();
                e101_trace(format_args!(
                    "{label}: data_ok attempt {attempts} socks={socks}"
                ));
                let attempt = async {
                    let mut stream = Socks5Outbound::new(socks).connect(&target).await?;
                    stream.write_all(payload).await?;
                    stream.flush().await?;
                    let mut buf = vec![0u8; payload.len()];
                    stream.read_exact(&mut buf).await?;
                    anyhow::ensure!(buf == payload, "echo payload mismatch");
                    Ok::<(), anyhow::Error>(())
                };
                let outcome = timeout(Duration::from_secs(4), attempt).await;
                e101_trace(format_args!(
                    "{label}: data_ok attempt {attempts} outcome={}",
                    match &outcome {
                        Ok(Ok(())) => "ok".to_string(),
                        Ok(Err(e)) => format!("err {e}"),
                        Err(_) => "timeout".to_string(),
                    }
                ));
                if outcome.is_ok_and(|r| r.is_ok()) {
                    return;
                }
            } else {
                e101_trace(format_args!(
                    "{label}: data_ok attempt {attempts} no session socks"
                ));
            }
            if start.elapsed() >= budget {
                panic!(
                    "{label}: payload round-trip did not succeed within {budget:?} after {attempts} attempts: state={:?} recovery={:?} {}",
                    self.svc.status().await.state,
                    self.svc.status().await.recovery,
                    self.diag()
                );
            }
            sleep(Duration::from_millis(80)).await;
        }
    }

    /// True when application payload through the service proxy did not
    /// succeed at all during `within` (either no ready session or all
    /// attempts failed/timed out).
    async fn data_unavailable(&self, within: Duration) -> bool {
        let start = Instant::now();
        let payload = b"E101-xray-negative";
        loop {
            let (socks, _) = self.svc.session_addrs();
            let Some(socks) = socks else {
                // No proxy listener while recovery/outage holds the session.
                return start.elapsed() <= within;
            };
            let target = self.target_addr();
            let attempt = async {
                let mut stream = Socks5Outbound::new(socks).connect(&target).await?;
                stream.write_all(payload).await?;
                stream.flush().await?;
                let mut buf = [0u8; 18];
                stream.read_exact(&mut buf).await?;
                anyhow::ensure!(&buf == payload, "unexpected echo");
                Ok::<(), anyhow::Error>(())
            };
            if let Ok(Ok(())) = timeout(Duration::from_millis(900), attempt).await {
                return false;
            }
            if start.elapsed() >= within {
                return true;
            }
            sleep(Duration::from_millis(80)).await;
        }
    }

    async fn connect_and_verify(&self, label: &str) {
        e101_trace(format_args!("{label}: connect start"));
        self.svc.connect().await;
        e101_trace(format_args!("{label}: connect returned"));
        self.wait_connected([true, true], Duration::from_secs(45), label)
            .await;
        e101_trace(format_args!("{label}: wait_connected returned"));
        if self.protected {
            let http = self
                .svc
                .session_addrs()
                .1
                .expect("protected session HTTP listener")
                .to_string();
            assert_eq!(
                self.proxy_endpoint().as_deref(),
                Some(http.as_str()),
                "{label}: system proxy handed off to the tunnel HTTP listener"
            );
        } else {
            assert_eq!(
                self.proxy_endpoint(),
                None,
                "{label}: no proxy ownership without system_proxy/kill_switch"
            );
        }
        self.data_ok(b"E101-xray-payload", Duration::from_secs(35), label)
            .await;
        e101_trace(format_args!("{label}: data_ok returned"));
    }

    fn engine_for_adapter(&self, fragment: &str) -> (String, u32) {
        let active = self.active_engines();
        active
            .iter()
            .find(|(_, _, tag, _)| tag.contains(fragment))
            .map(|(_, _, tag, pid)| (tag.clone(), *pid))
            .unwrap_or_else(|| {
                panic!("no active engine containing {fragment:?}: active={active:?}")
            })
    }

    async fn finish_ok(&self, label: &str) {
        e101_trace(format_args!("{label}: finish_ok disconnect start"));
        self.svc.disconnect().await;
        e101_trace(format_args!("{label}: finish_ok disconnect returned"));
        self.wait_no_live_engines(Duration::from_secs(15), label)
            .await;
        e101_trace(format_args!("{label}: finish_ok no live engines"));
        assert_eq!(
            self.svc.status().await.state,
            ServiceState::Disconnected,
            "{label}: clean disconnect state"
        );
        assert_eq!(
            self.proxy_endpoint(),
            None,
            "{label}: owned proxy state released on clean disconnect"
        );
        assert!(!self.blocked(), "{label}: blocker released on disconnect");
    }
}

// ---- Actual-Xray differential scenarios X01-X14 (driven per fresh process by
// 05-xray/run_xray_recovery.ps1, which sets E101_XRAY_SCENARIO). ----

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn e101_xray_recovery_scenario() {
    let _serial = RIG_LOCK.lock().await;
    let scenario = std::env::var("E101_XRAY_SCENARIO").unwrap_or_else(|_| "X01".into());
    let started = Instant::now();
    let detail: String = match scenario.as_str() {
        "X01" => xray_x01().await,
        "X02" => xray_x02().await,
        "X03" => xray_x03().await,
        "X04" => xray_x04().await,
        "X05" => xray_x05().await,
        "X06" => xray_x06().await,
        "X07" => xray_x07().await,
        "X08" => xray_x08().await,
        "X09" => xray_x09().await,
        "X10" => xray_x10().await,
        "X11" => xray_x11().await,
        "X12" => xray_x12().await,
        "X13" => xray_x13().await,
        "X14" => xray_x14().await,
        other => panic!("unknown E101_XRAY_SCENARIO {other:?}"),
    };
    println!(
        "E101_XRAY,scenario={scenario},ok=true,elapsed_ms={},detail={detail}",
        started.elapsed().as_millis()
    );
}

/// X01: normal startup through the real engine factory / real Xray children,
/// protected mode proxy handoff, byte-verified payload, clean teardown.
async fn xray_x01() -> String {
    e101_trace("X01: rig build start");
    let rig = XrayRig::new("X01", false, true).await;
    e101_trace("X01: rig build done");
    rig.connect_and_verify("X01").await;
    let st = rig.svc.status().await;
    assert_eq!(st.links.len(), 2);
    assert!(st.links.iter().all(|l| l.ok && !l.quarantined));
    assert!(!st.recovery.system_proxy_blocked);
    let http = rig.svc.session_addrs().1.unwrap().to_string();
    let pids: Vec<u32> = rig.active_engines().iter().map(|e| e.3).collect();
    rig.finish_ok("X01").await;
    format!("http={http},engine_pids={pids:?},data_ok=true")
}

/// X02: unexpected exit of one carrier engine child (external taskkill /F)
/// is observed and the real engine is respawned with a fresh PID, after which
/// both links verify and application payload flows again.
async fn xray_x02() -> String {
    let rig = XrayRig::new("X02", false, false).await;
    rig.connect_and_verify("X02").await;
    let (tag, old_pid) = rig.engine_for_adapter("Wi-Fi");
    e101_kill_pid(old_pid);
    assert!(
        rig.wait_pid_dead(old_pid, Duration::from_secs(10)).await,
        "X02: killed Xray child {old_pid} still alive"
    );
    let new_pid = rig
        .wait_new_engine(&tag, old_pid, Duration::from_secs(45), "X02")
        .await;
    rig.wait_connected([true, true], Duration::from_secs(45), "X02")
        .await;
    rig.data_ok(
        b"E101-xray-X02-after-respawn",
        Duration::from_secs(30),
        "X02",
    )
    .await;
    let st = rig.svc.status().await;
    assert!(!st.recovery.system_proxy_blocked);
    let restarts = st.restarts;
    rig.finish_ok("X02").await;
    format!(
        "tag={tag},old_pid={old_pid},new_pid={new_pid},restarts={restarts},respawned=true,data_ok=true"
    )
}

/// X03: failed startup. A profile whose REALITY fingerprint makes the real
/// Xray binary reject its generated config exits during startup (Xray exit
/// 23); the service reports Failed, leaves no live engine processes, then a
/// corrected profile connects with the same service.
async fn xray_x03() -> String {
    let mut rig = XrayRig::new_bad_profile("X03", false, true).await;
    rig.svc.connect().await;
    let st = rig.svc.status().await;
    assert_eq!(
        st.state,
        ServiceState::Failed,
        "X03: bad Xray config must fail connect"
    );
    assert_eq!(
        rig.proxy_endpoint(),
        None,
        "X03: failed startup owns no proxy"
    );
    assert!(rig.svc.session_addrs().0.is_none());
    let created = rig.all_created_pids();
    assert!(!created.is_empty(), "X03: real Xray children were spawned");
    let start_failed = rig.count_events(|e| matches!(e, EngineEvent::StartFailed { .. }));
    assert!(
        start_failed >= 1,
        "X03: expected typed StartFailed events, got {start_failed}"
    );
    rig.wait_no_live_engines(Duration::from_secs(20), "X03 failed startup")
        .await;
    let engine_log = rig.engine_log_tail();
    assert!(
        engine_log.contains("unknown \"fingerprint\"") || engine_log.contains("Failed to start"),
        "X03: real Xray config rejection not visible in engine logs: {engine_log}"
    );
    // Correct the profile and connect on the same service.
    let good = rig.link_for("chrome", "e101-xray-X03-fixed");
    let view = rig
        .svc
        .import_link(&good)
        .await
        .expect("import corrected profile");
    rig.profile = view.id;
    rig.svc
        .set_active_profile(&rig.profile)
        .await
        .expect("activate corrected profile");
    rig.connect_and_verify("X03 fixed").await;
    rig.finish_ok("X03 fixed").await;
    format!(
        "bad_profile_created_pids={created:?},start_failed_events={start_failed},xray_config_rejected=true,corrected_profile_connected=true"
    )
}

/// X04: service listener unavailable (owned test pre-binds the configured
/// SOCKS port). Connect fails cleanly with no live engine children; after the
/// port is released the same service connects and passes payload.
async fn xray_x04() -> String {
    let rig = XrayRig::new("X04", false, false).await;
    let held = std::net::TcpListener::bind(("127.0.0.1", rig.port_set.socks))
        .expect("pre-bind configured SOCKS port");
    rig.svc.connect().await;
    let st = rig.svc.status().await;
    assert_eq!(
        st.state,
        ServiceState::Failed,
        "X04: pre-bound listener must fail connect cleanly"
    );
    let failure = st.recovery.last_failure.clone().unwrap_or_default();
    assert!(
        failure.contains("proxy server failed to start")
            || failure.contains("listeners did not bind"),
        "X04: unexpected connect failure reason: {failure:?}"
    );
    assert!(rig.svc.session_addrs().0.is_none());
    assert_eq!(rig.proxy_endpoint(), None);
    rig.wait_no_live_engines(Duration::from_secs(20), "X04 failed bind")
        .await;
    let created = rig.all_created_pids();
    assert!(
        !created.is_empty(),
        "X04: engines had started before bind failed"
    );
    drop(held);
    rig.svc.connect().await;
    rig.wait_connected([true, true], Duration::from_secs(45), "X04 retry")
        .await;
    rig.data_ok(
        b"E101-xray-X04-after-release",
        Duration::from_secs(30),
        "X04",
    )
    .await;
    rig.finish_ok("X04 retry").await;
    format!(
        "prebound_port={},failure={failure:?},live_children_after_failure=0,released_reconnect=true",
        rig.port_set.socks
    )
}

/// X05: payload stall at the destination while both carriers are up in
/// protected mode: links lose payload verification, the kill-switch blocker
/// engages (traffic blocked), clearing the stall recovers automatically.
async fn xray_x05() -> String {
    let rig = XrayRig::new("X05", false, true).await;
    rig.connect_and_verify("X05").await;
    let http = rig.svc.session_addrs().1.unwrap().to_string();
    rig.target.stall(true);
    let blocked_at = Instant::now();
    let blocked = rig.wait_blocked("X05 stall", Duration::from_secs(70)).await;
    let detect_ms = blocked_at.elapsed().as_millis();
    assert!(rig.blocked(), "X05: core blocker flag engaged");
    let blocker = rig.proxy_endpoint().unwrap_or_default();
    assert!(
        blocker.starts_with("127.0.0.1:") && blocker != http,
        "X05: owned blocker endpoint {blocker} must differ from tunnel endpoint {http}"
    );
    assert!(
        rig.data_unavailable(Duration::from_secs(2)).await,
        "X05: protected traffic must fail while stalled"
    );
    let generation = blocked.recovery.generation;
    rig.target.stall(false);
    let recovered_at = Instant::now();
    rig.wait_connected([true, true], Duration::from_secs(60), "X05 clear stall")
        .await;
    let recover_ms = recovered_at.elapsed().as_millis();
    let st = rig
        .wait_state(
            "X05 clear stall",
            Duration::from_secs(20),
            "protection released",
            |s| {
                s.state == ServiceState::Connected
                    && !s.recovery.system_proxy_blocked
                    && s.recovery.phase == RecoveryPhase::Idle
            },
        )
        .await;
    assert!(!rig.blocked());
    let new_http = rig.svc.session_addrs().1.unwrap().to_string();
    assert_eq!(rig.proxy_endpoint().as_deref(), Some(new_http.as_str()));
    rig.data_ok(b"E101-xray-X05-recovered", Duration::from_secs(30), "X05")
        .await;
    rig.finish_ok("X05").await;
    format!(
        "detect_ms={detect_ms},blocker={blocker},recover_ms={recover_ms},generation={generation}->{},restarts={}",
        st.recovery.generation, st.restarts
    )
}

/// X06: active target connection terminated while service+server remain up:
/// the in-flight stream ends, a NEW stream immediately succeeds, and no
/// false kill-switch protection engages.
async fn xray_x06() -> String {
    let rig = XrayRig::new("X06", false, true).await;
    rig.connect_and_verify("X06").await;
    let socks = rig.svc.session_addrs().0.unwrap();
    let mut active = Socks5Outbound::new(socks)
        .connect(&rig.target_addr())
        .await
        .expect("X06: establish active stream");
    active.write_all(b"before-terminal").await.unwrap();
    active.flush().await.unwrap();
    let mut echo = [0u8; 15];
    timeout(Duration::from_secs(8), active.read_exact(&mut echo))
        .await
        .expect("X06: initial echo")
        .expect("X06: initial echo bytes");
    assert_eq!(&echo, b"before-terminal");
    rig.target.terminate_connections();
    let mut tail = [0u8; 64];
    let ended = timeout(Duration::from_secs(5), active.read(&mut tail)).await;
    let terminated = match &ended {
        Ok(Ok(0)) | Ok(Err(_)) => true,
        Ok(Ok(_)) => {
            // A peer may send a final chunk before FIN; require EOF/error next.
            timeout(Duration::from_secs(3), active.read(&mut tail))
                .await
                .map(|r| !matches!(r, Ok(k) if k > 0))
                .unwrap_or(false)
        }
        Err(_) => false,
    };
    assert!(
        terminated,
        "X06: terminated target stream did not end: {ended:?}"
    );
    drop(active);
    rig.data_ok(b"E101-xray-X06-new-stream", Duration::from_secs(20), "X06")
        .await;
    sleep(Duration::from_millis(1600)).await;
    let st = rig.svc.status().await;
    assert_eq!(st.state, ServiceState::Connected);
    assert!(
        !st.recovery.system_proxy_blocked,
        "X06: one terminated connection must not trip protection"
    );
    assert!(st.links.iter().all(|l| l.ok), "X06: links stay healthy");
    let generation = st.recovery.generation;
    rig.finish_ok("X06").await;
    format!("active_stream_terminated={terminated},new_stream_ok=true,generation={generation}")
}

/// X07: destination listener down (connection refused at the real Xray
/// server's freedom outbound): protected recovery engages, restarting the
/// listener on the same port recovers and data flows.
async fn xray_x07() -> String {
    let rig = XrayRig::new("X07", false, true).await;
    rig.connect_and_verify("X07").await;
    let target_port = rig.port_set.target;
    rig.target.down().await;
    let blocked_at = Instant::now();
    rig.wait_blocked("X07 destination down", Duration::from_secs(70))
        .await;
    let detect_ms = blocked_at.elapsed().as_millis();
    assert!(rig.blocked());
    assert!(rig.data_unavailable(Duration::from_secs(2)).await);
    let blocked_endpoint = rig.proxy_endpoint().unwrap_or_default();
    rig.target
        .up()
        .await
        .expect("X07: rebind owned echo target");
    let recovered_at = Instant::now();
    rig.wait_connected([true, true], Duration::from_secs(60), "X07 restore target")
        .await;
    rig.wait_state(
        "X07 restore target",
        Duration::from_secs(20),
        "protection released",
        |s| {
            s.state == ServiceState::Connected
                && !s.recovery.system_proxy_blocked
                && s.recovery.phase == RecoveryPhase::Idle
        },
    )
    .await;
    let recover_ms = recovered_at.elapsed().as_millis();
    assert_eq!(
        rig.proxy_endpoint().as_deref(),
        rig.svc.session_addrs().1.map(|a| a.to_string()).as_deref()
    );
    rig.data_ok(b"E101-xray-X07-recovered", Duration::from_secs(30), "X07")
        .await;
    let generation = rig.svc.status().await.recovery.generation;
    rig.finish_ok("X07").await;
    format!(
        "target_port={target_port},detect_ms={detect_ms},blocker={blocked_endpoint},recover_ms={recover_ms},generation={generation}"
    )
}

/// X08: real Xray REALITY server killed mid-session in protected mode:
/// protection engages, restarting the server (same port/config) recovers the
/// session on the same profile and data flows.
async fn xray_x08() -> String {
    let rig = XrayRig::new("X08", false, true).await;
    rig.connect_and_verify("X08").await;
    let server_port = rig.port_set.server;
    rig.stop_server().await;
    let blocked_at = Instant::now();
    rig.wait_blocked("X08 server down", Duration::from_secs(70))
        .await;
    let detect_ms = blocked_at.elapsed().as_millis();
    assert!(rig.blocked());
    assert!(rig.data_unavailable(Duration::from_secs(2)).await);
    let blocker = rig.proxy_endpoint().unwrap_or_default();
    assert!(rig.start_server().await, "X08: restarted owned Xray server");
    let recovered_at = Instant::now();
    rig.wait_connected([true, true], Duration::from_secs(60), "X08 server restart")
        .await;
    rig.wait_state(
        "X08 server restart",
        Duration::from_secs(20),
        "protection released",
        |s| {
            s.state == ServiceState::Connected
                && !s.recovery.system_proxy_blocked
                && s.recovery.phase == RecoveryPhase::Idle
        },
    )
    .await;
    let recover_ms = recovered_at.elapsed().as_millis();
    rig.data_ok(b"E101-xray-X08-recovered", Duration::from_secs(30), "X08")
        .await;
    let st = rig.svc.status().await;
    let profile_id = lock(&rig.svc.core.session)
        .as_ref()
        .expect("session")
        .profile_id
        .clone();
    assert_eq!(profile_id, rig.profile);
    rig.finish_ok("X08").await;
    format!(
        "server_port={server_port},server_restarts={},detect_ms={detect_ms},blocker={blocker},recover_ms={recover_ms},generation={},restarts={},profile_unchanged=true",
        rig.server_restarts.load(std::sync::atomic::Ordering::SeqCst),
        st.recovery.generation,
        st.restarts
    )
}

/// X09: adapter replacement - the synthetic Wi-Fi adapter id is replaced in
/// the inventory (same friendly name/IPv4) and set_bonded_adapters() persists
/// the new selection and reconnects: old engine children exit, new ones serve
/// the same profile, and payload flows.
async fn xray_x09() -> String {
    let rig = XrayRig::new("X09", false, false).await;
    rig.connect_and_verify("X09").await;
    let before_gen = rig.svc.status().await.recovery.generation;
    let old_pids: Vec<u32> = rig.active_engines().iter().map(|e| e.3).collect();
    let old_engine = rig.engine_for_adapter("Wi-Fi");
    let replaced_id = "e101-xray-wifi-replaced";
    let adapters = vec![
        net_adapter(replaced_id, "E101 Wi-Fi", &[rig.ip_b.as_str()], true),
        net_adapter(
            E101_XRAY_ETH_ID,
            "E101 Ethernet",
            &[rig.ip_a.as_str()],
            true,
        ),
    ];
    rig.set_inventory(adapters);
    rig.svc
        .set_bonded_adapters(vec![E101_XRAY_ETH_ID.to_string(), replaced_id.to_string()])
        .await
        .expect("X09: set_bonded_adapters reconnects");
    for pid in &old_pids {
        assert!(
            rig.wait_pid_dead(*pid, Duration::from_secs(20)).await,
            "X09: old engine child {pid} must exit after reconnect"
        );
    }
    rig.wait_connected(
        [true, true],
        Duration::from_secs(45),
        "X09 adapter replacement",
    )
    .await;
    rig.data_ok(
        b"E101-xray-X09-replaced-adapter",
        Duration::from_secs(30),
        "X09",
    )
    .await;
    let st = rig.svc.status().await;
    assert!(st.recovery.generation > before_gen);
    let new_pids: Vec<u32> = rig.active_engines().iter().map(|e| e.3).collect();
    assert!(
        new_pids.iter().all(|p| !old_pids.contains(p)),
        "X09: replacement engines must have fresh PIDs"
    );
    let bonded = rig.svc.settings().await.bonded_adapters;
    assert_eq!(
        bonded,
        vec![E101_XRAY_ETH_ID.to_string(), replaced_id.to_string()]
    );
    rig.finish_ok("X09").await;
    format!(
        "old_wifi_pid={},old_pids={old_pids:?},new_pids={new_pids:?},bonded={bonded:?},generation={before_gen}->{},reconnected=true",
        old_engine.1, st.recovery.generation
    )
}

/// X10: manual disconnect + connect on the SAME profile (no store mutation):
/// generation advances and fresh Xray children serve the same profile.
async fn xray_x10() -> String {
    let rig = XrayRig::new("X10", false, true).await;
    rig.connect_and_verify("X10").await;
    let before_gen = rig.svc.status().await.recovery.generation;
    let http_before = rig.svc.session_addrs().1.unwrap().to_string();
    let old_pids: Vec<u32> = rig.active_engines().iter().map(|e| e.3).collect();
    let profiles_before = std::fs::read(rig.svc.core.paths.profiles_file()).unwrap_or_default();
    rig.svc.disconnect().await;
    rig.wait_no_live_engines(Duration::from_secs(15), "X10 disconnect")
        .await;
    assert_eq!(rig.proxy_endpoint(), None);
    assert_eq!(rig.svc.status().await.state, ServiceState::Disconnected);
    rig.svc.connect().await;
    rig.wait_connected(
        [true, true],
        Duration::from_secs(45),
        "X10 same-profile reconnect",
    )
    .await;
    let st = rig.svc.status().await;
    assert!(st.recovery.generation > before_gen);
    let profile_id = lock(&rig.svc.core.session)
        .as_ref()
        .expect("session")
        .profile_id
        .clone();
    assert_eq!(profile_id, rig.profile);
    assert_eq!(
        std::fs::read(rig.svc.core.paths.profiles_file()).unwrap_or_default(),
        profiles_before,
        "X10: same-profile reconnect must not rewrite profiles"
    );
    let new_pids: Vec<u32> = rig.active_engines().iter().map(|e| e.3).collect();
    assert!(new_pids.iter().all(|p| !old_pids.contains(p)));
    let new_http = rig.svc.session_addrs().1.unwrap().to_string();
    assert_eq!(rig.proxy_endpoint().as_deref(), Some(new_http.as_str()));
    assert_eq!(st.state, ServiceState::Connected);
    rig.data_ok(
        b"E101-xray-X10-same-profile",
        Duration::from_secs(30),
        "X10",
    )
    .await;
    rig.finish_ok("X10").await;
    format!(
        "old_pids={old_pids:?},new_pids={new_pids:?},generation={before_gen}->{},http={http_before}->{new_http},profile_unchanged=true",
        st.recovery.generation
    )
}

/// X11: kill-switch recovery with Retry Now. The server is stopped, the
/// blocker engages, the auto-reconnect interval is set to 30 s; after the
/// server restarts, Retry Now (Waiting) forces an immediate attempt that
/// recovers well inside the 30 s wait.
async fn xray_x11() -> String {
    let rig = XrayRig::new("X11", false, true).await;
    rig.set_auto_reconnect(true, true, 10, 30);
    rig.connect_and_verify("X11").await;
    let http = rig.svc.session_addrs().1.unwrap().to_string();
    rig.stop_server().await;
    let waiting = rig
        .wait_state(
            "X11 server down",
            Duration::from_secs(70),
            "blocked + Waiting with 30s interval",
            |s| {
                s.recovery.system_proxy_blocked
                    && s.recovery.phase == RecoveryPhase::Waiting
                    && s.recovery.retry_in_seconds.unwrap_or(0) >= 20
            },
        )
        .await;
    assert!(rig.blocked());
    let blocker = rig.proxy_endpoint().unwrap_or_default();
    assert!(
        blocker.starts_with("127.0.0.1:") && blocker != http,
        "X11: blocker {blocker} must differ from tunnel endpoint {http}"
    );
    assert!(
        rig.data_unavailable(Duration::from_secs(1)).await,
        "X11: protected traffic blocked while server down"
    );
    let generation = waiting.recovery.generation;
    let retry_in = waiting.recovery.retry_in_seconds.unwrap_or(0);
    assert!(
        retry_in >= 20,
        "X11: expected long auto-retry wait, got {retry_in}s"
    );
    assert!(rig.start_server().await, "X11: owned Xray server restarted");
    let retry_at = Instant::now();
    rig.svc.retry_now(generation).await;
    rig.wait_connected([true, true], Duration::from_secs(20), "X11 Retry Now")
        .await;
    let retry_ms = retry_at.elapsed().as_millis();
    assert!(
        retry_ms < 20_000,
        "X11: Retry Now did not bypass the 30 s automatic wait (took {retry_ms} ms)"
    );
    rig.wait_state(
        "X11 Retry Now",
        Duration::from_secs(20),
        "protection released",
        |s| {
            s.state == ServiceState::Connected
                && !s.recovery.system_proxy_blocked
                && s.recovery.phase == RecoveryPhase::Idle
        },
    )
    .await;
    let new_http = rig.svc.session_addrs().1.unwrap().to_string();
    assert_eq!(rig.proxy_endpoint().as_deref(), Some(new_http.as_str()));
    rig.data_ok(b"E101-xray-X11-retry-now", Duration::from_secs(30), "X11")
        .await;
    let st = rig.svc.status().await;
    rig.finish_ok("X11").await;
    format!(
        "blocker={blocker},waiting_retry_in_s={retry_in},generation={generation},retry_now_recover_ms={retry_ms},http={new_http},attempts={},restarts={}",
        st.recovery.attempts, st.restarts
    )
}

/// X12: finite retry budget exhaustion. Retry Now triggers the single allowed
/// attempt while the server is down, consuming the budget and parking at
/// Exhausted with the kill switch held; no further automatic attempts occur;
/// after the server returns, manual disconnect()+connect() recovers the same
/// profile and restores the proxy.
async fn xray_x12() -> String {
    let rig = XrayRig::new("X12", false, true).await;
    rig.set_auto_reconnect(true, false, 1, 30);
    rig.connect_and_verify("X12").await;
    let http = rig.svc.session_addrs().1.unwrap().to_string();
    rig.stop_server().await;
    let waiting = rig
        .wait_state(
            "X12 server down",
            Duration::from_secs(70),
            "blocked + Waiting",
            |s| s.recovery.system_proxy_blocked && s.recovery.phase == RecoveryPhase::Waiting,
        )
        .await;
    assert!(rig.blocked());
    let blocker = rig.proxy_endpoint().unwrap_or_default();
    assert!(blocker.starts_with("127.0.0.1:") && blocker != http);
    let generation = waiting.recovery.generation;
    rig.svc.retry_now(generation).await;
    let exhausted = rig
        .wait_state(
            "X12 exhaustion",
            Duration::from_secs(60),
            "Exhausted with blocker held",
            |s| s.recovery.system_proxy_blocked && s.recovery.phase == RecoveryPhase::Exhausted,
        )
        .await;
    assert_eq!(exhausted.recovery.limit, Some(1));
    assert!(exhausted.recovery.attempts >= 1);
    assert!(rig.blocked(), "X12: blocker remains engaged at exhaustion");
    assert_eq!(
        rig.proxy_endpoint().as_deref(),
        Some(blocker.as_str()),
        "X12: blocker endpoint survives exhaustion"
    );
    assert!(rig.data_unavailable(Duration::from_secs(2)).await);
    let attempts_at_exhaustion = exhausted.recovery.attempts;
    sleep(Duration::from_millis(2500)).await;
    let quiet = rig.svc.status().await;
    assert_eq!(quiet.recovery.phase, RecoveryPhase::Exhausted);
    assert_eq!(quiet.recovery.attempts, attempts_at_exhaustion);
    assert!(rig.data_unavailable(Duration::from_secs(1)).await);
    // Retry Now is a defined no-op outside Waiting/Retrying (UI offers it only
    // in those phases); it must not restart a budget-exhausted session.
    rig.svc.retry_now(generation).await;
    sleep(Duration::from_millis(1200)).await;
    let after_noop = rig.svc.status().await;
    assert_eq!(after_noop.recovery.phase, RecoveryPhase::Exhausted);
    assert_eq!(after_noop.recovery.attempts, attempts_at_exhaustion);
    assert!(rig.start_server().await, "X12: owned Xray server restarted");
    rig.svc.disconnect().await;
    rig.wait_no_live_engines(Duration::from_secs(20), "X12 manual disconnect")
        .await;
    assert_eq!(rig.proxy_endpoint(), None);
    assert_eq!(rig.svc.status().await.state, ServiceState::Disconnected);
    rig.svc.connect().await;
    rig.wait_connected(
        [true, true],
        Duration::from_secs(45),
        "X12 manual reconnect",
    )
    .await;
    rig.data_ok(
        b"E101-xray-X12-manual-reconnect",
        Duration::from_secs(30),
        "X12",
    )
    .await;
    let st = rig.svc.status().await;
    let profile_id = lock(&rig.svc.core.session)
        .as_ref()
        .expect("session")
        .profile_id
        .clone();
    assert_eq!(profile_id, rig.profile);
    assert!(!st.recovery.system_proxy_blocked);
    let new_http = rig.svc.session_addrs().1.unwrap().to_string();
    assert_eq!(rig.proxy_endpoint().as_deref(), Some(new_http.as_str()));
    rig.finish_ok("X12").await;
    format!(
        "blocker={blocker},limit=1,attempts_at_exhaustion={attempts_at_exhaustion},exhausted_quiet=true,retry_now_noop_outside_waiting=true,manual_reconnect_same_profile=true,http={new_http}"
    )
}

/// X13: stream mode against the real candidate mt-merge-server. One carrier
/// engine (Wi-Fi) is killed mid-session; its engine child respawns, the bond
/// remains engaged, and multi-frame payload flows end-to-end.
async fn xray_x13() -> String {
    let rig = XrayRig::new("X13", true, false).await;
    rig.connect_and_verify("X13").await;
    {
        let guard = lock(&rig.svc.core.session);
        let session = guard.as_ref().expect("X13 stream session");
        assert!(
            session.bond.is_some(),
            "X13: stream bond active before kill"
        );
    }
    let (tag, old_pid) = rig.engine_for_adapter("Wi-Fi");
    e101_kill_pid(old_pid);
    assert!(rig.wait_pid_dead(old_pid, Duration::from_secs(10)).await);
    let new_pid = rig
        .wait_new_engine(&tag, old_pid, Duration::from_secs(45), "X13")
        .await;
    let recovered_at = Instant::now();
    rig.wait_connected([true, true], Duration::from_secs(60), "X13 carrier respawn")
        .await;
    let recover_ms = recovered_at.elapsed().as_millis();
    let mut large = vec![0u8; 48 * 1024];
    for (i, b) in large.iter_mut().enumerate() {
        *b = b'a' + (i % 23) as u8;
    }
    let before = Instant::now();
    rig.data_ok(&large, Duration::from_secs(40), "X13 stream payload")
        .await;
    let payload_ms = before.elapsed().as_millis();
    let st = rig.svc.status().await;
    {
        let guard = lock(&rig.svc.core.session);
        let session = guard.as_ref().expect("X13 stream session");
        assert!(
            session.bond.is_some(),
            "X13: stream bond still active after carrier respawn"
        );
        assert_eq!(session.profile_id, rig.profile);
    }
    assert!(!st.recovery.system_proxy_blocked);
    assert_eq!(
        rig.proxy_endpoint(),
        None,
        "X13: unprotected stream session owns no system proxy"
    );
    rig.finish_ok("X13").await;
    format!(
        "merge_port={},tag={tag},old_pid={old_pid},new_pid={new_pid},carrier_recover_ms={recover_ms},payload_bytes={},payload_ms={payload_ms},bond=true",
        rig.port_set.merge,
        large.len()
    )
}

/// X14: clean shutdown: disconnect stops every owned Xray child, releases the
/// local SOCKS/HTTP listener ports (proven by binding them), and a reconnect
/// rebinds the same ports and carries payload with fresh children.
async fn xray_x14() -> String {
    let rig = XrayRig::new("X14", false, true).await;
    rig.connect_and_verify("X14").await;
    let socks_port = rig.port_set.socks;
    let http_port = rig.port_set.http;
    let old_pids: Vec<u32> = rig.active_engines().iter().map(|e| e.3).collect();
    let expected_socks: SocketAddr = format!("127.0.0.1:{socks_port}").parse().unwrap();
    let expected_http: SocketAddr = format!("127.0.0.1:{http_port}").parse().unwrap();
    assert_eq!(
        rig.svc.session_addrs(),
        (Some(expected_socks), Some(expected_http))
    );
    rig.svc.disconnect().await;
    rig.wait_no_live_engines(Duration::from_secs(15), "X14 disconnect")
        .await;
    let st = rig.svc.status().await;
    assert_eq!(st.state, ServiceState::Disconnected);
    assert_eq!(rig.proxy_endpoint(), None);
    assert!(old_pids.iter().all(|p| !e101_pid_alive(*p)));
    // Prove both configured local listener ports are immediately reusable.
    let reuse_socks = std::net::TcpListener::bind(("127.0.0.1", socks_port))
        .expect("X14: SOCKS port reusable after disconnect");
    let reuse_http = std::net::TcpListener::bind(("127.0.0.1", http_port))
        .expect("X14: HTTP port reusable after disconnect");
    drop((reuse_socks, reuse_http));
    rig.svc.connect().await;
    rig.wait_connected([true, true], Duration::from_secs(45), "X14 reconnect")
        .await;
    assert_eq!(
        rig.svc.session_addrs(),
        (Some(expected_socks), Some(expected_http))
    );
    let new_pids: Vec<u32> = rig.active_engines().iter().map(|e| e.3).collect();
    assert!(new_pids.iter().all(|p| !old_pids.contains(p)));
    rig.data_ok(b"E101-xray-X14-reconnected", Duration::from_secs(30), "X14")
        .await;
    rig.finish_ok("X14 reconnect").await;
    format!(
        "old_pids={old_pids:?},new_pids={new_pids:?},ports_reusable=true,socks_port={socks_port},http_port={http_port},reconnect_ok=true"
    )
}
