//! E75 gateway core: the fallback ladder (§10), singleflight duplicate
//! protection, concurrency limit, global deadline, circuit breakers and
//! health tracking (§11). Destination-side outcomes are TERMINAL and never
//! cycled through backends (§10, §16).

use crate::adapters::BackendAdapter;
use crate::config::{FallbackConfig, GatewayConfig};
use crate::error::GatewayError;
use crate::health::{BackendHealthTracker, BreakerState};
use crate::policy::DestinationPolicy;
use crate::ranking::{ladder_for, RankingReport};
use crate::supervisor::Supervisor;
use crate::types::{
    AttemptRecord, BackendHealth, BackendId, Deadline, Operation, RetrievalRequest,
    RetrievalResponse,
};
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{watch, Mutex, RwLock, Semaphore};

/// Singleflight map: canonical request key -> shared result channel.
type InflightMap =
    Mutex<HashMap<String, Arc<watch::Sender<Option<Result<RetrievalResponse, String>>>>>>;

#[derive(Clone)]
struct CacheEntry {
    response: RetrievalResponse,
    expires: Instant,
}

pub struct Gateway {
    pub adapters: HashMap<BackendId, Box<dyn BackendAdapter>>,
    pub health: HashMap<BackendId, BackendHealthTracker>,
    pub policy: DestinationPolicy,
    pub fallback: FallbackConfig,
    pub supervisor: Supervisor,
    ranking: RwLock<RankingReport>,
    admin_override: RwLock<Option<Vec<BackendId>>>,
    semaphore: Arc<Semaphore>,
    inflight: InflightMap,
    // Bounded TTL cache for successful retrieval responses.
    cache: Arc<tokio::sync::RwLock<HashMap<String, CacheEntry>>>,
    cache_order: Arc<tokio::sync::Mutex<VecDeque<String>>>,
    cache_max_entries: usize,
    cache_ttl: Duration,
    cache_max_bytes: usize,
    cache_hits: AtomicU64,
    cache_misses: AtomicU64,
}

impl Gateway {
    pub fn new(cfg: &GatewayConfig, ranking: RankingReport) -> Self {
        let mut adapters = HashMap::new();
        let mut health = HashMap::new();
        for b in &cfg.backends {
            if !b.enabled {
                continue; // disabled in config -> no adapter, never in the ladder
            }
            if let Some(id) = BackendId::parse(&b.id) {
                if let Ok(a) = crate::adapters::make_adapter(b) {
                    health.insert(id, BackendHealthTracker::new(cfg.health.clone()));
                    adapters.insert(id, a);
                } else {
                    tracing::warn!(backend = %b.id, "adapter construction failed; backend disabled");
                }
            }
        }
        Gateway {
            adapters,
            health,
            policy: cfg.policy.clone(),
            fallback: cfg.fallback.clone(),
            supervisor: Supervisor::new(cfg.supervisor.clone(), cfg.backends.clone()),
            ranking: RwLock::new(ranking),
            admin_override: RwLock::new(None),
            semaphore: Arc::new(Semaphore::new(cfg.fallback.concurrency)),
            inflight: Mutex::new(HashMap::new()),
            cache: Arc::new(tokio::sync::RwLock::new(HashMap::new())),
            cache_order: Arc::new(tokio::sync::Mutex::new(VecDeque::new())),
            cache_max_entries: cfg.fallback.cache_max_entries,
            cache_ttl: Duration::from_secs(cfg.fallback.cache_ttl_s),
            cache_max_bytes: cfg.fallback.cache_max_bytes,
            cache_hits: AtomicU64::new(0),
            cache_misses: AtomicU64::new(0),
        }
    }

    pub async fn ranking(&self) -> RankingReport {
        self.ranking.read().await.clone()
    }

    pub async fn set_admin_override(&self, order: Option<Vec<BackendId>>) {
        *self.admin_override.write().await = order;
    }

    pub async fn reset_health(&self) {
        for h in self.health.values() {
            h.reset();
        }
    }

