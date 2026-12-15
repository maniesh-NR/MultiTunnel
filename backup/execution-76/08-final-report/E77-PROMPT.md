# E77 — ready-to-paste prompt

```
Execution 77 — complete E76 on GCP infrastructure recovery.

Context (do not re-derive): E75 merged PR #35 (main @ f7a56258) with the
authenticated loopback MCP gateway (127.0.0.1:17450, bearer, SSRF policy with
anti-obfuscation, benchmark-ranked fallback ladder over enabled backends,
supervisor never touching xray/mt-merge-server/systemd) and the MultiTunnel
"Web Access Companion" card (default OFF; companion 127.0.0.1:17451 503
master_off while OFF). E76 audited the nine dispositions (flaresolverr 1/44 =
1 of 44 positive retrievals, 43 timeouts under resource contention; fastcrw =
valid security negative; firecrawl = deferral; trawl/byparr/solverr/browserless/
crawl4ai = infrastructure- or API-usage-influenced, NOT permanently rejected;
scrapling = no measurements, campaign 8 ready), published harness v2 with
resource protection (deadlines/limits/teardown/snapshots), and documented the
ChatGPT plugin preparation. backup/execution-75 @ f025e65 intact;
backup/execution-76 has milestones 00/01/02/03/06/07 verified; the E76 final
report is sealed with the VM infrastructure blocker. PR #19 (draft, CI-wedge
observability; does not fix the wedge) stays open/unmerged; tags v0.20.0/v0.21.0
and prod xsha 2725ccb6... / mt-merge-server OFF were preserved and untouched.

Hard NO-list (still binding): no VM deletion/recreation, no resizing or paid
resources, no firewall changes, no SSH auth-policy changes, no unrelated
production modifications, no production compression changes, no transparent
HTTPS interception, no website access-control circumvention, no unrestricted
public proxies, no sandbox permission bypass, no branch-protection changes, no
version updates or releases, no destructive cleanup of historical evidence.
Never put SSH keys, GCP/VPN credentials, cookies, or server secrets (incl. any
bench token) in reports or pushed backups.

Tasks (in order; report infra blockers explicitly instead of waiting):
1. When SSH answers: bounded read-only diagnostic (vm_e75_state.sh /
   dmesg/journal/reboot/fs/inode/sshd/browser-containers/docker-storage/
   vmstat) — preserve sanitized evidence BEFORE remediation; determine whether
   E75 benchmarking contributed; terminate ONLY positively identified abandoned
   E75 benchmark processes; verify xray/mt-merge-server health. Classify the
   failure (OOM/reboot/fs/inode/sshd/accumulation/CPU/swap/storage/runner) with
   confidence; publish backup/execution-76/01-infrastructure-status update.
2. Redeploy the harness (includes campaign2.py/run_campaign2.sh v2). Scrapling
   campaign 8: pinned scrapling[fetchers]==0.5.4 + install + pip-freeze
   manifest, smoke (imports/browser start-stop/fixture fetch), then run via the
   durable runner (E75_SKIP_EXISTING=1, resume not repeat campaigns 1-7);
   verify exit status + artifacts (meta + results). 
3. Targeted reassessments only where remediable/shared-environment: trawl
   (process/API path), solverr (health/startup), byparr (resource isolation),
   browserless (/scrape 'elements' payload + isolation), crawl4ai (isolation).
   Same fixtures, no circumvention. fastcrw: retain security rejection unless a
   resolvable, independently verified allowlist path exists. firecrawl: reassess
   feasibility from actual resources only (no new resources); record deferral.
4. Refresh the ranking with valid data only (mt-bench-report; §8 weights,
   pre-defined normalization, sensitivity; per-op ladders; exclusion reasons;
   confidence/limitations). If only flaresolverr qualifies, state the fallback
   ladder has no second production-approved backend. Re-embed + republish
   milestone 03. Preserve all adapters/catalog entries.
5. M5: deploy the authenticated gateway (upload LOCAL-ONLY; deploy_gateway.sh
   on the VM; token.env 0600; placeholder replaced VM-locally only; systemd),
   verifying source identity, approved adapters, supervisor lifecycle, fallback
   policy, deadlines, breakers, auth, logging, resource limits, restart
   behavior; keep raw backend APIs private; no unauthenticated exposure.
   M7: run verify_gateway.sh live (SSRF at the network boundary incl. browser
   subresources/redirects, malformed/oversized/concurrency/timeout/session
   isolation) and obtain independent security acceptance before any external
   connectivity.
6. Companion: live GUI/prod-settings/under-load acceptance (default OFF,
   persistence, auto/manual, fallback, requested-vs-effective, health, honest
   states, 503 master_off, functional when enabled, MCP independence; ordinary
   tunnel traffic unchanged). Publish milestone 06 update.
7. ChatGPT plugin: with owner-approved exposure + independent security
   acceptance, configure the private connector (URL + bearer; tools
   webpage_fetch/webpage_backends) and verify tool discovery + invocation on
   the intended non-Codex surface. Do not treat local protocol tests as proof;
   do not claim unrestricted sandbox network access. If account linking needs
   owner interaction, give exact supported steps.
8. Integrate eligible changes only via a protected PR (feat/e77-* off main,
   CI 4/4, independent review, merge expected-head only); no version bump or
   release. Publish incremental readback-verified backup/execution-76 milestones
   (infrastructure diagnosis, recovered campaigns, corrected evidence, final
   ranking, gateway deployment, security acceptance, companion coexistence,
   plugin configuration, final report); secret-scan and redact tokens; keep
   upload/upload scripts LOCAL-ONLY.
9. Finish with the updated A-P report and a ready-to-paste E78 prompt. Do not
   call the live deployment complete until actually deployed and tested; report
   any remaining infrastructure blocker explicitly.
```
