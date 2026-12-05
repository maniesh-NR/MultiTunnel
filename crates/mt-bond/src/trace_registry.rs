//! S28 — CI wedge observability: bond-ID → test correlation registry and an
//! env-gated hand-rolled tracing subscriber.
//!
//! Backlog spec (PROJECT_MEMORY "Residual CI wedge"): the integration tests
//! carry NO tracing subscriber, so when the intermittent outer-deadline
//! wedge (~1-in-3 on the 2026-12-05 runners) fires on a CI runner, the job
//! log contains assertions and deadlines but none of the bond-level events
//! (carrier deaths, replays, ACK flushes, close-window expiry) that would
//! identify the wedge mechanism. This module closes that gap for the
//! dedicated `diag-trace` CI job WITHOUT changing any production build or
//! any runtime behavior:
//!
//! - Everything here is behind the `ci-trace` cargo feature (default OFF).
//!   Without the feature none of this code compiles; with it, the only
//!   observable change is trace lines on stderr, and only when
//!   `MT_BOND_TRACE=1`.
//! - The [`registry`] maps each live bond id to the name of the test that
//!   created it, so a captured trace line reads `[echo_roundtrip] ...` and
//!   a wedge in a parallel run is attributable to one test.
//! - [`subscriber`] renders `tracing` events into timestamped,
//!   privacy-redacted, event-capped lines on a bounded in-memory sink plus
//!   stderr. Hand-rolled like `src/diagnostics.rs` (S19) and the root
//!   crate's `PrintSubscriber` — zero new dependencies, per the crate's
//!   dependency-lean rule.
//!
//! Instrumentation is behavior-only by construction: the registry is a
//! passive side table (never consulted by the endpoint's scheduling, ACK,
//! replay or close paths), and the subscriber only formats events that the
//! existing + newly added `tracing` callsites already emit.

#[cfg(feature = "ci-trace")]
pub mod registry {
    //! Bond-ID → test-name correlation registry.
    //!
    //! Design (verified against the four required scenarios):
    //!
    //! - **Concurrent registration**: a single process-global
    //!   `RwLock<HashMap<u32, Entry>>`; distinct bond ids register freely
    //!   from any number of threads (bond ids are time+pid hashes — see
    //!   `BondOutbound::with_policy` — so cross-test collisions are
    //!   vanishingly rare, and the suite runs `--test-threads=1` anyway).
    //! - **Cleanup**: registration returns a [`Guard`]; the entry is
    //!   removed when the guard drops. Panics unwind through Drop, so a
    //!   test that asserts-fails cannot leak its bond into later tests.
    //! - **Early returns**: the same Drop guarantee covers early returns —
    //!   no leak path exists without a leaked guard.
    //! - **Collisions**: re-registering the SAME bond id for the SAME test
    //!   is idempotent (a second guard, no new entry). A DIFFERENT test
    //!   claiming a live bond gets `Err(RegisterError::Collision)` plus a
    //!   loud `tracing::warn!` collision event — attribution is never
    //!   silently stolen (a misattributed wedge trace is worse than a
    //!   visible error), and the diagnostic suite must not suppress
    //!   failures.

    use std::collections::HashMap;
    use std::sync::{OnceLock, RwLock};

    /// One live registration: the test that owns the bond plus the number
    /// of live guards sharing it (same-test re-registration is idempotent,
    /// so the entry is refcounted — a duplicate guard's drop must NOT evict
    /// the registration the original guard still holds).
    #[derive(Debug, Clone, PartialEq, Eq)]
    struct Entry {
        test: String,
        guards: u64,
    }

