//! E71 native benchmark harness (experimental; NOT production).
//! Measures Zstandard (native levels) and LZ4 (lz4_flex block) at real
//! mt-bond DATA-block sizes around MAX_PAYLOAD = 16 KiB. Ratios/latency/
//! goodput model only — no tunnel involved. Output: CSV + stdout summary.

use std::time::{Duration, Instant};

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        let mut s = self.0;
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        self.0 = s;
        s
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

fn text(n: usize, seed: u64) -> Vec<u8> {
    const WORDS: &[&str] = &[
        "the",
        "quick",
        "brown",
        "fox",
        "jumps",
        "over",
        "lazy",
        "dog",
        "tunnel",
        "packet",
        "stream",
        "carrier",
        "session",
        "daemon",
        "proxy",
        "buffer",
        "throughput",
        "latency",
        "bonded",
        "merge",
    ];
    let mut rng = Rng(seed);
    let mut out = Vec::with_capacity(n + 16);
    while out.len() < n {
        out.extend_from_slice(WORDS[rng.below(WORDS.len())].as_bytes());
        out.push(b' ');
        if rng.below(12) == 0 {
            out.push(b'.');
            out.push(b' ');
        }
    }
    out.truncate(n);
    out
}

fn json(n: usize, seed: u64) -> Vec<u8> {
    let mut rng = Rng(seed);
    let mut out = Vec::with_capacity(n + 128);
    let mut i = 0u64;
    while out.len() < n {
        let line = format!(
            "{{\"id\":{},\"host\":\"svc-{}.internal\",\"path\":\"/api/v2/items\",\"status\":{},\"bytes\":{},\"ms\":{}}}\n",
            i,
            rng.below(400),
            [200, 200, 200, 404][rng.below(4)],
            rng.below(90000),
            rng.below(90000) as f64 / 100.0
        );
        out.extend_from_slice(line.as_bytes());
        i += 1;
    }
    out.truncate(n);
    out
}

fn random_bytes(n: usize, seed: u64) -> Vec<u8> {
    let mut rng = Rng(seed);
    let mut out = Vec::with_capacity(n + 8);
    while out.len() < n {
        out.extend_from_slice(&rng.next().to_le_bytes());
    }
    out.truncate(n);
    out
}

fn mixed(n: usize, seed: u64) -> Vec<u8> {
    let mut out = Vec::with_capacity(n);
    let t = text(4096, seed);
    let r = random_bytes(4096, seed + 1);
    let mut first = true;
    while out.len() < n {
        let chunk = if first { &t } else { &r };
        let take = chunk.len().min(n - out.len());
        out.extend_from_slice(&chunk[..take]);
        first = !first;
    }
    out
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    v[v.len() / 2]
}

/// Time `f` adaptively: 1 warmup + 1 probe to size the repeat count
/// (target ~250 ms of samples, clamp 2..=400), median reported.
fn timed_vec<F: FnMut() -> Vec<u8>>(f: &mut F) -> (Vec<u8>, f64) {
    let _ = f();
    let t0 = Instant::now();
    let mut last = f();
    let est = t0.elapsed();
    let target = Duration::from_millis(250);
    let reps: usize = if est.is_zero() {
        400
    } else {
        ((target.as_nanos() / est.as_nanos().max(1) as u128).clamp(2, 400)) as usize
    };
    let mut samples = Vec::with_capacity(reps);
    for _ in 0..reps {
        let s = Instant::now();
        last = f();
        samples.push(s.elapsed().as_secs_f64());
    }
    (last, median(samples))
}

struct Row {
    codec: String,
    strength: String,
    workload: String,
    block: usize,
    ratio: f64,
    comp_mb_s: f64,
    decomp_mb_s: f64,
    comp_us: f64,
    decomp_us: f64,
    vs_raw_15: f64,
    vs_raw_100: f64,
}

