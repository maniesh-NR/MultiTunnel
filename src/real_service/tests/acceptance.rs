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
        rig.svc.core.sysproxy_set.load(std::sync::atomic::Ordering::SeqCst),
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
    assert!(blocker.starts_with("127.0.0.1:"), "owned blocker: {blocker}");
    assert_ne!(blocker, http, "blocker is distinct from the tunnel endpoint");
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
    rig.eventually(|| {
        lock(&rig.svc.core.recovery).status.phase == RecoveryPhase::Idle
    })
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
    rig.svc.core.proxy.snapshot_exists.store(true, std::sync::atomic::Ordering::SeqCst);
    *lock(&rig.svc.core.proxy.endpoint) = Some("stale-blocker.test:9".into());
    // Links down: this connect must fail before publication.
    rig.mute(A, true);
    rig.mute(B, true);
    rig.svc.connect().await;
    let st = rig.svc.status().await;
    assert_ne!(st.state, ServiceState::Connected, "failed connect must not report Connected");
    assert!(snap_path.exists(), "deferred adoption: snapshot survives a failed connect");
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
    assert_eq!(rig.proxy_endpoint().as_deref(), Some("stale-enabled.test:8080"));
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
    rig.eventually(|| {
        lock(&rig.svc.core.recovery).status.phase == RecoveryPhase::Exhausted
    })
    .await;
    let st = rig.svc.status().await;
    assert_eq!(st.recovery.limit, Some(1));
    assert!(st.recovery.system_proxy_blocked, "protection survives exhaustion");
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

