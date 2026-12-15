
## Milestone 2 — corrected benchmark evidence (staged)
- 06-audit/E75-DISPOSITIONS-AUDIT.md: recovered raw results audited; the 44 warm
  records per candidate are ALL positive cases; flaresolverr 1/44 = 1 of 44
  positive retrievals (43 client-side 'timed out' recorded as invalid_response,
  0.3-70012 ms, resource-contention on the swapping VM); browserless has a
  23/44 HTTP-200-empty-detail API-usage component (/scrape needs 'elements')
  plus 408s; scrapling archives show the ModuleNotFoundError chain runs 2-6,
  run7 never landed; fastcrw = valid security negative; firecrawl = deferral.
  No candidate permanently rejected on infrastructure-invalidated evidence.
- harness v2 (campaign2.py + run_campaign2.sh): global/per-candidate deadlines
  with watchdogs, finally-teardown, docker pids-limit + tmpfs /tmp, resource
  snapshots, log rotation, outer timeout belt (RESOURCE-PROTECTION.md).
- scrapling campaign-8 readiness doc: pinned scrapling[fetchers]==0.5.4 set,
  smoke gate, resume-not-repeat instructions, manifest regeneration.
- VM still CONNECTION TIMEOUT at TCP level at staging time; no remote changes made.

## Milestones 01/03/07 — published (documentation/status)
- 01: connectivity CONNECTION TIMEOUT (no TCP accept); gcloud compute API
  SERVICE_DISABLED; runtime diagnosis blocked on SSH; nothing terminated/changed
  remotely; xray/mt-merge health unverified (blocked).
- 03: no new valid measurements; ranking unchanged with audit clarifications;
  effective fallback ladder = [flaresolverr] only; refresh triggers documented.
- 07: plugin config prepared + exact owner steps; NOT installed/invoked (no
  authorized exposure); local protocol test explicitly not treated as proof.

## Milestone 06 — companion integration (local evidence; live blocked)
Local 26/26 smoke covers default OFF/503 master_off, persistence fields, auto vs
manual, optional fallback, requested-vs-effective backend, health reporting,
honest unavailable/rejected states, functional-when-enabled, MCP independence.
Ordinary tunnel unchanged: PR #35 additive default-disabled settings + card,
tunnel paths untouched (diff-reviewed). Live GUI/prod-settings/under-load checks
require the VM (blocked) and are not claimed.

## Milestone 08 — E76 final report (sealed, infra-blocked)
VM unreachable (SSH CONNECTION TIMEOUT; compute API SERVICE_DISABLED). All
locally-actionable work complete: disposition audit (1/44 decomposed; no
permanent rejection on infra-invalidated evidence), harness v2 resource
protection, scrapling campaign-8 readiness, ranking refresh status (no new
valid data; ladder = [flaresolverr] only), companion local acceptance (26/26),
plugin config prepared (not installed/invoked). Milestones 01/02/03/06/07
published+verified; 04/05 (deploy/security) and live bits remain blocked on
SSH. Report + E77 prompt in 05-integration/ and 08-final-report/.
