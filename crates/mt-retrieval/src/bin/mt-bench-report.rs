//! mt-bench-report — E75 M4 analysis tool. Reads the VM campaign results
//! (`campaign.jsonl` + per-candidate `<cand>.jsonl` / `<cand>-recovery.jsonl`
//! produced by 05-integration/bench) and emits:
//!   <out>.ranking.json — the RankingReport (real rank() output, §8 weights)
//!   <out>.raw.json     — raw measurements, gate reasons, classifications,
//!                        and the weight-sensitivity check.
//! No fabricated measurements: everything is parsed from the result files;
//! absent data stays absent (None / empty).
//!
//! Usage: mt-bench-report <results_dir> <out_prefix>

use mt_retrieval::ranking::{rank, weight_sensitivity, RankingReport, RawMeasurements};
use mt_retrieval::types::BackendId;
use serde::Serialize;
use std::collections::HashMap;
use std::path::Path;

/// Bench case id -> retrieval operation (bench.py CASES).
fn case_op(case: &str) -> &'static str {
    match case {
        "static" | "long" | "redirect" | "concurrent4-static" => "html",
        "js" => "render",
        "json" => "json",
        "xml" => "xml",
        "extract" => "extract",
        "shot" => "screenshot",
        _ => "other",
    }
}

/// License / deployment disposition from the M2 source scan (CANDIDATES.md).
fn license_of(id: &str) -> &'static str {
    match id {
        "flaresolverr" => "MIT",
        "trawl" => "AGPL-3.0",
        "byparr" => "GPL-3.0",
        "solverr" => "GPL-3.0",
        "scrapling" => "BSD-3-Clause",
        "crawl4ai" => "Apache-2.0",
        "firecrawl" => "AGPL-3.0",
        "browserless" => "SSPL-1.0-or-commercial",
        "fastcrw" => "AGPL-3.0",
        _ => "unknown",
    }
}

fn classification(eligible: bool, has_data: bool, id: &str) -> &'static str {
    if !has_data {
        return "DEFERRED"; // not benchmarked on authorized hardware
    }
    if !eligible {
        return "REJECTED"; // failed a mandatory §8 gate (see gate_reason)
    }
    match license_of(id) {
        "MIT" | "BSD-3-Clause" | "Apache-2.0" => "APPROVED",
        _ => "APPROVED WITH RESTRICTIONS", // separate service only, never bundled
    }
}

fn parse_mem_mib(s: &str) -> Option<f64> {
    // "126.1MiB / 700MiB" or "59000kB"
    let first = s.split('/').next()?.trim();
    if let Some(num) = first.strip_suffix("MiB") {
        num.parse().ok()
    } else if let Some(num) = first.strip_suffix("GiB") {
        num.parse::<f64>().ok().map(|v| v * 1024.0)
    } else if let Some(num) = first.strip_suffix("kB") {
        num.parse::<f64>().ok().map(|v| v / 1024.0)
    } else {
        None
    }
}

fn parse_cpu_pct(s: &str) -> Option<f64> {
    s.trim_end_matches('%').parse().ok()
}

fn read_jsonl(path: &Path) -> Vec<serde_json::Value> {
    let Ok(raw) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    raw.lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect()
}

#[derive(Serialize)]
struct CandidateReport {
    candidate: String,
    license: &'static str,
    classification: String,
    measurements: RawMeasurements,
    bench_rc: Option<i64>,
    cold_start_s: Option<f64>,
    restart_s: Option<f64>,
    image_size: Option<String>,
    pull_s: Option<f64>,
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() != 3 {
        eprintln!("usage: mt-bench-report <results_dir> <out_prefix>");
        std::process::exit(2);
    }
    let dir = Path::new(&args[1]);
    let prefix = &args[2];

    let campaign = read_jsonl(&dir.join("campaign.jsonl"));
    let mut phase: HashMap<(String, String), serde_json::Value> = HashMap::new();
    for rec in &campaign {
        if let (Some(c), Some(p)) = (
            rec.get("candidate").and_then(|v| v.as_str()),
            rec.get("phase").and_then(|v| v.as_str()),
        ) {
            phase.insert((c.to_string(), p.to_string()), rec.clone());
        }
    }