    pub async fn health_snapshot(&self) -> Vec<BackendHealth> {
        let now = Instant::now();
        let ranking = self.ranking().await;
        let mut out = Vec::new();
        for (id, h) in &self.health {
            let mut s = h.snapshot(id.as_str(), now);
            s.supports = crate::catalog::candidate(*id)
                .map(|c| {
                    [
                        Operation::Html,
                        Operation::Markdown,
                        Operation::Json,
                        Operation::Xml,
                        Operation::Render,
                        Operation::Extract,
                        Operation::Screenshot,
                    ]
                    .iter()
                    .filter(|op| c.caps.supports(**op))
                    .map(|op| op.as_str().to_string())
                    .collect()
                })
                .unwrap_or_default();
            s.benchmark_rank = ranking
                .global
                .iter()
                .position(|r| r.backend == id.as_str())
                .map(|p| p + 1);
            s.running = self.supervisor.is_running(*id).await;
            out.push(s);
        }
        out.sort_by(|a, b| a.backend.cmp(&b.backend));
        out
    }

    /// Candidate order for a request (§15 manual vs automatic). The ladder is
    /// benchmark-ranked (eligible first) but restricted to backends ENABLED in
    /// the config (only those have adapters). A disabled manual selection with
    /// no fallback allowed is a bad request.
    async fn candidate_order(&self, req: &RetrievalRequest) -> Vec<BackendId> {
        let ranking = self.ranking().await;
        let override_order = self.admin_override.read().await.clone();
        let ranked = if let Some(ov) = override_order {
            ov
        } else {
            ladder_for(&ranking, req.operation)
        };
        // ranked order restricted to enabled/installed backends; if the
        // (possibly admin-overridden) ranked list leaves nothing installed,
        // use every installed backend in global rank order so an
        // operator-enabled but unbenchmarked backend still works.
        let mut ladder: Vec<BackendId> = ranked
            .iter()
            .copied()
            .filter(|id| self.adapters.contains_key(id))
            .collect();
        if ladder.is_empty() {
            ladder = self.adapters.keys().copied().collect::<Vec<_>>();
            ladder.sort_by_key(|id| {
                ranking
                    .global
                    .iter()
                    .position(|r| r.backend == id.as_str())
                    .unwrap_or(usize::MAX)
            });
        }
        if req.backend.to_lowercase() == "auto" {
            ladder
        } else if let Some(id) = BackendId::parse(&req.backend) {
            // manual: selected backend first (only if enabled/installed), then
            // (if fallback allowed) the rest of the ladder
            if self.adapters.contains_key(&id) {
                let mut v = vec![id];
                if req.allow_fallback && self.fallback.enabled {
                    for b in ladder {
                        if b != id {
                            v.push(b);
                        }
                    }
                }
                v
            } else if req.allow_fallback && self.fallback.enabled && !ladder.is_empty() {
                ladder
            } else {
                vec![id] // will fail as "not installed"/bad request downstream
            }
        } else {
            ladder
        }
    }

    /// Cache key for a retrieval request (canonical target identity +
    /// operation + limits + backend selection).
    pub fn cache_key(req: &RetrievalRequest) -> String {
        format!(
            "{}|{}|{}|{}|{}",
            req.url,
            req.operation.as_str(),
            req.max_bytes,
            req.backend,
            req.allow_fallback
        )
    }

    pub fn cache_stats(&self) -> (u64, u64) {
        (
            self.cache_hits.load(Ordering::Relaxed),
            self.cache_misses.load(Ordering::Relaxed),
        )
    }

    async fn cache_get(&self, key: &str) -> Option<RetrievalResponse> {
        let mut cache = self.cache.write().await;
        if let Some(entry) = cache.get(key) {
            if Instant::now() < entry.expires {
                return Some(entry.response.clone());
            }
            cache.remove(key);
            let mut order = self.cache_order.lock().await;
            order.retain(|k| k != key);
        }
        None
    }

