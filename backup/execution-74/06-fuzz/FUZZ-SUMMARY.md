# E74 M6 — §10 decoder fuzzing (libFuzzer on authorized Linux VM)
- cargo-fuzz 0.13.2, nightly 1.102.0-nightly (fb83c26bd), clang 21, ASan; repo clone of
  feat/compression-acceptance-e74 @ d79914e; fuzz crate (this dir) path-deps mt-bond.
- Targets x 240 s each (rss_limit 384 MB, max_len 16384, 1 worker): decode_wire_payload
  1,861,853 runs; decode_block 1,166,016; parse_ping_ext 5,568,095; parse_open_bind
  6,528,683. Total ~14.7 M runs. ZERO crash-/oom-/timeout- artifacts; no ERROR/panic lines.
- Authoritative log: VM ~/vm_fuzz_run.out; summary in vm_fuzz_summary.txt.
