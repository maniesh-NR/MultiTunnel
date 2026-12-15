# E76 §13 — MultiTunnel companion acceptance (local evidence vs VM-blocked)

Local evidence (actual binaries, loopback, 2026-12-15; SMOKE-E75.md 26/26):
- Default OFF: with web_companion.enabled=false, companion /healthz reports
  master_enabled=false and POST /fetch and /mcp return 503 {"class":"master_off"}.
- Configuration persistence: settings.json view (SettingsView) parses with
  web_companion.enabled/mode/backend/allow_fallback; the mt-app card writes
  these via WebCompanionToggled/BackendPicked/FallbackToggled handlers; defaults
  match serde defaults (mt-service stock-defaults tests). Toggle OFF/ON read
  per request from the settings file (fail-closed on unreadable settings).
- Automatic vs manual selection: companion exposes mode/backend settings; the
  gateway ladder implements auto (benchmark order) and manual (selected first,
  then ladder if allow_fallback) — verified in gateway tests/manual mode.
- Optional fallback: retrieval.request.allow_fallback gates the ladder; gateway
  test manual_mode_without_fallback_uses_only_selected_backend.
- Requested vs effective backend: retrieval response carries backend + attempts
  (proven in the fixture-fetch smoke: backend=scrapling with attempts list).
- Backend health reporting: GET /admin/backends returns health + ranking +
  catalog (smoke PASS).
- Honest unavailable/rejected states: terminal destination outcomes return
  destination_denied (502) with class; disabled/uninstalled backends report
  "not installed" attempts; ranking ineligible entries carry gate reasons.
  (See audit + gateway tests.)
- HTTP 503 master_off: verified (companion-503-master-off, class master_off).
- Functional retrieval when enabled: with the toggle ON, companion /fetch and
  /mcp proxy to the gateway (200 + FIXTURE-STATIC-OK marker; tools/list proxied).
- Independence of MCP and MultiTunnel settings: server MCP stayed up and
  serving while the companion toggle was OFF; companion is a separate loopback
  proxy with its own token — the two are independent by construction and by
  smoke.

Ordinary tunnel traffic unchanged: PR #35 adds mt-service WebCompanionSettings
(default disabled) and an mt-app Advanced card; no changes to xray/merge/socks/
REALITY/compression paths (diff-reviewed). Companion binds 127.0.0.1:17451 only.

VM/live-blocked (no SSH): in-app GUI click-through on the VM, the production
settings.json used by the running app, and "ordinary tunnel traffic unchanged"
under live load. These require the app/VM and are NOT claimed as verified here.
The code-level facts above (additive default-disabled settings, separate
loopback companion, tunnel paths untouched) are verified.
