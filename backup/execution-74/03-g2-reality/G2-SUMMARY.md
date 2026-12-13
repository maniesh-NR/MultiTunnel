# E74 M3 — G2 REALITY validation (candidate on VM loopback 17443)
- Candidate: zigbuild x86_64 from 32d682c, 2,047,856 B, sha256 338AB1D69380D56F190B9FA92D0D0D9117EB189A78657A08DA9B501D58386DCD.
- Test route: xray test config = prod config + 2nd client UUID (<TEST-UUID>) + finalRule allow 127.0.0.1:17443; one restart (CanReload=no); reverted after (installed sha = backup 2725ccb6...).
- Local xray.exe dokodemo 17444 -> VLESS+REALITY :443 (test UUID); echo on VM 18099.
- gcp-client-e74 (built from merged main) results: zstd-manual / lz4-manual / adaptive-auto
  all byte-exact (256K comp/rand + 1M), kill_test recovered dials_a=2 in all 3, post_kill ok;
  adaptive-auto negotiated max_level=1 (= §8 RATE_UNKNOWN sentinel over REALITY; E73 got 10).
  off mode sessions byte-exact; its kill test fails with bond error = pre-existing forwarded
  legacy residual (E73 watchlist), not an E74 regression. ~44 MB total (budget 500 MB).
- Prod re-verified after revert: prod UUID accepted -> 127.0.0.1:7443 (xray journal),
  daemon pid 37539 binary dc42510b... untouched, candidate stopped.
