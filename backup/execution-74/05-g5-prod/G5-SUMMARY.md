# E74 M5 — G5 controlled production upgrade (VM)
- Uploaded verified published x86_64 artifact (524ed9a7...) -> ~/e74-upgrade; installed via
  systemd swap; unit ExecStart UNCHANGED (no --compression => OFF); health: active, 127.0.0.1:7443.
- Rollback drill verified: ~/e74-backup/mt-merge-server.prod (dc42510b...) restored + served,
  then v0.21.0 re-installed (524ed9a7...) and serving.
- Controlled activation over REALITY (xray test route + transient --compression auto on 7443):
  zstd-manual full green (byte-exact, kill recovered dials_a=2); adaptive-auto COMPLETE
  failures=0, max_level=1 (§8 sentinel on prod path); one lz4 kill-test flake (known family).
- Restored OFF (unit restarted, transient killed); xray prod config restored (2725ccb6...);
  prod UUID route re-verified byte-exact legacy OFF vs v0.21.0 server; cleanup done.
- FINAL PERMISSION STATE: OFF.
