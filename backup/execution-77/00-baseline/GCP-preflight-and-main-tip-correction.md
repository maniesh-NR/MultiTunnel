# Execution 77 — Connectivity Hardening: preflight + corrections (local evidence)

Recorded during Execution 77. Contains NO secrets/tokens. Server addresses and
GCP identifiers are internal and are NOT to be published raw to GitHub without
sanitization (per hard NO-list). This file is local evidence only.

## 1. Bounded GCP preflight (read-only, authorized diagnosis)

Result: GCP side BLOCKED — Compute Engine API disabled. VM existence NOT assumed
either way (may exist but be unreachable via the disabled API; or not exist).

- Active auth: service account `tts-11@third-runway-472007-v0.iam.gserviceaccount.com`
  (gcloud auth list --filter=status:ACTIVE). No credentials dumped.
- Project: `third-runway-472007-v0`.
- `gcloud compute instances list` → `PERMISSION_DENIED / reason: SERVICE_DISABLED`:
  "Compute Engine API has not been used in project ... before or it is disabled."
- Consequence: cannot enumerate/get the VM, cannot obtain target IP/zone, therefore
  cannot perform the SSH leg (host-identity / timeout-vs-refusal-vs-banner-vs-auth
  classification) because there is no reachable target. No indefinite retries.
- Not done (by design / not authorized): enabling the Compute API, creating or
  modifying any VM, firewall/SSH-auth-policy changes, or any paid/new resource.
- Impact: runtime remediation (E75/E76 deploy), M5 deploy, M7 live acceptance, live
  companion/plugin, prod health re-verify, and campaign 8 are BLOCKED on GCP until
  the API is enabled and the VM is reachable. Client-side integration (PR #36) is
  NOT blocked by this.
- §12 gate: do NOT resume E75 / campaign 8 until headroom + tunnel stability are
  established; do not treat the disabled API as proof the VM was destroyed.

## 2. Correction: remote main tip is f7a5625, NOT c02181af (summary had it inverted)

Evidence (git + GitHub API):
- `origin/main` (remote main) tip = f7a5625 ("Merge pull request #35 ... e75 retrieval
  gateway"), which is 65 commits AHEAD of c02181af. c02181af is an ANCESTOR of
  f7a5625 (merge-base = c02181af) and predates the v0.21.0 release commit 024ad4c.
- Therefore the summary's claim that "actual main is c02181af, f7a5625 stale" was
  WRONG/inverted. The real main is f7a5625.
- Action taken: rebased fix/e76-incident-ab onto origin/main (f7a5625) cleanly
  (5 commits replayed, no conflicts), re-verified (fmt clean, 206 lib tests pass,
  workspace clippy -D warnings clean, release build OK), force-with-lease pushed.
- New branch SHAs (on top of f7a5625): acfe37d (E76 A/B), bcd6603 (E76 C),
  cf074b1 (E77 probe completion-order), 3e9a2cb (E77 OS-backed single-instance
  lock + libc), bf0c2ff (E77 server.rs E0282 Option<String>). PR #36 head = bf0c2ff.
- Upstream commits in f7a5625 that touch the fix files (E69 max_conns, E72, E73,
  E74, E75) were present and did NOT conflict with the E76/E77 patches on rebase.