    async fn cache_put(&self, key: &str, resp: &RetrievalResponse) {
        if resp.bytes > self.cache_max_bytes {
            return;
        }
        let mut cache = self.cache.write().await;
        // evict if at capacity
        if !cache.contains_key(key) && cache.len() >= self.cache_max_entries {
            let mut order = self.cache_order.lock().await;
            while cache.len() >= self.cache_max_entries {
                if let Some(old) = order.pop_front() {
                    cache.remove(&old);
                } else {
                    break;
                }
            }
        }
        cache.insert(
            key.to_string(),
            CacheEntry {
                response: resp.clone(),
                expires: Instant::now() + self.cache_ttl,
            },
        );
        let mut order = self.cache_order.lock().await;
        order.retain(|k| k != key);
        order.push_back(key.to_string());
    }

    /// Execute one retrieval through the ladder. Singleflight dedupes
    /// identical concurrent requests (§10 duplicate-request protection).
    pub async fn fetch(
        self: &Arc<Self>,
        req: RetrievalRequest,
    ) -> Result<RetrievalResponse, GatewayError> {
        let key = format!(
            "{}|{}|{}|{}|{}",
            req.url,
            req.operation.as_str(),
            req.max_bytes,
            req.backend,
            req.allow_fallback
        );
        // singleflight: first caller runs, concurrent identical callers wait
        // on the same watch channel and share the result (§10 duplicate
        // protection).
        let existing_rx = {
            let mut inflight = self.inflight.lock().await;
            match inflight.get(&key) {
                Some(sender) => Some(sender.subscribe()),
                None => {
                    let (tx, _rx) = watch::channel(None);
                    inflight.insert(key.clone(), Arc::new(tx));
                    None
                }
            }
        };
        if let Some(mut rx) = existing_rx {
            let _ = rx.changed().await;
            let r = rx.borrow().clone();
            self.inflight.lock().await.remove(&key);
            return r
                .ok_or_else(|| GatewayError::Infrastructure {
                    backend: "gateway".into(),
                })?
                .map_err(GatewayError::BadRequest);
        }
        let this = self.clone();
        let req2 = req.clone();
        let key2 = key.clone();
        let handle = tokio::spawn(async move {
            let r = this.fetch_inner(req2).await;
            let stored = match &r {
                Ok(resp) => Ok(resp.clone()),
                Err(e) => Err(format!("{:?}", e.class())),
            };
            let sender = {
                let mut inflight = this.inflight.lock().await;
                inflight.remove(&key2).map(|s| (*s).clone())
            };
            if let Some(sender) = sender {
                let _ = sender.send(Some(stored));
            }
            r
        });
        handle.await.map_err(|_| GatewayError::Infrastructure {
            backend: "gateway".into(),
        })?
    }