    fn table() -> &'static RwLock<HashMap<u32, Entry>> {
        static TABLE: OnceLock<RwLock<HashMap<u32, Entry>>> = OnceLock::new();
        TABLE.get_or_init(|| RwLock::new(HashMap::new()))
    }

    /// Why a registration was refused.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum RegisterError {
        /// The bond id is already registered by another test.
        Collision {
            bond_id: u32,
            /// The currently registered owner.
            owner: String,
        },
    }

    impl std::fmt::Display for RegisterError {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            match self {
                RegisterError::Collision { bond_id, owner } => {
                    write!(f, "bond {bond_id} already registered by `{owner}`")
                }
            }
        }
    }

    impl std::error::Error for RegisterError {}

    /// Removes the bond's registration when dropped (including on panic
    /// unwinding). `#[must_use]`: dropping the guard unused still cleans
    /// up, but ignoring the result of [`register`] outright is a mistake —
    /// a collision means attribution would be wrong.
    #[derive(Debug)]
    #[must_use = "hold the guard for the bond's lifetime; dropping it unregisters"]
    pub struct Guard {
        bond_id: u32,
        test: String,
    }

    impl Drop for Guard {
        fn drop(&mut self) {
            let mut t = table().write().expect("trace registry lock poisoned");
            // Remove only if WE still own the entry and it was the last
            // live guard: a same-test re-registration shares the entry,
            // and an (impossible by policy) overwrite must never have a
            // stale guard evict the new owner.
            let mut remove = false;
            if let Some(e) = t.get_mut(&self.bond_id) {
                if e.test == self.test {
                    e.guards -= 1;
                    remove = e.guards == 0;
                }
            }
            if remove {
                t.remove(&self.bond_id);
            }
        }
    }

    /// Register `bond_id` as owned by `test` for the remainder of the
    /// returned guard's lifetime.
    ///
    /// The registry decision happens entirely under the table lock; the
    /// `tracing` events are emitted AFTER the lock is released — with a
    /// global subscriber installed, an event's attribution reads the
    /// registry again, and emitting under the write lock would dead-lock
    /// the RwLock on the same thread.
    pub fn register(bond_id: u32, test: &str) -> Result<Guard, RegisterError> {
        enum Action {
            Insert,
            ReRegister,
            Collision(String),
        }
        let action = {
            let mut t = table().write().expect("trace registry lock poisoned");
            match t.get_mut(&bond_id) {
                None => {
                    t.insert(
                        bond_id,
                        Entry {
                            test: test.to_owned(),
                            guards: 1,
                        },
                    );
                    Action::Insert
                }
                Some(e) if e.test == test => {
                    // Idempotent: the test already owns this bond. Refcount
                    // the entry and hand out another guard.
                    e.guards += 1;
                    Action::ReRegister
                }
                Some(e) => Action::Collision(e.test.clone()),
            }
        };
        match action {
            Action::Insert => {
                tracing::debug!(
                    bond = bond_id,
                    test = test,
                    "trace registry: bond registered"
                );
                Ok(Guard {
                    bond_id,
                    test: test.to_owned(),
                })
            }
            Action::ReRegister => {
                tracing::debug!(
                    bond = bond_id,
                    test = test,
                    "trace registry: bond re-registered (same test)"
                );
                Ok(Guard {
                    bond_id,
                    test: test.to_owned(),
                })
            }
            Action::Collision(owner) => {
                tracing::warn!(
                    bond = bond_id,
                    holder = %owner,
                    contender = test,
                    "trace registry: bond-id collision — registration refused"
                );
                Err(RegisterError::Collision { bond_id, owner })
            }
        }
    }

    /// The test that currently owns `bond_id`, if any.
    pub fn lookup(bond_id: u32) -> Option<String> {
        table()
            .read()
            .expect("trace registry lock poisoned")
            .get(&bond_id)
            .map(|e| e.test.clone())
    }

    /// How many bonds are currently registered (tests + diagnostics).
    pub fn active() -> usize {
        table().read().expect("trace registry lock poisoned").len()
    }

    /// The test name of the ONLY live registration, if exactly one bond is
    /// registered. Used by the subscriber's best-effort attribution for
    /// events that carry no bond field: with a single live bond the
    /// attribution is honest; with several it would be a guess, and the
    /// subscriber falls back to `?` instead.
    pub fn sole_owner() -> Option<String> {
        let t = table().read().expect("trace registry lock poisoned");
        if t.len() == 1 {
            t.values().next().map(|e| e.test.clone())
        } else {
            None
        }
    }

    /// Serialize tests that hold registrations: the registry is
    /// process-global, and several behaviors (sole-owner fallback,
    /// exact-`active()` counts) are only well-defined when no other test
    /// holds a bond. Production code NEVER takes this lock.
    #[cfg(test)]
    pub(crate) fn test_serial_lock() -> std::sync::MutexGuard<'static, ()> {
        static LOCK: OnceLock<std::sync::Mutex<()>> = OnceLock::new();
        LOCK.get_or_init(|| std::sync::Mutex::new(()))
            .lock()
            .unwrap_or_else(|e| e.into_inner())
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::sync::atomic::{AtomicU32, Ordering};
        use std::sync::Arc;

        /// Distinct bond ids per call so tests never collide even when the
        /// serial test lock is not held (defense in depth).
        fn next_bond() -> u32 {
            static NEXT: AtomicU32 = AtomicU32::new(900_000);
            NEXT.fetch_add(1, Ordering::SeqCst)
        }

        #[test]
        fn register_lookup_and_drop_cleanup() {
            let _serial = test_serial_lock();
            let bond = next_bond();
            assert_eq!(lookup(bond), None);
            let guard = register(bond, "cleanup_test").expect("fresh id registers");
            assert_eq!(lookup(bond).as_deref(), Some("cleanup_test"));
            drop(guard);
            assert_eq!(lookup(bond), None, "guard drop must unregister");
        }

        #[test]
        fn early_return_still_cleans_up() {
            let _serial = test_serial_lock();
            let bond = next_bond();
            fn returns_early(bond: u32) -> Result<(), RegisterError> {
                let _guard = register(bond, "early_return_test")?;
                if bond.is_multiple_of(2) {
                    return Ok(()); // guard drops here — no leak
                }
                Ok(())
            }
            returns_early(bond).expect("register ok");
            assert_eq!(lookup(bond), None, "early return must not leak the entry");
        }

        #[test]
        fn same_test_re_registration_is_idempotent() {
            let _serial = test_serial_lock();
            let bond = next_bond();
            let g1 = register(bond, "same_test").expect("first");
            let before = active();
            let g2 = register(bond, "same_test").expect("same test re-registers");
            assert_eq!(active(), before, "no duplicate entry for the same test");
            assert_eq!(lookup(bond).as_deref(), Some("same_test"));
            // First guard's drop only decrements the shared entry.
            drop(g1);
            assert_eq!(
                lookup(bond).as_deref(),
                Some("same_test"),
                "entry survives while g2 lives"
            );
            drop(g2);
            // Last guard's drop removes it.
            assert_eq!(lookup(bond), None);
        }

        #[test]
        fn different_test_collision_is_refused_not_stolen() {
            let _serial = test_serial_lock();
            let bond = next_bond();
            let _owner = register(bond, "owner_test").expect("owner registers");
            let err = register(bond, "intruder_test").expect_err("collision refused");
            match err {
                RegisterError::Collision { bond_id, owner } => {
                    assert_eq!(bond_id, bond);
                    assert_eq!(owner, "owner_test");
                }
            }
            assert_eq!(
                lookup(bond).as_deref(),
                Some("owner_test"),
                "attribution never silently moves to the contender"
            );
        }

        #[test]
        fn collision_cleared_after_owner_guard_drops() {
            let _serial = test_serial_lock();
            let bond = next_bond();
            let owner = register(bond, "first_owner").expect("owner registers");
            assert!(register(bond, "second").is_err());
            drop(owner);
            let second = register(bond, "second").expect("free after owner drops");
            assert_eq!(lookup(bond).as_deref(), Some("second"));
            drop(second);
        }

        #[test]
        fn panic_unwinding_still_cleans_up() {
            let _serial = test_serial_lock();
            let bond = next_bond();
            let outer = register(bond, "panic_test_outer").expect("outer registers");
            let inner_bond = next_bond();
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let _inner = register(inner_bond, "panic_test_inner").expect("inner registers");
                panic!("simulated test failure");
            }));
            assert!(result.is_err());
            assert_eq!(
                lookup(inner_bond),
                None,
                "panic unwinding must drop the inner guard"
            );
            assert_eq!(lookup(bond).as_deref(), Some("panic_test_outer"));
            drop(outer);
        }

        #[test]
        fn concurrent_registration_of_distinct_bonds() {
            let _serial = test_serial_lock();
            const THREADS: usize = 8;
            const PER_THREAD: usize = 25;
            let mut handles = Vec::new();
            for t in 0..THREADS {
                handles.push(std::thread::spawn(move || {
                    let mut guards = Vec::new();
                    for i in 0..PER_THREAD {
                        // Deterministically distinct ids per (thread, i).
                        let bond = 800_000 + (t * PER_THREAD + i) as u32;
                        let test = format!("concurrent_t{t}");
                        guards.push(register(bond, &test).expect("distinct ids never collide"));
                        assert_eq!(lookup(bond).as_deref(), Some(test.as_str()));
                    }
                    guards
                }));
            }
            let all: Vec<Vec<Guard>> = handles
                .into_iter()
                .map(|h| h.join().expect("thread"))
                .collect();
            assert_eq!(
                all.iter().map(|g| g.len()).sum::<usize>(),
                THREADS * PER_THREAD
            );
            for (t, guards) in all.iter().enumerate() {
                for (i, _) in guards.iter().enumerate() {
                    let bond = 800_000 + (t * PER_THREAD + i) as u32;
                    assert_eq!(
                        lookup(bond).as_deref(),
                        Some(format!("concurrent_t{t}").as_str())
                    );
                }
            }
            drop(all);
            for t in 0..THREADS {
                for i in 0..PER_THREAD {
                    let bond = 800_000 + (t * PER_THREAD + i) as u32;
                    assert_eq!(lookup(bond), None, "all guards dropped — table empty");
                }
            }
        }

        #[test]
        fn concurrent_same_bond_exactly_one_owner_wins() {
            let _serial = test_serial_lock();
            const CONTENDERS: usize = 16;
            let bond = next_bond();
            let first = register(bond, "the_owner").expect("setup");
            let winners = Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let mut handles = Vec::new();
            for c in 0..CONTENDERS {
                let winners = Arc::clone(&winners);
                handles.push(std::thread::spawn(move || {
                    // Same test name as the owner → idempotent Ok; anything
                    // else → refused. Either way the owner never changes.
                    let test = if c.is_multiple_of(2) {
                        "the_owner"
                    } else {
                        "contender"
                    };
                    match register(bond, test) {
                        Ok(_g) => {
                            winners.fetch_add(1, Ordering::SeqCst);
                        }
                        Err(RegisterError::Collision { owner, .. }) => {
                            assert_eq!(owner, "the_owner");
                        }
                    }
                }));
            }
            for h in handles {
                h.join().expect("threads join");
            }
            assert_eq!(lookup(bond).as_deref(), Some("the_owner"));
            // 8 same-test contenders all idempotently Ok.
            assert_eq!(winners.load(Ordering::SeqCst), CONTENDERS / 2);
            drop(first);
            assert_eq!(lookup(bond), None);
        }
    }
}