    let mut measurements: Vec<RawMeasurements> = Vec::new();
    let mut reports: Vec<CandidateReport> = Vec::new();

    for id in BackendId::ALL {
        let name = id.as_str().to_string();
        let bench = read_jsonl(&dir.join(format!("{name}.jsonl")));
        let recovery = read_jsonl(&dir.join(format!("{name}-recovery.jsonl")));

        // aggregate warm records by operation
        let mut ok_by_op: HashMap<&'static str, Vec<bool>> = HashMap::new();
        let mut lat_by_op: HashMap<&'static str, Vec<f64>> = HashMap::new();
        let mut peak_ram: Option<f64> = None;
        let mut cpus: Vec<f64> = Vec::new();
        for rec in &bench {
            if rec.get("warm").and_then(|v| v.as_bool()) != Some(true) {
                continue;
            }
            let case = rec.get("case").and_then(|v| v.as_str()).unwrap_or("");
            let op = case_op(case);
            if op == "other" {
                continue;
            }
            ok_by_op
                .entry(op)
                .or_default()
                .push(rec.get("ok").and_then(|v| v.as_bool()).unwrap_or(false));
            if let Some(l) = rec.get("latency_ms").and_then(|v| v.as_f64()) {
                lat_by_op.entry(op).or_default().push(l);
            }
            if let Some(res) = rec.get("resources") {
                if let Some(m) = res
                    .get("mem")
                    .and_then(|v| v.as_str())
                    .and_then(parse_mem_mib)
                {
                    peak_ram = Some(peak_ram.map_or(m, |p| p.max(m)));
                }
                if let Some(c) = res
                    .get("cpu")
                    .and_then(|v| v.as_str())
                    .and_then(parse_cpu_pct)
                {
                    cpus.push(c);
                }
            }
        }
        // campaign-level final stats (docker stats after recovery probe)
        if let Some(stats) = phase
            .get(&(name.clone(), "final_stats".to_string()))
            .and_then(|r| r.get("stats"))
            .and_then(|v| v.as_str())
        {
            let mut parts = stats.split('|');
            if let Some(m) = parts.next().and_then(parse_mem_mib) {
                peak_ram = Some(peak_ram.map_or(m, |p| p.max(m)));
            }
            if let Some(c) = parts.next().and_then(parse_cpu_pct) {
                cpus.push(c);
            }
        }

        let mut success_rate = HashMap::new();
        let mut median_ms = HashMap::new();
        let mut p95_ms = HashMap::new();
        for (op, oks) in &ok_by_op {
            success_rate.insert(
                op.to_string(),
                oks.iter().map(|b| if *b { 1.0 } else { 0.0 }).sum::<f64>() / oks.len() as f64,
            );
        }
        for (op, lats) in &lat_by_op {
            let mut s = lats.clone();
            s.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
            let median = if s.is_empty() { 0.0 } else { s[s.len() / 2] };
            let p95 = s
                .get((s.len() as f64 * 0.95) as usize)
                .copied()
                .unwrap_or(*s.last().unwrap_or(&0.0));
            median_ms.insert(op.to_string(), median);
            p95_ms.insert(op.to_string(), p95);
        }

        let cold_start_s = phase
            .get(&(name.clone(), "start".to_string()))
            .and_then(|r| r.get("cold_start_s"))
            .and_then(|v| v.as_f64());
        let bench_rc = phase
            .get(&(name.clone(), "bench".to_string()))
            .and_then(|r| r.get("rc"))
            .and_then(|v| v.as_i64());
        let rec_phase = phase.get(&(name.clone(), "recovery".to_string()));
        let restart_s = rec_phase
            .and_then(|r| r.get("restart_s"))
            .and_then(|v| v.as_f64());
        let recovery_ok = rec_phase
            .and_then(|r| r.get("bench_rc"))
            .and_then(|v| v.as_i64())
            .map(|rc| {
                rc == 0
                    && recovery
                        .iter()
                        .any(|r| r.get("ok").and_then(|v| v.as_bool()) == Some(true))
            });
        let image_size = phase
            .get(&(name.clone(), "pull".to_string()))
            .and_then(|r| r.get("size"))
            .and_then(|v| v.as_str())
            .map(String::from);
        let pull_s = phase
            .get(&(name.clone(), "pull".to_string()))
            .and_then(|r| r.get("pull_s"))
            .and_then(|v| v.as_f64());

        // ---- §8 eligibility gates (before scoring) ----
        let has_data = bench
            .iter()
            .any(|r| r.get("warm").and_then(|v| v.as_bool()) == Some(true));
        let overall_ok: f64 = if success_rate.is_empty() {
            0.0
        } else {
            success_rate.values().sum::<f64>() / success_rate.len() as f64
        };
        let (eligible, gate_reason) = if !has_data {
            (
                false,
                Some("not benchmarked (no warm measurements recorded)".to_string()),
            )
        } else if overall_ok <= 0.0 {
            (
                false,
                Some("correctness gate: 0% success on owner-controlled fixtures".to_string()),
            )
        } else if bench_rc == Some(124) {
            (
                true,
                Some("benchmark hit the campaign time cap; partial data".to_string()),
            )
        } else {
            (true, None)
        };

        let m = RawMeasurements {
            candidate: name.clone(),
            success_rate,
            median_ms,
            p95_ms,
            peak_ram_mib: peak_ram,
            mean_cpu_pct: if cpus.is_empty() {
                None
            } else {
                Some(cpus.iter().sum::<f64>() / cpus.len() as f64)
            },
            cold_start_s,
            recovery_ok,
            restart_s,
            eligible,
            gate_reason: gate_reason.clone(),
        };
        let class = classification(m.eligible, has_data, &name);
        reports.push(CandidateReport {
            candidate: name.clone(),
            license: license_of(&name),
            classification: class.to_string(),
            measurements: m.clone(),
            bench_rc,
            cold_start_s,
            restart_s,
            image_size,
            pull_s,
        });
        measurements.push(m);
    }

