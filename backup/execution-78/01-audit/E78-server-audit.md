# Execution 78 — Server Performance Audit (Full)

Date: 2026-12-15 23:26:48
Auditor: Autonomous E78 execution

## 1. Network Performance
- **Ping to 8.8.8.8**: 5/5 packets, 0% loss, RTT 0.37-0.85ms avg 0.51ms
- **DNS**: youtube.com resolves correctly (multiple A records)
- **Verdict**: ✅ Excellent connectivity, no packet loss, low latency

## 2. XRAY REALITY Performance
- **Status**: Active, handling ~1 req/sec (Android connectivity checks to gstatic.com)
- **Memory**: 30MB current / 30MB cgroup limit (100% utilization - at limit)
- **CPU**: No limit (100000 = 100% of 1 CPU)
- **Logs**: Clean - only connectivitycheck.gstatic.com accepted connections
- **Errors**: None
- **Verdict**: ⚠️ Memory at cgroup limit (30MB). Consider increasing if adding more clients.

## 3. MT-MERGE-SERVER v0.21.0 Performance
- **Status**: Active, listening on 127.0.0.1:7443
- **Memory**: 618KB current / no cgroup limit
- **CPU**: No limit (100000 = 100% of 1 CPU)
- **Logs**: Silent (no errors, no activity logs)
- **Verdict**: ✅ Healthy, minimal resource usage

## 4. Resource Isolation (Cgroups)
- **Xray**: CPU=100% (100000), Memory=30MB limit / 30MB current (100%)
- **mt-merge-server**: CPU=100%, Memory=unlimited / 618KB current
- **Isolation**: Basic cgroup v2 limits present. Xray at memory limit.

## 5. System Resources
- **CPU**: 2 vCPUs, Intel Xeon 2.20GHz, load avg 0.55/0.48/0.40
- **Memory**: 952MB total, 481MB used, 470MB available, 708MB swap used
- **Swap**: 2GB file, 708MB used (34%), 1.3GB free
- **Disk**: 28GB, 20GB used (69%), 8.9GB free; sda at 25.7% utilization
- **I/O Wait**: First sample 16.4%, second sample 0% - transient

## 6. Process Inventory & Resource Reclamation Candidates

### High-Value Candidates for Reclamation:
1. **litellm** (PID 878): 4.9% MEM (48MB), 2.4% CPU - LLM proxy on port 4000
   - Process: /home/maniesh93/litellm/venv/bin/python3 .../litellm --config /home/maniesh93/litellm/config.yaml --port 4000
   - Likely abandoned LLM proxy from previous experiments

2. **proton.vpn.daemon** (PID 3071): 2.0% MEM (20MB), 0.4% CPU
   - VPN daemon - may not be needed for current workload

3. **Docker + containers** (6 weeks old):
   - dockerd (PID 1388): 2.0% MEM (20MB)
   - containerd (PID 896): 1.9% MEM (19MB)
   - Container: pangolin_newt (fosrl/newt:latest) - port 2112
   - Container: utomorph (ghcr.io/holjab/automorph:latest) - port 8080
   - Both created 6 weeks ago, likely abandoned

4. **Abandoned benchmark process**:
   - sleep 3600 (PID 3405): 0.7% MEM, started 16:17 (stale benchmark)

5. **protonvpn**: VPN client - may not be needed

### Potential Memory Savings: ~150-200MB (15-20% of total)

## 7. Kernel OOM / Reboot History
- **OOM Events**: None in kernel logs
- **Reboots**: Single reboot at 2026-12-15 16:07:06 (today, ~1.5 hours ago)
- **Correlation**: Reboot coincides with public IP reassignment (35.208.224.233 → 35.209.130.153)

## 8. SSH Instability Diagnosis
- **Historical (Dec 8)**: Brute-force attacks from multiple IPs (timeouts, padding errors, root login attempts)
- **Owner's Previous Timeouts**: Caused by public IP reassignment (old IP in known_hosts, new IP active)
- **Current SSH**: Working correctly with new IP and authorized key
- **No SSH daemon failures** since reboot

## 8. SSH Instability Diagnosis (continued)
- **Fail2ban/ufw**: Not explicitly configured (relying on key-only auth)
- **Recommendation**: Consider fail2ban for SSH brute-force mitigation

## 9. E75 Campaign Artifacts Status
- **Campaigns 1-7**: Complete logs, configs, results directories present
- **Campaign 8**: Config exists (cfg-scrapling.json, cfg-scrapling-recovery.json), scrapling_fetcher.py, scrapling_wrap.py ready
- **Venvs**: venv-crawl4ai, venv-scrapling present
- **Fixture server**: fixture_server.py, fixture.log present
- **Campaign 8 readiness**: ✅ Ready to resume

## 10. Network Ports Summary
- 22 (SSH): ✅ Open, key-only auth working
- 443 (XRAY REALITY): ✅ Open, handling traffic
- 7443 (mt-merge-server): ✅ Open on localhost only
- 4000 (litellm): ⚠️ Open - abandoned LLM proxy
- 8080 (automorph container): ⚠️ Open - abandoned container
- 2112 (newt container): ⚠️ Open - abandoned container

## 10. Recommendations

### Immediate (Resource Reclamation):
1. Stop/remove litellm (port 4000) - saves ~50MB RAM
2. Stop/remove proton.vpn.daemon - saves ~20MB RAM
3. Stop/remove Docker containers (newt, automorph) + dockerd - saves ~100MB RAM
4. Kill abandoned sleep 3600 process
5. Consider removing protonvpn

### Medium-term (Stability):
1. Increase Xray cgroup memory limit (from 30MB to 64MB+)
2. Add memory limit to mt-merge-server cgroup (e.g., 32MB)
3. Configure fail2ban for SSH
4. Remove abandoned containers (newt, automorph) and their images

### Long-term (Production Readiness):
1. Set up log rotation for Xray and mt-merge-server
2. Configure monitoring/alerting for memory/cpu
3. Document recovery procedures for IP reassignment events