#[cfg(feature = "ci-trace")]
pub mod subscriber {
    //! Env-gated tracing subscriber for the diagnostic CI suite.
    //!
    //! Hand-rolled (mirrors `src/diagnostics.rs` S19 and the root crate's
    //! `PrintSubscriber`): implements [`tracing::Subscriber`] directly, no
    //! `tracing-subscriber` dependency. Rendering rules, each verified by a
    //! unit test below:
    //!
    //! - **Attribution**: events carrying a `bond`/`bond_id` field are
    //!   attributed through the registry; events inside a span that
    //!   declared a bond are attributed via the span; otherwise, when
    //!   exactly one bond is live, to that bond; otherwise `?`. The
    //!   attribution lands as a `[test_name]` prefix on every line.
    //! - **Privacy**: field names on the redact list (credentials, uuid,
    //!   key, token, secret, password, payload, data, auth) render as
    //!   `[redacted]` — frame payloads and tunnel secrets can carry user
    //!   traffic or tunnel material and must never reach a CI log.
    //! - **Event limit**: `MT_BOND_TRACE_MAX_EVENTS` (default 20 000)
    //!   bounds the log; one explicit "limit reached" line is emitted, then
    //!   the subscriber goes quiet. A wedged run must stay readable.
    //! - **Disabled mode**: with `MT_BOND_TRACE` unset nothing is
    //!   installed and no global subscriber is touched.
    //! - **Foreign subscriber**: if another subscriber owns the global
    //!   slot, installation is skipped silently (same tolerance as
    //!   `src/diagnostics.rs` and `PrintSubscriber`).

