# E76 §10 — ranking refresh status

No new VALID measurements exist yet: scrapling campaign 8 and any targeted
reassessments require the VM (currently unreachable). Therefore the ranking is
NOT refreshed with unverified data. Standing valid data = E75 recovered results
(see 02-corrected-benchmark-evidence/audit/E75-DISPOSITIONS-AUDIT.md).

Current effective ranking (valid data only):
1. flaresolverr 92.1 — the ONLY eligible candidate (1/44 positive retrievals;
   gate-threshold eligible; honest caveat: heavy resource-contention timeouts).
2. All others ineligible/excluded with reasons (audit): trawl/byparr/solverr/
   browserless/crawl4ai = evidence infrastructure- or API-usage-influenced,
   NOT permanently rejected (reassessment pending VM); fastcrw = valid security
   negative (hardcoded SSRF blocklist, no allowlist); firecrawl = deferral
   (compose infeasible on authorized VM); scrapling = no measurements (blocked).

Effective fallback ladder today: [flaresolverr] only — per §10, the implemented
ladder currently has NO second production-approved backend. All adapters and
catalog entries are preserved for future reassessment (no backend removed).

Refresh triggers: campaign 8 results (scrapling) and any successful targeted
rerun (trawl/solverr/byparr/browserless/crawl4ai with corrected API usage +
resource isolation) -> regenerate via mt-bench-report (weights/normalization
/sensitivity unchanged, §8), re-embed, re-run sensitivity, republish milestone.
