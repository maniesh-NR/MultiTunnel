# Execution 78 — Baseline: GCP Server Connectivity Verified

Date: 2026-12-15 23:21:37
New GCP Public IP: 35.209.130.153
Previous GCP Public IP: 35.208.224.233
SSH Identity File: C:\Users\Maniesh\Documents\Cloud VMs\GCP\GCP_PK.key
SSH User: maniesh93
SSH Port: 22
XRAY Port: 443
MERGE_SERVER Port: 7443

## 1. Server Identity Verification

Hostname: instance-20261029-033738
Uptime: ~42 minutes (recent restart)
OS: Linux instance-20261029-033738 7.0.0-1021-gcp #23-Ubuntu SMP PREEMPT Wed Dec  2 16:07:59 UTC 2026 x86_64 GNU/Linux

### SSH Host Key Verification
Both old and new IPs share the SAME ed25519 host key:
- 35.208.224.233 ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIIBV1JfCiA4Jgdf3Onb23P9EpjJ7qQ5QTRAwjHz1eoY4
- 35.209.130.153 ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIIBV1JfCiA4Jgdf3Onb23P9EpjJ7qQ5QTRAwjHz1eoY4

CONCLUSION: Same VM, public IP reassignment. The VM identity has NOT changed.

### TCP Reachability
- Port 22 (SSH): ✅ TcpTestSucceeded = True
- Port 443 (XRAY): ✅ TcpTestSucceeded = True

### SSH Authentication
SSH with identity file: ✅ Working
Command: ssh -i "C:\Users\Maniesh\Documents\Cloud VMs\GCP\GCP_PK.key" maniesh93@35.209.130.153

## 2. Service Status

### XRAY REALITY (Port 443)
- Status: ✅ Active (systemd, running since 16:07:38 UTC)
- Config: /usr/local/etc/xray/config.json (requires sudo)
- Protocol: VLESS + REALITY (xtls-rprx-vision)
- Listen: 0.0.0.0:443
- Destination: youtube.com:443
- Server Names: ["youtube.com"]
- Short ID: 6b31f3a1
- Private Key: CI7F6xpaPgh6kJ0ZP8e9B-Smgi4i-n5663XQX9jrfnU
- Client UUID: 33d4d83c-ec5f-4799-b51d-5d70cc25504b

### mt-merge-server v0.21.0 (Port 7443)
- Status: ✅ Active (systemd, running since 16:07:43 UTC)
- Binary: /usr/local/bin/mt-merge-server (from /home/maniesh93/e74-upgrade/mt-merge-server)
- Listen: 127.0.0.1:7443
- Service: mt-merge-server.service (enabled, active)

### Ports (sudo netstat/ss)
- 0.0.0.0:22 (SSH) - sshd
- [::]:22 (SSH IPv6) - sshd
- 0.0.0.0:443 (XRAY) - xray PID 894
- 127.0.0.1:7443 (mt-merge-server) - mt-merge-server PID 934

## 3. E75 Campaign Artifacts

Location: /home/maniesh93/e75-bench/
- Campaigns 1-7: logs (campaign.log, campaign2-7.log), PID files, configs
- Candidates: candidates.json, various recovery configs
- Results: results/, results-run2/ through results-run6/
- Venvs: venv-crawl4ai/, venv-scrapling/
- Fixture server: fixture_server.py, fixture.log, fixture-manifest.json
- Scrapling: scrapling_fetcher.py, scrapling_wrap.py, scrapling.pid
- Crawl4AI: crawl4ai_wrap.py, crw_mcp.py, crawl4ai.pid, crawl4ai-wrap.log

## 4. System Resources

- Disk: 28G total, 20G used (69%), 8.9G available
- Memory: 952 MiB total, 455 MiB used, 497 MiB available
- Swap: 2.0 GiB total, 712 MiB used, 1.3 GiB free
- CPU: 2 vCPUs, Intel Xeon @ 2.20GHz
- Load Average: 1.77, 0.83, 0.47 (1/5/15 min)

## 5. IP Reassignment Event

Previous public IP (35.208.224.233) was reassigned to new public IP (35.209.130.153).
SAME ed25519 host key confirms same VM identity.
Previous SSH timeouts/banner stalls correlate with this IP reassignment event.
VM uptime 42 min indicates recent restart (likely coinciding with IP change).

## 6. Next Steps

1. Update runtime test profile with new IP (35.209.130.153)
2. Verify Scrapling campaign 8 readiness (cfg-scrapling.json exists)
3. Full server performance audit (CPU, memory, disk, network, process inventory)
4. Resource reclamation of abandoned workloads
5. Resume E75 deployment → Scrapling campaign 8 → M5/M7 → live acceptance