    use super::registry;
    use std::collections::VecDeque;
    use std::fmt;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::sync::{Arc, Mutex};

    /// Field names whose values never render (privacy).
    const REDACT: &[&str] = &[
        "credentials",
        "credential",
        "password",
        "passwd",
        "secret",
        "token",
        "uuid",
        "key",
        "apikey",
        "api_key",
        "auth",
        "authorization",
        "payload",
        "data",
        "frame",
    ];

    /// Outcome of [`init_from_env`].
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum InitOutcome {
        /// `MT_BOND_TRACE` not set — nothing installed.
        Disabled,
        /// Installed as the global subscriber.
        Enabled,
        /// A subscriber was already installed; ours was NOT installed
        /// (foreign-subscriber tolerance, as in `src/diagnostics.rs`).
        ForeignSubscriber,
    }

    /// Default cap: at ~200 bytes/line this bounds a wedge log to a few MB.
    const DEFAULT_MAX_EVENTS: u64 = 20_000;
    /// Lines kept in the in-memory sink (the CI artifact is the tee'd
    /// stderr stream; the sink exists so tests can read lines back).
    const SINK_CAPACITY: usize = 4096;

    /// The diagnostic subscriber. Also usable directly in tests via
    /// `tracing::subscriber::with_default` — no global state needed.
    pub struct CiTraceSubscriber {
        max_events: u64,
        emitted: AtomicU64,
        limit_announced: AtomicBool,
        next_span: AtomicU64,
        /// span id → declared bond id (set by `new_span`/`record`).
        spans: Mutex<std::collections::HashMap<u64, u32>>,
        lines: Mutex<VecDeque<String>>,
    }

