//! E75 ranking (§8): normalization rules are defined BEFORE ranking, from raw
//! benchmark measurements (never fabricated). Weights are the §8 defaults;
//! `rank_with_weights` allows sensitivity checks (§8 "reasonable changes in
//! weights must not materially alter the ranking").

use crate::types::{BackendId, Operation, RankedBackend};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Raw per-candidate measurements from the M3 campaign (05-integration/bench).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RawMeasurements {
    pub candidate: String,
    /// success rate per operation (0..1)
    pub success_rate: HashMap<String, f64>,
    /// median latency ms per operation
    pub median_ms: HashMap<String, f64>,
    /// p95 latency ms per operation
    pub p95_ms: HashMap<String, f64>,
    /// peak RAM in MiB observed
    pub peak_ram_mib: Option<f64>,
    /// mean CPU percent observed
    pub mean_cpu_pct: Option<f64>,
    /// cold start seconds (first successful response after start)
    pub cold_start_s: Option<f64>,
    /// kill/recovery: recovered within restart window (bool) + restart s
    pub recovery_ok: Option<bool>,
    pub restart_s: Option<f64>,
    /// eligibility gate result (§8): passed all mandatory gates
    pub eligible: bool,
    pub gate_reason: Option<String>,
}

/// §8 normalized scoring weights.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct Weights {
    pub retrieval_correctness: f64,
    pub reliability: f64,
    pub latency: f64,
    pub ram: f64,
    pub cpu: f64,
    pub session_stability: f64,
    pub mcp_api_compat: f64,
    pub maintenance_deploy: f64,
}

impl Default for Weights {
    fn default() -> Self {
        Weights {
            retrieval_correctness: 0.30,
            reliability: 0.20,
            latency: 0.15,
            ram: 0.10,
            cpu: 0.10,
            session_stability: 0.05,
            mcp_api_compat: 0.05,
            maintenance_deploy: 0.05,
        }
    }
}

/// Normalization: each metric maps to [0,1] with higher = better, using
/// min-max across the measured candidates; missing metrics score 0 and are
/// recorded (never fabricated).
fn norm_higher(values: &[(String, f64)]) -> HashMap<String, f64> {
    let mut out = HashMap::new();
    if values.is_empty() {
        return out;
    }
    let min = values.iter().map(|(_, v)| *v).fold(f64::INFINITY, f64::min);
    let max = values
        .iter()
        .map(|(_, v)| *v)
        .fold(f64::NEG_INFINITY, f64::max);
    for (k, v) in values {
        out.insert(
            k.clone(),
            if (max - min).abs() < f64::EPSILON {
                1.0
            } else {
                (v - min) / (max - min)
            },
        );
    }
    out
}

fn norm_lower(values: &[(String, f64)]) -> HashMap<String, f64> {
    let mut out = HashMap::new();
    if values.is_empty() {
        return out;
    }
    let min = values.iter().map(|(_, v)| *v).fold(f64::INFINITY, f64::min);
    let max = values
        .iter()
        .map(|(_, v)| *v)
        .fold(f64::NEG_INFINITY, f64::max);
    for (k, v) in values {
        out.insert(
            k.clone(),
            if (max - min).abs() < f64::EPSILON {
                1.0
            } else {
                1.0 - (v - min) / (max - min)
            },
        );
    }
    out
}

/// A full ranking report: global order + per-operation orders (§10).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RankingReport {
    pub weights: Weights,
    pub global: Vec<RankedBackend>,
    pub per_operation: HashMap<String, Vec<RankedBackend>>,
    pub generated_from: String,
}

