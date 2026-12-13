//! E75 dynamic backend health (§11): EWMA latency with conservative smoothing,
//! minimum sample sizes and hysteresis. The benchmark-derived baseline ranking
//! is NEVER reordered by single requests; health only gates eligibility
//! (circuit breaker). An authenticated admin can inspect/reset/override.

use crate::types::{BackendHealth, ErrorClass};
use serde::{Deserialize, Serialize};
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BreakerState {
    Closed,
    Open,
    HalfOpen,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HealthConfig {
    /// EWMA smoothing factor (0,1]; smaller = more conservative.
    #[serde(default = "default_ewma")]
    pub ewma_alpha: f64,
    /// Minimum successful samples before a HalfOpen probe is promoted.
    #[serde(default = "default_min_samples")]
    pub min_samples: u32,
    /// Consecutive failures that open the breaker.
    #[serde(default = "default_open_after")]
    pub open_after_failures: u32,
    /// Cooldown before a HalfOpen recovery probe is allowed.
    #[serde(default = "default_cooldown_s")]
    pub cooldown: Duration,
    /// Successes in HalfOpen needed to close again.
    #[serde(default = "default_close_after")]
    pub close_after_successes: u32,
}

fn default_ewma() -> f64 {
    0.2
}
fn default_min_samples() -> u32 {
    3
}
fn default_open_after() -> u32 {
    3
}
fn default_close_after() -> u32 {
    2
}
fn default_cooldown_s() -> Duration {
    Duration::from_secs(30)
}

impl Default for HealthConfig {
    fn default() -> Self {
        HealthConfig {
            ewma_alpha: default_ewma(),
            min_samples: default_min_samples(),
            open_after_failures: default_open_after(),
            cooldown: default_cooldown_s(),
            close_after_successes: default_close_after(),
        }
    }
}

#[derive(Debug)]
pub struct BackendHealthTracker {
    cfg: HealthConfig,
    state: Mutex<TrackerInner>,
}

#[derive(Debug)]
struct TrackerInner {
    successes: u32,
    failures: u32,
    ewma_ms: Option<f64>,
    samples: u32,
    last_success: Option<Instant>,
    last_error: Option<String>,
    last_error_class: Option<ErrorClass>,
    consecutive_failures: u32,
    breaker: BreakerState,
    opened_at: Option<Instant>,
    half_open_successes: u32,
}

impl BackendHealthTracker {
    pub fn new(cfg: HealthConfig) -> Self {
        BackendHealthTracker {
            cfg,
            state: Mutex::new(TrackerInner {
                successes: 0,
                failures: 0,
                ewma_ms: None,
                samples: 0,
                last_success: None,
                last_error: None,
                last_error_class: None,
                consecutive_failures: 0,
                breaker: BreakerState::Closed,
                opened_at: None,
                half_open_successes: 0,
            }),
        }
    }

    /// May this backend be attempted right now? (§11 hysteresis + cooldown).
    pub fn can_attempt(&self, now: Instant) -> bool {
        let inner = self.state.lock().unwrap_or_else(|e| e.into_inner());
        match inner.breaker {
            BreakerState::Closed => true,
            BreakerState::Open => {
                let opened = inner.opened_at.unwrap_or(now);
                if now.duration_since(opened) >= self.cfg.cooldown {
                    drop(inner);
                    let mut inner = self.state.lock().unwrap_or_else(|e| e.into_inner());
                    if inner.breaker == BreakerState::Open {
                        inner.breaker = BreakerState::HalfOpen;
                        inner.half_open_successes = 0;
                    }
                    true
                } else {
                    false
                }
            }
            BreakerState::HalfOpen => true, // bounded recovery probe
        }
    }

    pub fn record_success(&self, latency_ms: u128, now: Instant) {
        let mut inner = self.state.lock().unwrap_or_else(|e| e.into_inner());
        inner.successes += 1;
        inner.samples += 1;
        inner.consecutive_failures = 0;
        let x = latency_ms as f64;
        inner.ewma_ms = Some(match inner.ewma_ms {
            None => x,
            Some(e) => self.cfg.ewma_alpha * x + (1.0 - self.cfg.ewma_alpha) * e,
        });
        inner.last_success = Some(now);
        if inner.breaker == BreakerState::HalfOpen {
            inner.half_open_successes += 1;
            if inner.half_open_successes >= self.cfg.close_after_successes
                && inner.samples >= self.cfg.min_samples
            {
                inner.breaker = BreakerState::Closed;
            }
        } else if inner.breaker == BreakerState::Open {
            inner.breaker = BreakerState::Closed; // cooldown probe succeeded
        }
    }

    pub fn record_failure(&self, class: ErrorClass, msg: String, now: Instant) {
        let mut inner = self.state.lock().unwrap_or_else(|e| e.into_inner());
        inner.failures += 1;
        inner.samples += 1;
        inner.consecutive_failures += 1;
        inner.last_error = Some(msg);
        inner.last_error_class = Some(class);
        if inner.breaker == BreakerState::HalfOpen
            || inner.consecutive_failures >= self.cfg.open_after_failures
        {
            inner.breaker = BreakerState::Open;
            inner.opened_at = Some(now);
        }
    }

    pub fn breaker_state(&self) -> BreakerState {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).breaker
    }

    /// Admin reset (§11): back to a clean closed state, samples preserved.
    pub fn reset(&self) {
        let mut inner = self.state.lock().unwrap_or_else(|e| e.into_inner());
        inner.breaker = BreakerState::Closed;
        inner.consecutive_failures = 0;
        inner.opened_at = None;
        inner.half_open_successes = 0;
    }

    pub fn snapshot(&self, backend: &str, now: Instant) -> BackendHealth {
        let inner = self.state.lock().unwrap_or_else(|e| e.into_inner());
        BackendHealth {
            backend: backend.to_string(),
            state: format!("{:?}", inner.breaker).to_lowercase(),
            recent_successes: inner.successes,
            recent_failures: inner.failures,
            ewma_latency_ms: inner.ewma_ms,
            last_success_age_s: inner.last_success.map(|t| now.duration_since(t).as_secs()),
            last_error: inner.last_error.clone(),
            last_error_class: inner.last_error_class,
            consecutive_failures: inner.consecutive_failures,
            cooldown_until_age_s: match (inner.breaker, inner.opened_at) {
                (BreakerState::Open, Some(t)) => Some(
                    self.cfg
                        .cooldown
                        .saturating_sub(now.duration_since(t))
                        .as_secs(),
                ),
                _ => None,
            },
            installed: true,
            running: true,
            supports: Vec::new(),
            benchmark_rank: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn breaker_opens_after_threshold_and_recovers_with_hysteresis() {
        let cfg = HealthConfig::default();
        let t = BackendHealthTracker::new(cfg);
        let now = Instant::now();
        assert!(t.can_attempt(now));
        for i in 0..3 {
            t.record_failure(
                ErrorClass::Infrastructure,
                "down".into(),
                now + Duration::from_secs(i),
            );
        }
        assert_eq!(t.breaker_state(), BreakerState::Open);
        assert!(!t.can_attempt(now + Duration::from_secs(3))); // inside cooldown
                                                               // opened_at = now+2s (last failure); cooldown 30s -> probe allowed at now+33s
        assert!(t.can_attempt(now + Duration::from_secs(33))); // cooldown over -> half-open probe
        t.record_success(100, now + Duration::from_secs(34));
        // one success is not enough to close (close_after=2, min_samples=3)
        assert_eq!(t.breaker_state(), BreakerState::HalfOpen);
        t.record_success(120, now + Duration::from_secs(35));
        t.record_success(90, now + Duration::from_secs(36));
        assert_eq!(t.breaker_state(), BreakerState::Closed);
    }

    #[test]
    fn ewma_smoothing_and_reset() {
        let t = BackendHealthTracker::new(HealthConfig::default());
        let now = Instant::now();
        t.record_success(100, now);
        t.record_success(200, now);
        let s = t.snapshot("x", now);
        assert!(s.ewma_latency_ms.unwrap() > 100.0 && s.ewma_latency_ms.unwrap() < 200.0);
        t.record_failure(ErrorClass::Timeout, "t".into(), now);
        assert_eq!(
            t.snapshot("x", now).last_error_class,
            Some(ErrorClass::Timeout)
        );
        t.reset();
        assert_eq!(t.breaker_state(), BreakerState::Closed);
    }
}
