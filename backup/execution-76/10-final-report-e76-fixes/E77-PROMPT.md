# E77 prompt (ready to paste)

Pick up execution 77 from this state. E76 (execution 76) is complete for what
the VM allowed; the following are blocked ONLY on the GCP VM being reachable
and headroom/tunnel stability being established (§12 gate).

## Current state (verified)
- Branch `fix/e76-incident-ab` @ 8fa04fc: Incidents A (non-APIPA bind source),
  B (degraded per-link connect via pre-bind all-link probe + pure `plan_links`,
  fail only if all — before any listener binds), C (single-instance guard,
  port-conflict diagnostics with owner PID, partial-init rollback) committed;
  D/§9/§10 dispositioned (REALITY: documented, NO auth/cert/secret changes;
  hypothesis to verify). PR #36 open (expected-head merge after CI 4/4 +
  independent review); PR #19 untouched; no tags/releases moved; E74/E75
  boundaries preserved (main f7a5625, backup f025e65, v0.21.0 @ 024ad4c).
- Tests green: lib 199, mt-net 69, main bin 8, e2e 2; clippy -D warnings
  clean; fmt clean; Windows release build OK.
- Evidence: 13 logs located + preserved immutably (SHA256) + sanitized
  analysis (~17,233 engine TCP, 5 REALITY, 40×10048, 6 APIPA, ~77 spawns,
  +6h30m offset). Backup milestones 00–10 published + readback-verified.

## When the VM is reachable (bounded retries; no destructive ops)
1. Confirm GCP health (SSH reachability, compute API). NOT assumed destroyed.
2. Runtime confirmation/remediation for A (APIPA bind), B (degraded connect
   with mixed adapters), C (10048 / single instance) using the preserved
   logs; do not reopen S26/S29 without evidence.
3. REALITY (D): compare presented cert chain to expected REALITY pubkey/SNI
   before any action; do not weaken auth / disable cert validation / rotate
   secrets unnecessarily.
4. Resume web-retrieval campaign 8 (harness v2 ready) and E75 items: ranking
   refresh, M5 gateway deploy, M7 live security acceptance, companion,
   ChatGPT plugin — only after VM headroom + tunnel stability (§12).
5. F: confirm bounded recovery / no healthy-engine restart for another
   adapter's failure; no change expected (already bounded).
6. Merge PR #36 expected-head after CI 4/4 + Kilo independent review; preserve
   PR #19; no tag/release moves; no firewall/resize/recreate; no production
   compression changes; no interception/circumvention/public proxies.

## Guardrails (carry forward)
Hard NO-list: no VM delete/recreate/resize/paid resources; no firewall
changes; no SSH auth-policy changes; no unrelated prod modifications; no
production compression changes; no transparent HTTPS interception; no
website access-control circumvention; no unrestricted public proxies; no
sandbox bypass; no branch-protection changes; no version bumps/releases; no
destructive cleanup of historical evidence; no SSH keys/GCP/VPN creds/cookies/
server secrets (incl. bench token) in reports or pushed backups; sanitize
server addresses/destinations/creds before any GitHub publication; preserve
raw evidence locally. Do not assume every failure originates from the GCP VM;
do not assume the current client binary matches current main. E76 amendment
supersedes where conflicting.