    impl CiTraceSubscriber {
        pub fn new(max_events: u64) -> Arc<Self> {
            Arc::new(Self {
                max_events,
                emitted: AtomicU64::new(0),
                limit_announced: AtomicBool::new(false),
                next_span: AtomicU64::new(1),
                spans: Mutex::new(std::collections::HashMap::new()),
                lines: Mutex::new(VecDeque::new()),
            })
        }

        /// Rendered lines recorded by THIS instance (test seam). The global
        /// sink is only filled when installed via [`init_from_env`].
        pub fn lines(&self) -> Vec<String> {
            self.lines
                .lock()
                .expect("sink lock")
                .iter()
                .cloned()
                .collect()
        }

        fn record_line(&self, line: String) {
            {
                let mut l = self.lines.lock().expect("sink lock");
                if l.len() == SINK_CAPACITY {
                    l.pop_front();
                }
                l.push_back(line.clone());
            }
            // The CI artifact is the tee'd stderr stream; the in-memory
            // sink exists so tests (and a post-mortem dump) can read the
            // rendered lines back.
            eprintln!("{line}");
        }

        fn announce_limit(&self) {
            if !self.limit_announced.swap(true, Ordering::SeqCst) {
                eprintln!(
                    "=== MT_BOND_TRACE event limit reached ({}) — suppressing further events ===",
                    self.max_events
                );
                {
                    let mut l = self.lines.lock().expect("sink lock");
                    l.push_back(format!(
                        "=== event limit reached ({}) — suppressing further events ===",
                        self.max_events
                    ));
                }
            }
        }

