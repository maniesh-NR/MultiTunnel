# E80 incident evidence and live baseline

## Candidate Windows timeline

Original Windows timestamps use UTC+06:30. The selected raw diagnostics and engine files are preserved locally with hashes. The app-level diagnostics file ends before the candidate incident.

| Observation | Windows local | UTC |
| --- | --- | --- |
| Running client started | Dec 15 21:23:03 | Dec 15 14:53:03 |
| Both prior-name Wi-Fi/Ethernet engine logs last written | Dec 16 09:10:44 | Dec 16 02:40:44 |
| Active-profile store last written | Dec 16 09:11:57 | Dec 16 02:41:57 |
| Later-name Wi-Fi engine configuration last written | Dec 16 09:11:57 | Dec 16 02:41:57 |
| Two Kernel-Power 105 events, after the profile write | Dec 16 09:20:05–06 | Dec 16 02:50:05–06 |
| Current per-adapter engine processes started | Dec 16 18:43:21 | Dec 16 12:13:21 |

The first two rows are about 11h48m apart. A log write does not prove a last successful probe. No sleep/resume or WLAN/network-profile event was recovered in the candidate window; the DHCP operational channel was disabled. File mtimes do not establish failure, retry, removal, or operator action.

The locally compared Wi-Fi engine files from 02:40 and 02:41 UTC have matching server address and port, authentication/flow, REALITY/transport settings, and source bind. Their inbound local ports differ. Source inspection confirms that importing a deduplicated identity keeps the existing profile ID; removing an active profile clears its reference. The old profile-store contents and in-memory session state were not recovered, so there is no proof of the profile ID, active reference, or operation order before the write.

The trusted VM had both units running since Dec 15 16:07 UTC with zero recorded service restarts. Kernel `oom_kill` was zero at collection. The executed merge binary SHA-256 matches the published Linux x86-64 asset. The Xray executable SHA-256 was `a27e3f95ab6ce270956d0cecd32eda4686a811afc71c64a6a734a3dede14883e`. Later read-only inspection counted 161 Xray and 10 merge descriptors. There were 588 Xray journal rows and zero merge journal rows in the candidate 25-minute window; these counts cannot identify the owner's connection. Docker, containerd, and LiteLLM were inactive; the Docker socket was enabled but inactive; the named Pangolin and Automorph units were absent. No claim is made that the historical stops were justified or that current workload isolation is sufficient.

## Running baseline

`Measure-Tunnel.ps1` uses the installed client and a certificate-validated HTTPS probe through its SOCKS listener, plus strict SSH server snapshots. It does not modify the tunnel or VM. Use a new local run directory after a process restart; segments never bridge gaps. A `stop` file in the run directory requests graceful stop. The per-run lock prevents two writers. The first segment had an SSH shell line-ending error; its logs were preserved separately. The corrected 16-hour segment began at 14:25:43 UTC. At 14:34:42 UTC (539.7 seconds observed), 10/10 proxy probes returned 204 and 10/10 SSH samples succeeded. Client RSS ranged 31.9–36.2 MiB; last sample had 570 handles, 46 threads, two child engines and 304 TCP sockets including client and children. The server counters are VM-wide and do not establish per-carrier stability. No target duration or live fault acceptance completed.
