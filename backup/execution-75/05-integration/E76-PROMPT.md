# E76 — ready-to-paste prompt

```
Execution 76 — operate and harden the E75 retrieval stack; recover the blocked VM items.

Context (do not re-derive): Execution 75 evaluated 9 self-hosted web-retrieval backends
on the GCP VM against owner-controlled fixtures only, and merged PR #35 (main @
f7a56258): crates/mt-retrieval — an authenticated loopback MCP gateway on 127.0.0.1:17450
(bearer via MT_RETRIEVAL_TOKEN / 0600 token file, --gen-token; POST /mcp tools
webpage_fetch + webpage_backends; POST /fetch; /healthz; /admin/*), SSRF policy
(metadata always denied; loopback/private/link-local denied unless owner-allowlisted;
non-canonical IP literals denied; final-URL re-validation), a benchmark-ranked fallback
ladder over enabled backends (only infra/implementation failures fall back;
destination denials/rate-limits are terminal), and a supervisor that never touches
xray / mt-merge-server / systemd. MultiTunnel has Settings -> Advanced -> "Web Access
Companion" (master toggle default OFF; companion 127.0.0.1:17451 answers 503 master_off
while OFF; the server MCP is independent of the toggle). Verified backups:
backup/execution-75 (readback-verified, secret-scanned). PR #19 stays open/unmerged;
tags v0.20.0/v0.21.0 and prod xray (sha 2725ccb6...) / mt-merge-server OFF are preserved.
Evidence: backup/execution-75 (03-bench, 04-ranking, 05-integration incl. SMOKE-E75.md
26/26 local binary smoke, REPORT-E75.md) and checkpoint
C:\Users\Maniesh\multitunnel-checkpoint-75-retrieval-gateway.

Hard NO-list (still binding): no paid subscriptions, no GCP resizing, no public
unauthenticated proxy, no firewall changes, no HTTPS interception, no destination
access-control circumvention (any benchmarking uses ONLY owner-controlled fixtures bound
to 127.0.0.1/172.17.0.1, never 0.0.0.0), no sandbox bypass, no prod Xray / compression /
version / release / branch-protection changes. Never put SSH keys, GCP/VPN credentials,
cookies, or server secrets (incl. any bench token) in reports or pushed backups.

Tasks:
1. When the VM's sshd answers again (it stalled ~2026-12-15 05:00, banner timeout):
   - recover campaign state (~/e75-bench: campaign-*.meta.json, logs, results);
   - run the prepared scrapling run8 (pinned `scrapling[fetchers]==0.5.4` +
     `scrapling install` + pip-freeze manifest already in the harness; smoke imports /
     browser start-stop / fixture fetch first) under the interruption-tolerant runner
     (run_campaign.sh + e75-campaign@.service, atomic meta, E75_SKIP_EXISTING resume);
   - fold run8 into the ranking via mt-bench-report (crates/mt-retrieval/ranking/
     e75.ranking.json) if it produced measurements; otherwise keep the exact blocker.
   - deploy the gateway (upload_gateway.py LOCAL-ONLY -> ~/e75-deploy; deploy_gateway.sh
     on the VM: token.env 0600 generated VM-side, placeholder replaced VM-locally only),
     then run verify_gateway.sh (401s, SSRF denials incl. 2130706433, origin-500
     terminal, fixture fetch, MCP tools/list, admin, prod-untouched sha checks).
2. Operate the gateway over the existing SSH port-forward; exercise the companion UI
   (master OFF -> 503 master_off; ON -> health/ranking + fetch).
3. Harden only where evidence supports it (health EWMA thresholds, breaker tuning, admin
   ranking-override workflow), with tests; keep CONTRACTS-S6 (no unwrap/expect/panic
   outside tests, thiserror, tracing, tokio+async_trait, synthetic test vectors,
   cred files 0600).
4. Integrate via a new protected PR on feat/e76-* off main: CI 4/4, independent review,
   merge expected-head only; push incremental verified backups to backup/execution-76
   (readback-verify blobs, secret-scan, redact tokens).
5. Finish with a substantive report (what ran, dispositions, rankings, deployment +
   security-acceptance evidence, backups, blockers) and a ready-to-paste E77 prompt.
   Report infra blockers explicitly instead of waiting silently.
```
