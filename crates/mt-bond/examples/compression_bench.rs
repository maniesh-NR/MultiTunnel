//! E72 Track C: production-path compression benchmark.
//! Exercises the exact mt-bond encode_block/decode_block path used at
//! stream-bond admission/delivery. CSV output on stdout.
//! Run: cargo run --release -p mt-bond --example compression_bench
use std::hint::black_box;
use std::time::Instant;

use mt_bond::compression::{decode_block, encode_block, CodecKind, DirCfg};

fn text_payload(n: usize) -> Vec<u8> {
    let words: &[&[u8]] = &[
        b"the", b"quick", b"brown", b"fox", b"tunnel", b"packet", b"stream", b"bonding",
    ];
    let mut out = Vec::with_capacity(n);
    let mut i = 0usize;
    while out.len() < n {
        out.extend_from_slice(words[i % words.len()]);
        out.push(b' ');
        i += 1;
    }
    out.truncate(n);
    out
}

fn random_payload(n: usize, seed: u64) -> Vec<u8> {
    let mut s = seed | 1;
    let mut out = Vec::with_capacity(n);
    while out.len() < n {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        out.extend_from_slice(&s.to_le_bytes());
    }
    out.truncate(n);
    out
}

fn semi_payload(n: usize) -> Vec<u8> {
    // Text runs interleaved with incompressible runs (proxy-ish mix).
    let mut out = Vec::new();
    let mut seed = 7u64;
    while out.len() < n {
        let take = 512usize.min(n - out.len());
        if (out.len() / 512) % 2 == 0 {
            out.extend_from_slice(&text_payload(take));
        } else {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            out.extend_from_slice(&random_payload(take, seed));
        }
    }
    out.truncate(n);
    out
}

fn dict_payload(n: usize, seed: u64) -> Vec<u8> {
    // Varied-vocabulary text: 512 pseudo-words chosen by xorshift —
    // higher codec levels have real matches to work with.
    let mut words: Vec<Vec<u8>> = Vec::new();
    let mut s0 = seed | 1;
    for _ in 0..512 {
        let len = 3 + (s0 % 9) as usize;
        let mut w = Vec::new();
        for _ in 0..len {
            s0 ^= s0 << 13;
            s0 ^= s0 >> 7;
            s0 ^= s0 << 17;
            w.push(b'a' + (s0 % 26) as u8);
        }
        words.push(w);
    }
    let mut s = seed ^ 0x9E3779B97F4A7C15;
    let mut out = Vec::with_capacity(n);
    while out.len() < n {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        out.extend_from_slice(&words[(s % 512) as usize]);
        out.push(b' ');
    }
    out.truncate(n);
    out
}

fn jsonish_payload(n: usize) -> Vec<u8> {
    let mut s = 0x1234567u64;
    let mut out = Vec::with_capacity(n);
    let mut i = 0u64;
    while out.len() < n {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        out.extend_from_slice(
            format!(
                "{{\"id\":{},\"user\":\"user{}\",\"action\":\"{}\",\"bytes\":{},\"ok\":{},\"path\":\"/api/v2/items/{}\"}}",
                i * 7919 % 100000,
                s % 5000,
                ["read", "write", "fetch", "store", "sync"][((s >> 8) % 5) as usize],
                s % 65536,
                !s.is_multiple_of(3),
                s % 997,
            )
            .as_bytes(),
        );
        i += 1;
    }
    out.truncate(n);
    out
}

fn workloads(n: usize) -> Vec<(&'static str, Vec<u8>)> {
    vec![
        ("text", text_payload(n)),
        ("zeros", vec![0u8; n]),
        ("semi", semi_payload(n)),
        ("random", random_payload(n, 42)),
        ("dict", dict_payload(n, 99)),
        ("json", jsonish_payload(n)),
    ]
}

fn main() {
    println!(
        "workload,size,codec,level,encoded,ratio_pct,enc_us,dec_us,enc_mib_s,dec_mib_s,stored"
    );
    for &size in &[1024usize, 4096, 16384] {
        let reps = match size {
            1024 => 3000,
            4096 => 800,
            _ => 250,
        };
        for (wname, payload) in workloads(size) {
            for (codec, levels) in [
                (CodecKind::Zstd, vec![1u8, 3, 7, 10]),
                (CodecKind::Lz4, vec![1u8, 2, 4, 7, 9]),
            ] {
                for lvl in levels {
                    let dir = DirCfg::new(Some(codec), lvl, lvl, false, 1);
                    // Single encode to learn stored-ness + size.
                    let one = encode_block(black_box(&payload), &dir, lvl).unwrap();
                    let stored = u8::from(one.was_stored());
                    let enc_len = one.data.len() + 1;
                    let t = Instant::now();
                    for _ in 0..reps {
                        let b = encode_block(black_box(&payload), &dir, lvl).unwrap();
                        black_box(b);
                    }
                    let enc_elapsed = t.elapsed();
                    let block = encode_block(&payload, &dir, lvl).unwrap();
                    let t = Instant::now();
                    for _ in 0..reps {
                        let out = decode_block(black_box(&block), Some(codec), 16384).unwrap();
                        assert_eq!(out, payload);
                    }
                    let dec_elapsed = t.elapsed();
                    let enc_us = enc_elapsed.as_micros() as f64 / reps as f64;
                    let dec_us = dec_elapsed.as_micros() as f64 / reps as f64;
                    let mib = (size * reps) as f64 / 1048576.0;
                    println!(
                        "{},{},{},{},{},{:.1},{:.2},{:.2},{:.1},{:.1},{}",
                        wname,
                        size,
                        codec.name(),
                        lvl,
                        enc_len,
                        100.0 * enc_len as f64 / size as f64,
                        enc_us,
                        dec_us,
                        mib / enc_elapsed.as_secs_f64().max(1e-9),
                        mib / dec_elapsed.as_secs_f64().max(1e-9),
                        stored,
                    );
                }
            }
        }
    }
}