    async fn fetch_inner(&self, req: RetrievalRequest) -> Result<RetrievalResponse, GatewayError> {
        // 1. destination policy at the network boundary (terminal on deny)
        let dest = self.policy.validate(&req.url).await?;
        let cache_key = Gateway::cache_key(&req);
        // 2. concurrency limit + global deadline (§10)
        let deadline = Deadline::new(Duration::from_secs(self.fallback.global_deadline_s));
        let _permit =
            tokio::time::timeout(deadline.remaining(), self.semaphore.clone().acquire_owned())
                .await
                .map_err(|_| GatewayError::Overloaded)?
                .map_err(|_| GatewayError::Overloaded)?;
        // Cache check (bounded TTL) — only after destination policy validation.
        if let Some(cached) = self.cache_get(&cache_key).await {
            self.cache_hits.fetch_add(1, Ordering::Relaxed);
            return Ok(cached);
        }
        self.cache_misses.fetch_add(1, Ordering::Relaxed);
        // 3. candidate ladder
        let order = self.candidate_order(&req).await;
        if order.is_empty() {
            return Err(GatewayError::BadRequest(
                "no eligible backend configured".into(),
            ));
        }
        let mut attempts: Vec<AttemptRecord> = Vec::new();
        let mut last_err: Option<GatewayError> = None;
        let max_attempts = if req.allow_fallback && self.fallback.enabled {
            self.fallback.max_attempts
        } else {
            1
        };
        for id in order.iter().take(max_attempts as usize) {
            let now = Instant::now();
            let Some(adapter) = self.adapters.get(id) else {
                attempts.push(AttemptRecord {
                    backend: id.as_str().into(),
                    outcome: "not installed".into(),
                    error_class: Some(crate::types::ErrorClass::Infrastructure),
                    elapsed_ms: 0,
                });
                continue;
            };
            if !adapter.caps().supports(req.operation) {
                let e = GatewayError::Unsupported {
                    backend: id.as_str().into(),
                    operation: req.operation.as_str().into(),
                };
                attempts.push(AttemptRecord {
                    backend: id.as_str().into(),
                    outcome: "unsupported operation".into(),
                    error_class: Some(e.class()),
                    elapsed_ms: 0,
                });
                last_err = Some(e);
                continue;
            }
            let tracker = &self.health[id];
            if !tracker.can_attempt(now) {
                attempts.push(AttemptRecord {
                    backend: id.as_str().into(),
                    outcome: "circuit open".into(),
                    error_class: Some(crate::types::ErrorClass::Infrastructure),
                    elapsed_ms: 0,
                });
                continue;
            }
            // supervisor: lazy start / bounded recovery (§12)
            if let Err(e) = self.supervisor.ensure_running(*id).await {
                tracker.record_failure(e.class(), format!("{:?}", e.class()), now);
                attempts.push(AttemptRecord {
                    backend: id.as_str().into(),
                    outcome: "start failed".into(),
                    error_class: Some(e.class()),
                    elapsed_ms: now.elapsed().as_millis(),
                });
                if e.class().terminal() {
                    return Err(e);
                }
                last_err = Some(e);
                continue;
            }
            let per_backend =
                Duration::from_secs(self.fallback.per_backend_timeout_s).min(deadline.remaining());
            let t0 = Instant::now();
            let r = tokio::time::timeout(
                per_backend,
                adapter.retrieve(&req, &dest, &self.policy, per_backend),
            )
            .await;
            match r {
                Ok(Ok(mut resp)) => {
                    tracker.record_success(t0.elapsed().as_millis(), now);
                    resp.attempts = attempts.clone();
                    resp.attempts.push(AttemptRecord {
                        backend: id.as_str().into(),
                        outcome: "success".into(),
                        error_class: None,
                        elapsed_ms: t0.elapsed().as_millis(),
                    });
                    self.cache_put(&cache_key, &resp).await;
                    return Ok(resp);
                }
                Ok(Err(e)) => {
                    tracker.record_failure(e.class(), format!("{:?}", e.class()), now);
                    attempts.push(AttemptRecord {
                        backend: id.as_str().into(),
                        outcome: "error".into(),
                        error_class: Some(e.class()),
                        elapsed_ms: t0.elapsed().as_millis(),
                    });
                    if e.class().terminal() {
                        return Err(e); // never circumvent destination outcomes
                    }
                    last_err = Some(e);
                }
                Err(_) => {
                    let e = GatewayError::Timeout {
                        backend: id.as_str().into(),
                    };
                    tracker.record_failure(e.class(), "timeout".into(), now);
                    attempts.push(AttemptRecord {
                        backend: id.as_str().into(),
                        outcome: "timeout".into(),
                        error_class: Some(e.class()),
                        elapsed_ms: t0.elapsed().as_millis(),
                    });
                    last_err = Some(e);
                }
            }
            if deadline.is_exhausted() {
                break;
            }
        }
        Err(last_err.unwrap_or(GatewayError::DeadlineExceeded))
    }

    pub fn breaker_state(&self, id: BackendId) -> BreakerState {
        self.health
            .get(&id)
            .map(|h| h.breaker_state())
            .unwrap_or(BreakerState::Closed)
    }
}