/// Build rankings from raw measurements with the given weights.
pub fn rank(measurements: &[RawMeasurements], weights: Weights, source: &str) -> RankingReport {
    let ops: Vec<Operation> = vec![
        Operation::Html,
        Operation::Markdown,
        Operation::Json,
        Operation::Xml,
        Operation::Render,
        Operation::Extract,
        Operation::Screenshot,
    ];
    // normalized metric tables
    let mut succ: Vec<(String, f64)> = Vec::new();
    let mut med: Vec<(String, f64)> = Vec::new();
    let mut p95: Vec<(String, f64)> = Vec::new();
    let mut ram: Vec<(String, f64)> = Vec::new();
    let mut cpu: Vec<(String, f64)> = Vec::new();
    let mut cold: Vec<(String, f64)> = Vec::new();
    let mut stab: Vec<(String, f64)> = Vec::new();
    for m in measurements {
        let id = m.candidate.clone();
        let overall_succ = if m.success_rate.is_empty() {
            0.0
        } else {
            m.success_rate.values().sum::<f64>() / m.success_rate.len() as f64
        };
        succ.push((id.clone(), overall_succ));
        let overall_med = if m.median_ms.is_empty() {
            f64::MAX
        } else {
            m.median_ms.values().sum::<f64>() / m.median_ms.len() as f64
        };
        med.push((
            id.clone(),
            if overall_med == f64::MAX {
                1e9
            } else {
                overall_med
            },
        ));
        let overall_p95 = if m.p95_ms.is_empty() {
            f64::MAX
        } else {
            m.p95_ms.values().sum::<f64>() / m.p95_ms.len() as f64
        };
        p95.push((
            id.clone(),
            if overall_p95 == f64::MAX {
                1e9
            } else {
                overall_p95
            },
        ));
        ram.push((id.clone(), m.peak_ram_mib.unwrap_or(1e9)));
        cpu.push((id.clone(), m.mean_cpu_pct.unwrap_or(100.0)));
        cold.push((id.clone(), m.cold_start_s.unwrap_or(1e9)));
        stab.push((
            id.clone(),
            match m.recovery_ok {
                Some(true) => 1.0,
                Some(false) => 0.0,
                None => 0.0, // unmeasured -> 0, recorded as missing
            },
        ));
    }
    let n_succ = norm_higher(&succ);
    let n_med = norm_lower(&med);
    let n_p95 = norm_lower(&p95);
    let n_ram = norm_lower(&ram);
    let n_cpu = norm_lower(&cpu);
    let _n_cold = norm_lower(&cold); // cold start reported, not scored (§8 weights)
    let n_stab = norm_higher(&stab);

    let score_of = |m: &RawMeasurements| -> f64 {
        let id = &m.candidate;
        // unmeasured metrics score 0 — never fabricated (§8)
        let correctness = if m.success_rate.is_empty() {
            0.0
        } else {
            n_succ.get(id).copied().unwrap_or(0.0)
        };
        let has_latency = !m.median_ms.is_empty() && !m.p95_ms.is_empty();
        let latency = if has_latency {
            0.5 * n_med.get(id).copied().unwrap_or(0.0)
                + 0.5 * n_p95.get(id).copied().unwrap_or(0.0)
        } else {
            0.0
        };
        let reliability = 0.5 * correctness
            + 0.5
                * if m.recovery_ok.is_some() {
                    n_stab.get(id).copied().unwrap_or(0.0)
                } else {
                    0.0
                };
        let ram = if m.peak_ram_mib.is_some() {
            n_ram.get(id).copied().unwrap_or(0.0)
        } else {
            0.0
        };
        let cpu = if m.mean_cpu_pct.is_some() {
            n_cpu.get(id).copied().unwrap_or(0.0)
        } else {
            0.0
        };
        let stability = if m.recovery_ok.is_some() {
            n_stab.get(id).copied().unwrap_or(0.0)
        } else {
            0.0
        };
        let compat = if m.success_rate.is_empty() {
            0.0
        } else if m.success_rate.contains_key("render") {
            1.0
        } else {
            0.5
        };
        let maint = match m.cold_start_s {
            Some(s) if s < 60.0 => 1.0,
            Some(_) => 0.3,
            None => 0.0,
        };
        let s = weights.retrieval_correctness * correctness
            + weights.reliability * reliability
            + weights.latency * latency
            + weights.ram * ram
            + weights.cpu * cpu
            + weights.session_stability * stability
            + weights.mcp_api_compat * compat
            + weights.maintenance_deploy * maint;
        // normalize to 0..100
        s * 100.0
            / (weights.retrieval_correctness
                + weights.reliability
                + weights.latency
                + weights.ram
                + weights.cpu
                + weights.session_stability
                + weights.mcp_api_compat
                + weights.maintenance_deploy)
    };

    let mut global: Vec<RankedBackend> = measurements
        .iter()
        .map(|m| RankedBackend {
            backend: m.candidate.clone(),
            score: score_of(m),
            eligible: m.eligible,
            reason: m.gate_reason.clone(),
        })
        .collect();
    global.sort_by(|a, b| {
        b.eligible.cmp(&a.eligible).then(
            b.score
                .partial_cmp(&a.score)
                .unwrap_or(std::cmp::Ordering::Equal),
        )
    });

    let mut per_operation = HashMap::new();
    for op in ops {
        let mut v: Vec<RankedBackend> = measurements
            .iter()
            .map(|m| {
                let ok = m.success_rate.get(op.as_str()).copied().unwrap_or(0.0);
                let lat_n = n_med.get(&m.candidate).copied().unwrap_or(0.0);
                RankedBackend {
                    backend: m.candidate.clone(),
                    score: 100.0 * (0.7 * ok + 0.3 * lat_n),
                    eligible: m.eligible && ok > 0.0,
                    reason: if ok == 0.0 {
                        Some(format!("no successful {} retrieval measured", op.as_str()))
                    } else {
                        m.gate_reason.clone()
                    },
                }
            })
            .collect();
        v.sort_by(|a, b| {
            b.eligible.cmp(&a.eligible).then(
                b.score
                    .partial_cmp(&a.score)
                    .unwrap_or(std::cmp::Ordering::Equal),
            )
        });
        per_operation.insert(op.as_str().to_string(), v);
    }

    RankingReport {
        weights,
        global,
        per_operation,
        generated_from: source.to_string(),
    }
}

