# E76 §4/§5 — infrastructure status (as of 2026-12-15, without SSH)

Connectivity classification (bounded probes, no retry loops):
- SSH: CONNECTION TIMEOUT at TCP connect level (no SYN-ACK within 8-12s).
  Previously (E75 tail) TCP connected but no banner (banner stall). Now even
  TCP handshake fails -> host/application/network unresponsive at the transport
  level. Per E76 §4: not assumed destroyed; no VM deletion/recreate attempted.
- Authorized infra-management API: gcloud compute API SERVICE_DISABLED in
  third-runway-472007-v0 — no instance-status/resource inspection possible
  via API (E76 §4: only if authorized access is available; it is not).
- No firewall/network changes made (prohibited).

Runtime root-cause evidence (OOM, kernel, reboots, fs/inode, sshd, browser
accumulation, abandoned containers, CPU/swap, container storage, runner
failures) REQUIRES SSH access and is NOT yet collected — that is milestone 01
runtime part, blocked. Nothing was terminated or remediated remotely (no
positively identified abandoned processes were actionable without SSH).

Preserved: E75 archives on backup/execution-75 (vm-results2..6) and the
checkpoint; campaign logs/meta remain on the VM (intact, untouched, recoverable).
Xray/mt-merge-server health could NOT be re-verified without SSH (unverified,
not assumed healthy/unhealthy).

Recovery actions queued (exact, ready): vm_e75_state.sh diagnostic dump when
SSH answers; read-only first (dmesg/journal/kernel/reboot/fs/inode/sshd/
browser/containers/disk), preserve sanitized evidence, then decide on
terminating only positively identified abandoned E75 benchmark processes.
