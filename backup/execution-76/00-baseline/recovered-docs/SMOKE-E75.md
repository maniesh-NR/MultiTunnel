# E75 local end-to-end smoke of the shipped binaries (2026-12-15, Windows host, loopback only)

Harness: temporary fixture on 127.0.0.1:18500 (FIXTURE-STATIC-OK marker,
/status/500, /manifest.json) + a minimal wrapper on 127.0.0.1:28197 speaking
the same normalized /fetch contract as the bench wrappers + the actual
mt-retrieval-gateway and mt-companion binaries (debug build of
feat/e75-retrieval-gateway), gateway config with scrapling enabled (kind
"none") and flaresolverr disabled. Throwaway local tokens only; nothing
secret leaves the machine.

Result: 26/26 PASS.

- healthz 200 without auth; /mcp and /fetch 401 without and with wrong bearer
- MCP ping + tools/list (webpage_fetch, webpage_backends) with bearer
- SSRF policy denies: 169.254.169.254 (metadata), 10.0.0.5 (private),
  2130706433 and 0x7f000001 (non-canonical literals of allowlisted 127.0.0.1)
  -> 403 policy_denied (anti-obfuscation: raw spelling must match the
  allowlist when the host is an IP literal)
- origin /status/500 -> terminal destination_denied (502), never retried on
  other backends
- allowlisted fixture fetch -> 200, marker present, backend=scrapling,
  attempts recorded; MCP tools/call webpage_fetch on /manifest.json -> content
- GET /admin/backends -> 200 with health + ranking + catalog
- companion: /healthz shows master_enabled=false with the master toggle OFF;
  POST /fetch -> 503 master_off; bad bearer -> 401; with the toggle ON it
  proxies /fetch and /mcp to the gateway (200, marker present). Server MCP
  stayed up the whole time (independent of the client toggle).

Code fixes this smoke surfaced (committed on feat/e75-retrieval-gateway):
1. fallback.rs: backends with `enabled:false` in config are no longer
   installed/lUNE laddered; candidate_order intersects the ranked ladder with
   installed backends and puts an available manual selection first.
2. ranking.rs: ladder_for returns every measured backend in ranked order
   (eligible first, then score) — eligibility stays the adoption gate in the
   report; the runtime ladder follows the benchmark rank over enabled backends.
3. policy.rs: non-canonical IP literals (numeric/hex/octal IPv4, e.g.
   2130706433) are denied unless the raw spelling is itself allowlisted, even
   when the normalized address is allowlisted; IPv6 bracket handling fixed so
   allowlisted [::1] works.
4. tests: +non_canonical_ip_literals_denied_even_when_canonical_allowlisted,
   +disabled_backend_is_not_installed_and_never_laddered; ladder test updated.
   cargo fmt --check, clippy --workspace --all-targets -D warnings, cargo test
   -p mt-retrieval (10 integration + unit) all green.