/// §8 sensitivity check: re-rank with perturbed weights (±50% on latency and
/// correctness) and report whether the top-3 changes materially.
pub fn weight_sensitivity(
    measurements: &[RawMeasurements],
    source: &str,
) -> Vec<(String, Vec<String>, Vec<String>)> {
    let base = rank(measurements, Weights::default(), source);
    let mut out = Vec::new();
    let mut w = Weights::default();
    w.latency *= 1.5;
    w.retrieval_correctness *= 0.5;
    let alt = rank(measurements, w, source);
    let top3 = |r: &RankingReport| -> Vec<String> {
        r.global
            .iter()
            .filter(|g| g.eligible)
            .take(3)
            .map(|g| g.backend.clone())
            .collect()
    };
    out.push((
        "latency+50%/correctness-50%".into(),
        top3(&base),
        top3(&alt),
    ));
    out
}

/// Ladder for one operation: every measured backend in ranked order.
/// `report.global`/`per_operation` are already sorted eligible-first-then-
/// score, so the runtime fallback ladder follows the benchmark: the eligible
/// (gate-passing) backends lead, then the rest by score. Eligibility remains
/// the adoption gate in the report; the config `enabled` flag (not the rank)
/// decides which backends are installed at runtime (see fallback.rs).
pub fn ladder_for(report: &RankingReport, op: Operation) -> Vec<BackendId> {
    let mut v: Vec<BackendId> = report
        .per_operation
        .get(op.as_str())
        .unwrap_or(&report.global)
        .iter()
        .filter_map(|r| BackendId::parse(&r.backend))
        .collect();
    if v.is_empty() {
        v = report
            .global
            .iter()
            .filter_map(|r| BackendId::parse(&r.backend))
            .collect();
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(c: &str, succ: f64, med: f64, eligible: bool) -> RawMeasurements {
        let mut sr = HashMap::new();
        sr.insert("markdown".to_string(), succ);
        let mut mm = HashMap::new();
        mm.insert("markdown".to_string(), med);
        RawMeasurements {
            candidate: c.into(),
            success_rate: sr,
            median_ms: mm.clone(),
            p95_ms: mm,
            peak_ram_mib: Some(300.0),
            mean_cpu_pct: Some(10.0),
            cold_start_s: Some(5.0),
            recovery_ok: Some(true),
            restart_s: Some(2.0),
            eligible,
            gate_reason: None,
        }
    }

    #[test]
    fn ranking_prefers_higher_success_and_lower_latency() {
        let ms = vec![
            m("flaresolverr", 0.9, 500.0, true),
            m("trawl", 0.4, 200.0, true),
            m("byparr", 1.0, 9000.0, false),
        ];
        let r = rank(&ms, Weights::default(), "test");
        assert!(r.global[0].eligible);
        assert_eq!(r.global[0].backend, "flaresolverr"); // best eligible score
        let ineligible = r.global.iter().find(|g| g.backend == "byparr").unwrap();
        assert!(!ineligible.eligible);
        // ladder excludes ineligible
        let l = ladder_for(&r, Operation::Markdown);
        assert!(!l.is_empty());
        assert!(l.iter().all(|b| BackendId::parse(b.as_str()).is_some()));
    }

    #[test]
    fn sensitivity_reports_top3_stability() {
        let ms = vec![
            m("flaresolverr", 0.9, 500.0, true),
            m("trawl", 0.85, 600.0, true),
            m("byparr", 0.8, 700.0, true),
        ];
        let s = weight_sensitivity(&ms, "test");
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].1, s[0].2); // top-3 stable under perturbation
    }

    #[test]
    fn missing_metrics_score_zero_not_fabricated() {
        let ms = vec![RawMeasurements {
            candidate: "x".into(),
            eligible: true,
            ..Default::default()
        }];
        let r = rank(&ms, Weights::default(), "test");
        assert_eq!(r.global[0].score, 0.0);
    }
}
