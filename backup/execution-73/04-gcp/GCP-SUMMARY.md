# E73 GCP Track D — sanitized summary

Sensitive addressing/key material is held ONLY in `04-gcp-local/`
(never in this file, never in any backup branch). VM project,
instance name, zone, and machine type below are the operator's own
infrastructure identifiers, recorded in prior execution evidence.

## Target identification

- gcloud default project has the Compute API disabled; iterating
  the owner's accessible projects found exactly one running VM:
  project `tcp-through-googl-for-isp-data`, instance
  `instance-20261029-033738`, zone `us-central1-a`, `e2-micro`
  (2 vCPU), Ubuntu 26.04.1 LTS, kernel 7.0.0-1021-gcp, 952 MiB RAM.
- Existing services (untouched throughout): Xray (public 443),
  production `mt-merge-server` (systemd, loopback 7443, pid
  steady), an unrelated LLM proxy (4000) and a docker publisher
  (8080). Firewall allows tcp/22 from world.
- SSH: user `maniesh93`; the matching key is the owner's existing
  GCP keypair (fingerprint-verified against instance metadata
  `ssh-keys`; fingerprint in local store). The Oracle-labelled
  keys in `~/.ssh` are for other hosts and were not used.

## Existing-service backup (local only)

- `/usr/local/bin/mt-merge-server` copied to
  `04-gcp-local/prod-backup/` (1,824,296 B, ELF x86-64).
- Byte scan: **zero** occurrences of `compression`, `zstd`, `lz4`,
  `MTC1`, `MTB1` — the deployed production binary predates E72
  compression. No production change was made or needed.
- Xray configuration was NOT copied (REALITY secrets; untouched).

## Isolated candidate deployment

- Candidate `mt-merge-server` cross-built locally with
  ziglang 0.17.1 + cargo-zigbuild 0.25.0 (`-p mt-bond --bin
  mt-merge-server --target x86_64-unknown-linux-gnu --release`,
  feat `53a0d19` tree): 2,044,064 B, SHA256
  `a30e178d0239360191327afc0db38849dc3fc6d6ef5c1b1589ab0b81dc6841ad`
  (matches on VM after upload).
- Deployed to `~/e73-candidate/` on the VM as an ordinary user
  process (NOT systemd, NO Xray/firewall changes): loopback-only
  listener `127.0.0.1:17443`, `--compression auto` (explicit
  operator permission for this isolated instance only),
  `MT_COMPRESSION_STATS_SECS=5`. A python echo target ran on VM
  loopback `127.0.0.1:18099`.
- Production verified before/after: `mt-merge-server` and `xray`
  active, production pid unchanged, listeners 7443/443 unchanged.
- Candidate + echo processes stopped at the end; ports released.
  The `~/e73-candidate/` directory (binary + logs) remains on the
  VM for audit; nothing else on the VM was modified.

## Controlled end-to-end test (SSH-forwarded — NOT REALITY)

Client harness: `04-gcp/gcp-client/` (checkpoint evidence).
Carriers dialed a local SSH `-L` forward to the candidate's VM
loopback listener; sessions targeted the VM-loopback echo (dialed
by the daemon there). Transport client→VM was therefore
SSH-forwarded TCP. **No REALITY-carrier claim is made.**

| mode | negotiated (client) | sessions | kill+respawn | send orig→enc |
|---|---|---|---|---|
| zstd-manual | Zstd 10/10 | 3/3 byte-exact | ok (dials_a=2) | 5,832,704 → 282,688 |
| lz4-manual | Lz4 7/7 | 3/3 byte-exact | ok (dials_a=2) | 5,832,704 → 309,223 |
| adaptive-auto | Zstd init3/max10 adaptive | 3/3 byte-exact | ok (dials_a=2) | 5,832,704 → 282,688 |
| off | NotOffered | 3/3 byte-exact | ok on rerun (dials_a=4); 1 stall on first attempt | counters 0 (honest legacy) |

- Daemon-side Track B telemetry corroborates server-side: 19/35
  periodic stats lines show `negotiated_bonds>0`; aggregate over
  the three compressed modes: original 17,498,112 B (= 3 ×
  5,832,704 exactly), send encoded 875,878 B, recv encoded
  874,599 B. Full log: `candidate.log` (sanitized; loopback only).
- Timings (0.1–0.8 MiB/s) are dominated by the e2-micro, the
  single-threaded python echo, and SSH forwarding — recorded as
  indications only, not product throughput claims. Byte counts
  above are the solid compression evidence.
- Intermittent stall disposition: the `off` mode kill test
  stalled once (10 s link-gap Stall) and passed on immediate
  rerun with the identical mechanism; compressed modes passed
  3/3. Same S19-family timing-race observation as the local
  soak flag-kill variant — not claimed as a product defect, not
  claimed clean; carried to the E74 watchlist.
- Minor observations: (a) no `(final)` stats line appeared when
  the candidate was stopped with SIGTERM (periodic lines fine) —
  review item; (b) daemon `UP:`/`DOWN:` per-chunk log spam
  (5,119 lines for this test) reconfirmed on the VM build.

## Review-fix revalidation (fix2, post-review)

Independent review found two P1s; both fixed (`2b464b9`) and the
fixed candidate was redeployed through the same isolated path
(new binary SHA256 `ac24a34c...`, 2,046,528 B; production again
verified untouched):

- New wire format (aggregate rate in offer ext body) negotiates
  correctly end-to-end: zstd/lz4/adaptive byte-exact with
  kill+respawn pass (6/6 compressed-mode kill tests across both
  candidate builds). Daemon stats: 23/32 periodic lines
  negotiated, aggregate original 17,498,112 B again exact,
  send encoded 875,608 B (`candidate-fix2.log`).
- SIGTERM: first fixed build panicked registering the signal
  handler outside the runtime (caught by this deployment);
  registration moved inside the spawned task. Terminated
  candidate then logged `signal received — shutting down` plus
  the `(final)` compression-stats line and exited gracefully.
- `off`-mode kill over SSH-forwarded transport: 1 pass / 3
  stalls across 4 attempts (compressed modes 6/6 pass; local
  loopback faithful kill passes). Off-mode code paths were not
  touched by E73; disposition unchanged (pre-existing S19-family
  intermittent; E74 watchlist with this exact scenario).

## Verdict for Track D

Isolated candidate deployment + negotiation + compression +
carrier-kill recovery demonstrated over SSH-forwarded transport
on the production VM without touching the production service,
Xray, or firewall. Production binary confirmed pre-compression;
upgrading it (and any REALITY-path validation) remains a
separate, explicitly un-authorized-here owner decision.
