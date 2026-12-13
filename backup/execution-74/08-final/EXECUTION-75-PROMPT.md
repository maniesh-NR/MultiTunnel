# Execution 75 — ready-to-paste prompt (draft)

Execution 74 closed: compression accepted, v0.21.0 published (tag @ 024ad4c, 4 verified assets), GCP prod merge-server upgraded to v0.21.0 with compression OFF (rollback drill verified, controlled activation validated over REALITY, permission restored OFF). PR #19 (S28 CI-wedge observability) remains the sole open PR, preserved. S26/S29 CLOSED, S7 parked.

Suggested E75 scope (owner to authorize):
1. Decide on PR #19 (S28 trace registry) — merge, rework, or close with rationale.
2. Decide on S7 (parked native-core spike) — remains separately authorizable; production stays ManagedEngine.
3. Optional: enable server-side compression (`--compression auto` in the mt-merge-server unit) now that v0.21.0 is live and validated — operator decision; client opt-in model unchanged; keep default OFF if unsure.
4. Optional: watch the legacy-mode forwarded carrier-kill residual (bond error instead of recovery) — loopback and negotiated paths recover; consider a bounded repro → fix cycle if it becomes user-visible.
5. Routine hygiene: branch protection unchanged (0 approvals, enforce_admins, 4 strict CI contexts), stash, tags v0.20.0/v0.21.0 untouched.