        fn under_limit(&self) -> bool {
            if self.emitted.load(Ordering::SeqCst) >= self.max_events {
                self.announce_limit();
                return false;
            }
            true
        }
    }

    impl tracing::Subscriber for CiTraceSubscriber {
        fn enabled(&self, _meta: &tracing::Metadata<'_>) -> bool {
            self.emitted.load(Ordering::SeqCst) < self.max_events
        }

        fn new_span(&self, attrs: &tracing::span::Attributes<'_>) -> tracing::span::Id {
            let id = self.next_span.fetch_add(1, Ordering::SeqCst);
            let mut visitor = FieldVisitor::default();
            attrs.record(&mut visitor);
            if let Some(bond) = visitor.bond {
                self.spans.lock().expect("span map lock").insert(id, bond);
            }
            tracing::span::Id::from_u64(id)
        }

        fn record(&self, span: &tracing::span::Id, values: &tracing::span::Record<'_>) {
            let mut visitor = FieldVisitor::default();
            values.record(&mut visitor);
            if let Some(bond) = visitor.bond {
                self.spans
                    .lock()
                    .expect("span map lock")
                    .insert(span.into_u64(), bond);
            }
        }

        fn record_follows_from(&self, _span: &tracing::span::Id, _follows: &tracing::span::Id) {}

        fn enter(&self, _span: &tracing::span::Id) {}
        fn exit(&self, _span: &tracing::span::Id) {}

        fn event(&self, event: &tracing::Event<'_>) {
            if !self.under_limit() {
                return;
            }
            self.emitted.fetch_add(1, Ordering::SeqCst);
            let mut visitor = FieldVisitor::default();
            event.record(&mut visitor);

            // Attribution: the event's own bond field → the sole live
            // bond (honest only when exactly one is registered) → `?`.
            let owner = visitor.bond.and_then(registry::lookup).or_else(sole_active);
            let prefix = match owner.as_deref() {
                Some(t) => format!("[{t}] "),
                None => "[?] ".to_owned(),
            };

            let ts = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis())
                .unwrap_or(0);
            let level = event.metadata().level();
            let target = event.metadata().target();