    let source = format!("E75 M3 campaign results dir {}", dir.display());
    let report: RankingReport = rank(
        &measurements,
        mt_retrieval::ranking::Weights::default(),
        &source,
    );
    let sensitivity = weight_sensitivity(&measurements, &source);

    let ranking_json = match serde_json::to_string_pretty(&report) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("serialize ranking: {e}");
            std::process::exit(1);
        }
    };
    if let Err(e) = std::fs::write(format!("{prefix}.ranking.json"), ranking_json) {
        eprintln!("write ranking: {e}");
        std::process::exit(1);
    }

    #[derive(Serialize)]
    struct Out {
        source: String,
        sensitivity: Vec<(String, Vec<String>, Vec<String>)>,
        candidates: Vec<CandidateReport>,
    }
    let out = Out {
        source,
        sensitivity,
        candidates: reports,
    };
    let raw_json = match serde_json::to_string_pretty(&out) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("serialize raw: {e}");
            std::process::exit(1);
        }
    };
    if let Err(e) = std::fs::write(format!("{prefix}.raw.json"), raw_json) {
        eprintln!("write raw: {e}");
        std::process::exit(1);
    }

    for c in &out.candidates {
        println!(
            "{:12} class={:28} eligible={} score={:.1} succ={:.2} cold={:?} ram={:?}MiB",
            c.candidate,
            c.classification,
            c.measurements.eligible,
            report
                .global
                .iter()
                .find(|g| g.backend == c.candidate)
                .map(|g| g.score)
                .unwrap_or(0.0),
            if c.measurements.success_rate.is_empty() {
                0.0
            } else {
                c.measurements.success_rate.values().sum::<f64>()
                    / c.measurements.success_rate.len() as f64
            },
            c.cold_start_s,
            c.measurements.peak_ram_mib,
        );
    }
}