#[allow(clippy::too_many_arguments)] // benchmark harness row builder
fn mkrow(
    codec: &str,
    strength: String,
    workload: &str,
    block: usize,
    n: f64,
    enc: usize,
    comp_s: f64,
    dec_s: f64,
) -> Row {
    let ratio = enc as f64 / n;
    let vs = |mbps: f64| -> f64 {
        let total = comp_s + enc as f64 * 8.0 / (mbps * 1e6);
        let raw = n * 8.0 / (mbps * 1e6);
        100.0 * (total - raw) / raw
    };
    Row {
        codec: codec.to_string(),
        strength,
        workload: workload.to_string(),
        block,
        ratio,
        comp_mb_s: n / 1048576.0 / comp_s,
        decomp_mb_s: n / 1048576.0 / dec_s,
        comp_us: comp_s * 1e6,
        decomp_us: dec_s * 1e6,
        vs_raw_15: vs(1.5),
        vs_raw_100: vs(100.0),
    }
}

fn main() {
    let out_path = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "results-native.csv".into());
    let sizes = [1024usize, 4096, 16384, 65536];
    let mut rows: Vec<Row> = Vec::new();

    for &size in &sizes {
        let workloads: Vec<(&str, Vec<u8>)> = vec![
            ("text", text(size, 7001)),
            ("json", json(size, 7002)),
            ("random", random_bytes(size, 7003)),
            ("mixed", mixed(size, 7004)),
        ];
        for (wname, data) in &workloads {
            let n = data.len() as f64;
            for level in [1i32, 3, 7, 10, 13, 16, 19] {
                let mut c = || zstd::bulk::compress(data, level).unwrap();
                let (compressed, comp_s) = timed_vec(&mut c);
                let mut d = || zstd::bulk::decompress(&compressed, 256 * 1024).unwrap();
                let (back, dec_s) = timed_vec(&mut d);
                assert_eq!(&back, data, "zstd roundtrip {level} {wname} {size}");
                rows.push(mkrow(
                    "zstd",
                    level.to_string(),
                    wname,
                    size,
                    n,
                    compressed.len(),
                    comp_s,
                    dec_s,
                ));
            }
            {
                let mut c = || lz4_flex::block::compress_prepend_size(data);
                let (compressed, comp_s) = timed_vec(&mut c);
                let mut d = || lz4_flex::block::decompress_size_prepended(&compressed).unwrap();
                let (back, dec_s) = timed_vec(&mut d);
                assert_eq!(&back, data, "lz4 roundtrip {wname} {size}");
                rows.push(mkrow(
                    "lz4_flex_block",
                    "default".into(),
                    wname,
                    size,
                    n,
                    compressed.len(),
                    comp_s,
                    dec_s,
                ));
            }
        }
        println!("size {size} done ({} rows so far)", rows.len());
    }

    let mut csv = String::from("codec,strength,workload,block_bytes,ratio,compress_mb_s,decompress_mb_s,comp_us_per_block,decomp_us_per_block,vs_raw_1_5mbps_pct,vs_raw_100mbps_pct\n");
    for r in &rows {
        csv.push_str(&format!(
            "{},{},{},{},{:.4},{:.2},{:.2},{:.2},{:.2},{:+.2},{:+.2}\n",
            r.codec,
            r.strength,
            r.workload,
            r.block,
            r.ratio,
            r.comp_mb_s,
            r.decomp_mb_s,
            r.comp_us,
            r.decomp_us,
            r.vs_raw_15,
            r.vs_raw_100
        ));
    }
    std::fs::write(&out_path, csv).unwrap();
    println!("wrote {out_path} ({} rows)", rows.len());

    for wname in ["text", "json", "random", "mixed"] {
        let cand: Vec<&Row> = rows
            .iter()
            .filter(|r| r.workload == wname && r.block == 16384)
            .collect();
        if let Some(best) = cand
            .iter()
            .min_by(|a, b| a.vs_raw_15.partial_cmp(&b.vs_raw_15).unwrap())
        {
            println!(
                "16KiB {wname:7} best@1.5Mbps: {}@{} ratio={:.3} comp={:.1}MB/s decomp={:.1}MB/s vs_raw={:+.1}%",
                best.codec, best.strength, best.ratio, best.comp_mb_s, best.decomp_mb_s, best.vs_raw_15
            );
        }
        if let Some(best) = cand
            .iter()
            .min_by(|a, b| a.vs_raw_100.partial_cmp(&b.vs_raw_100).unwrap())
        {
            println!(
                "16KiB {wname:7} best@100Mbps: {}@{} ratio={:.3} comp={:.1}MB/s vs_raw={:+.1}%",
                best.codec, best.strength, best.ratio, best.comp_mb_s, best.vs_raw_100
            );
        }
    }
}
