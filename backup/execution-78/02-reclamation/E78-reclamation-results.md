# Execution 78 — Resource Reclamation Results

Date: 2026-12-15 23:33:19

## Reclamation Actions Performed

1. **Abandoned sleep 3600 process** (PID 3405): ✅ Killed
2. **litellm LLM Proxy** (port 4000): ✅ Stopped & disabled systemd service (litellm.service)
3. **proton.vpn.daemon / protonvpn**: ✅ Stopped via pkill
4. **Docker containers**: ✅ Stopped & removed
   - pangolin_newt (fosrl/newt:latest, port 2112)
   - automorph (ghcr.io/holjab/automorph:latest, port 8080)
5. **Docker daemon**: ✅ Stopped & disabled (docker.service, docker.socket)
6. **containerd**: ✅ Stopped & disabled systemd service

## Memory Impact

| Metric | Before | After | Change |
|--------|--------|-------|--------|
| Used Memory | 640 MiB | 348 MiB | -292 MiB (-46%) |
| Free Memory | 50 MiB | 175 MiB | +125 MiB (+250%) |
| Available Memory | 311 MiB | 603 MiB | +292 MiB (+94%) |
| Swap Used | 375 MiB | 163 MiB | -212 MiB (-57%) |

## Core Services Verified Active

- ✅ **xray** (XRAY REALITY on 0.0.0.0:443)
- ✅ **mt-merge-server** (v0.21.0 on 127.0.0.1:7443)
- ✅ **ssh** (0.0.0.0:22, [::]:22)

## Ports Cleaned Up

- ❌ 4000 (litellm) - REMOVED
- ❌ 8080 (automorph container) - REMOVED
- ❌ 2112 (newt container) - REMOVED
- ✅ 22 (SSH) - PRESERVED
- ✅ 443 (XRAY REALITY) - PRESERVED
- ✅ 7443 (mt-merge-server localhost) - PRESERVED

## Services Disabled (won't restart on reboot)

- litellm.service
- docker.service
- docker.socket
- containerd.service

## E75 Campaign Artifacts: PRESERVED

All E75 campaign artifacts in /home/maniesh93/e75-bench/ remain intact.

## Conclusion

Resource reclamation successful. ~292 MiB RAM reclaimed (46% reduction), swap reduced 57%. Core production services (Xray, mt-merge-server, SSH) unaffected and healthy. System now leaner with more headroom for E75 campaign 8 and production tunnel traffic.