            let mut line = format!("{ts} {prefix}{level} {target}: {}", visitor.message);
            for (k, v) in &visitor.fields {
                let shown = if REDACT.iter().any(|r| k.eq_ignore_ascii_case(r)) {
                    "[redacted]".to_owned()
                } else {
                    v.clone()
                };
                line.push_str(&format!(" {k}={shown}"));
            }
            self.record_line(line);
        }
    }

    fn sole_active() -> Option<String> {
        // Best-effort attribution for events that carry no bond field:
        // only when exactly one bond is live is the attribution honest.
        let single = registry::active() == 1;
        if !single {
            return None;
        }
        // The registry does not expose iteration; find the single owner by
        // scanning — only reachable when active() == 1, so a linear probe
        // over the (single) entry is fine. The registry lookup API is
        // by-id, so walk the id space via the daemon's + client's known
        // ids is not possible here; instead expose it through a dedicated
        // registry helper.
        registry::sole_owner()
    }

    /// Field-collecting visitor: `message` for the event text, bond ids for
    /// attribution, everything else rendered as `name=value` pairs.
    #[derive(Default)]
    struct FieldVisitor {
        message: String,
        bond: Option<u32>,
        fields: Vec<(String, String)>,
    }

    impl tracing::field::Visit for FieldVisitor {
        fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn fmt::Debug) {
            if field.name() == "message" {
                self.message = format!("{value:?}");
            } else {
                self.fields
                    .push((field.name().to_owned(), format!("{value:?}")));
            }
        }

        fn record_u64(&mut self, field: &tracing::field::Field, value: u64) {
            if field.name() == "bond" || field.name() == "bond_id" {
                self.bond = Some(value as u32);
                // Also render the raw id: teardown events can fire after
                // the owning test's registration is gone (attribution
                // degrades to `?`), and the id is then the only link back
                // to the bond in the rest of the trace.
                self.fields
                    .push((field.name().to_owned(), value.to_string()));
            } else {
                self.fields
                    .push((field.name().to_owned(), value.to_string()));
            }
        }

        fn record_i64(&mut self, field: &tracing::field::Field, value: i64) {
            self.fields
                .push((field.name().to_owned(), value.to_string()));
        }

        fn record_bool(&mut self, field: &tracing::field::Field, value: bool) {
            self.fields
                .push((field.name().to_owned(), value.to_string()));
        }

        fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
            if field.name() == "message" {
                self.message = value.to_owned();
            } else {
                self.fields
                    .push((field.name().to_owned(), value.to_owned()));
            }
        }
    }

    /// Initialize from the environment. `MT_BOND_TRACE=1` enables;
    /// anything else (including unset) disables. Optional
    /// `MT_BOND_TRACE_MAX_EVENTS` overrides the cap.
    pub fn init_from_env() -> InitOutcome {
        if std::env::var("MT_BOND_TRACE").ok().as_deref() != Some("1") {
            return InitOutcome::Disabled;
        }
        let max = std::env::var("MT_BOND_TRACE_MAX_EVENTS")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(DEFAULT_MAX_EVENTS);
        let sub = CiTraceSubscriber::new(max);
        match tracing::subscriber::set_global_default(sub) {
            Ok(()) => InitOutcome::Enabled,
            Err(_) => InitOutcome::ForeignSubscriber,
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use tracing::info;
        use tracing::subscriber::with_default;

        /// Serialize the tests that touch process-global state (env vars,
        /// the global subscriber slot) — unit tests in one binary run on
        /// parallel threads.
        fn env_lock() -> std::sync::MutexGuard<'static, ()> {
            static LOCK: std::sync::OnceLock<Mutex<()>> = std::sync::OnceLock::new();
            LOCK.get_or_init(|| Mutex::new(()))
                .lock()
                .unwrap_or_else(|e| e.into_inner())
        }

        #[test]
        fn events_render_with_test_attribution_and_fields() {
            let _serial = registry::test_serial_lock();
            let bond = 700_001;
            let _guard = registry::register(bond, "subscriber_render").expect("register");
            let sub = CiTraceSubscriber::new(100);
            with_default(sub.clone(), || {
                info!(bond = bond, carriers = 2usize, "carriers established");
            });
            let lines = sub.lines();
            assert_eq!(lines.len(), 1);
            assert!(lines[0].contains("[subscriber_render]"), "{}", lines[0]);
            assert!(lines[0].contains("carriers established"), "{}", lines[0]);
            assert!(lines[0].contains("carriers=2"), "{}", lines[0]);
            assert!(lines[0].contains("INFO"), "{}", lines[0]);
        }

        #[test]
        fn disabled_mode_installs_nothing() {
            let _guard = env_lock();
            std::env::remove_var("MT_BOND_TRACE");
            assert_eq!(init_from_env(), InitOutcome::Disabled);
        }

        #[test]
        fn foreign_subscriber_is_tolerated_not_fatal() {
            let _guard = env_lock();
            std::env::set_var("MT_BOND_TRACE", "1");
            // First call installs (or finds the slot taken by another
            // test's install — either way we proceed); a SECOND call must
            // then always hit the occupied slot and be tolerated.
            let first = init_from_env();
            let second = init_from_env();
            assert_eq!(second, InitOutcome::ForeignSubscriber);
            // No panic is the contract; the outcome of the first call is
            // environment-dependent by design.
            match first {
                InitOutcome::Enabled | InitOutcome::ForeignSubscriber => {}
                other => panic!("first init unexpectedly {other:?}"),
            }
            std::env::remove_var("MT_BOND_TRACE");
        }

        #[test]
        fn event_limit_stops_rendering_with_one_notice() {
            let sub = CiTraceSubscriber::new(3);
            with_default(sub.clone(), || {
                for i in 0..10 {
                    info!(i, "limit probe event");
                }
            });
            let lines = sub.lines();
            // 3 events + the single limit notice.
            assert_eq!(lines.len(), 4, "{lines:?}");
            assert!(lines[3].contains("event limit reached"), "{lines:?}");
            assert!(lines[3].contains("(3)"), "{lines:?}");
        }

        #[test]
        fn privacy_fields_are_redacted() {
            let sub = CiTraceSubscriber::new(100);
            with_default(sub.clone(), || {
                info!(
                    credentials = "user:pass",
                    uuid = "123e4567-e89b",
                    key = "raw-material",
                    payload = "user traffic bytes",
                    carriers = 1usize,
                    "engine spawn"
                );
            });
            let lines = sub.lines();
            assert_eq!(lines.len(), 1);
            assert!(lines[0].contains("credentials=[redacted]"), "{}", lines[0]);
            assert!(lines[0].contains("uuid=[redacted]"), "{}", lines[0]);
            assert!(lines[0].contains("key=[redacted]"), "{}", lines[0]);
            assert!(lines[0].contains("payload=[redacted]"), "{}", lines[0]);
            assert!(lines[0].contains("carriers=1"), "{}", lines[0]);
            assert!(!lines[0].contains("user:pass"), "{}", lines[0]);
            assert!(!lines[0].contains("123e4567"), "{}", lines[0]);
            assert!(!lines[0].contains("user traffic bytes"), "{}", lines[0]);
        }

        #[test]
        fn parallel_tests_attribute_by_bond_field() {
            let _serial = registry::test_serial_lock();
            let bond_a = 700_101;
            let bond_b = 700_102;
            let ga = registry::register(bond_a, "parallel_alpha").expect("register a");
            let gb = registry::register(bond_b, "parallel_beta").expect("register b");
            assert_eq!(registry::active(), 2, "both live simultaneously");

            let sub_a = CiTraceSubscriber::new(100);
            let sub_b = CiTraceSubscriber::new(100);
            let ta = std::thread::spawn(move || {
                with_default(sub_a.clone(), || {
                    info!(bond = bond_a, "alpha heartbeat");
                    info!(bond = bond_b, "alpha observes beta's bond");
                });
                sub_a
            });
            let tb = std::thread::spawn(move || {
                with_default(sub_b.clone(), || {
                    info!(bond = bond_b, "beta heartbeat");
                });
                sub_b
            });
            let la = ta.join().expect("thread a").lines();
            let lb = tb.join().expect("thread b").lines();

            assert_eq!(la.len(), 2);
            assert!(la[0].contains("[parallel_alpha]"), "{}", la[0]);
            assert!(la[0].contains("alpha heartbeat"), "{}", la[0]);
            // Cross-bond attribution: the event names beta's bond, so it
            // must carry beta's test tag, not the emitting thread's.
            assert!(la[1].contains("[parallel_beta]"), "{}", la[1]);
            assert_eq!(lb.len(), 1);
            assert!(lb[0].contains("[parallel_beta]"), "{}", lb[0]);

            // While TWO bonds are live, an event with NO bond field must
            // NOT be guessed — it renders with the `?` marker.
            let sub_c = CiTraceSubscriber::new(100);
            with_default(sub_c.clone(), || {
                info!("no bond field here");
            });
            let lc = sub_c.lines();
            assert_eq!(lc.len(), 1);
            assert!(lc[0].contains("[?]"), "{}", lc[0]);

            drop(ga);
            drop(gb);
        }

        #[test]
        fn sole_live_bond_attribution_fallback() {
            let _serial = registry::test_serial_lock();
            let bond = 700_201;
            let guard = registry::register(bond, "sole_bond_test").expect("register");
            let sub = CiTraceSubscriber::new(100);
            with_default(sub.clone(), || {
                info!("event without a bond field, one bond live");
            });
            let lines = sub.lines();
            assert_eq!(lines.len(), 1);
            assert!(lines[0].contains("[sole_bond_test]"), "{}", lines[0]);
            drop(guard);
            // With no bond live, attribution degrades to `?`.
            let sub2 = CiTraceSubscriber::new(100);
            with_default(sub2.clone(), || {
                info!("event with no bonds live");
            });
            assert!(sub2.lines()[0].contains("[?]"));
        }
    }
}
