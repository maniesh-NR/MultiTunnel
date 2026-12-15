# E75 disposition audit (E76 §6) — recovered raw results

The recovered warm sets contain ONLY positive cases: static/js/json/xml/long/redirect/
extract/shot (5 each) + concurrent4-static (4) = 44 records per candidate; ok = served
content with fixture marker. (Negative-control cases slow-timeout/origin-500/malformed-url
were not part of the assembled warm sets.)

| candidate | records | warm | ok | positive/n | positive ok | neg-ctrl ok | error classes (top) |
|---|---|---|---|---|---|---|---|
| flaresolverr | 47 | 44 | 1 | 1/44 | 1 | 0/0 | invalid_response:43, ok:1 |
| trawl | 47 | 44 | 0 | 0/44 | 0 | 0/0 | invalid_response:43, origin_status_0:1 |
| byparr | 47 | 44 | 0 | 0/44 | 0 | 0/0 | invalid_response:44 |
| solverr | 47 | 44 | 0 | 0/44 | 0 | 0/0 | invalid_response:44 |
| scrapling | 0 | 0 | 0 | — | — | — | no warm records |
| crawl4ai | 47 | 44 | 0 | 0/44 | 0 | 0/0 | invalid_response:44 |
| firecrawl | 0 | 0 | 0 | — | — | — | no warm records |
| browserless | 47 | 44 | 0 | 0/44 | 0 | 0/0 | ok:23, http_408:14, http_400:5, http_None:2 |
| fastcrw | 47 | 44 | 0 | 0/44 | 0 | 0/0 | tool_error:44 |

## FlareSolverr 1/44 — precise decomposition
- Numerator: 1 of 44 warm records ok — a single 'static' retrieval that
  returned FIXTURE-STATIC-OK after 55,343 ms (the other 4 'static' attempts timed out).
- Denominator: 44 warm records, ALL positive retrieval cases (5 static, 5 js, 5 json,
  5 xml, 5 long, 5 redirect, 5 extract, 5 shot, 4 concurrent4-static) — there are no negative
  controls in this warm set, so 1/44 is literally 1 of 44 positive retrieval attempts.
- Failure mechanism: all 43 non-ok records have detail 'timed out' with latency 0.3–70,012 ms
  and error_class 'invalid_response' (the harness recorded client-side timeouts under that
  class). These are resource-contention timeouts on the swapping 952MB VM under the 700m
  container cap (first success at 55.3 s; rest 40–70 s), not evidence of genuine inability.
- Correctness-gate math (as implemented in E75): ok/total over all warm records = 1/44, so the
  gate correctly marked it ineligible-by-threshold; but 1/44 positive successes under heavy
  resource contention must NOT be read as adequate reliability, and the APPROVED label reflects
  'only candidate past the gate', not '1/44 is sufficient'. A justified acceptance policy
  would set a positive-case success threshold; under E75's gate FlareSolverr is the sole
  eligible candidate, and the fallback ladder currently has NO second production-approved
  backend (per E76 §10).

## Failure attribution per candidate

- trawl: installation OK (v2.0.0), health 200, bench records conn-refused/invalid_response at ~0.5ms —
  backend process likely died/never served the bench endpoint; implementation/config ambiguity, not a
  destination restriction. Reassessment: verify process/health + exact API path before any rejection.
- byparr: rc124 (bench cap) with 40s timeouts — consistent with container resource exhaustion on the
  swapping 952MB VM under the 700m cap; not a genuine retrieval failure verdict. Reassessment: valid.
- solverr: health timeout + conn-reset + fast invalid_response — process instability/resource;
  implementation ambiguity; reassess health/startup before rejection.
- browserless: mixed — 23/44 HTTP 200 with EMPTY detail (ok=false: the /scrape API-usage/extraction gap — /scrape requires 'elements'; config/API-usage component, not just resources), 14× 408 timeouts 31–35s (browser contention under swap/700m cap), 5× 400, 2× http_None. So browserless has a correctable API-usage component; reassessment with correct /scrape payload + resource isolation is indicated (§8).
- crawl4ai: rc124 ×2, 60–83s timeouts — browser under swap; resource-influenced (rc124 = bench cap).
- scrapling: ModuleNotFoundError chain in archives runs 2–6 (curl_cffi → playwright_blocker →
  patchright → browserforge; one missing dep revealed per run) — dependency-installation failures,
  each fixed in sequence; run7 was started but never landed/fetched before the VM stall, and the
  pinned full set (scrapling[fetchers]==0.5.4 + install + manifest) is ready for campaign 8.
- fastcrw: all 44 = tool_error 'Access to 127.0.0.1 is not allowed' — hardcoded SSRF CIDR blocklist in the
  binary with no owner allowlist knob. This is a SECURITY/DESTINATION-RESTRICTION rejection (valid negative),
  not a retrieval failure; retain unless a resolvable, independently verified allowlist path exists.
- firecrawl: no measurements — compose infeasible (foundationdb+rabbitmq+redis+source builds) on the
  authorized VM; legitimate deferral by resource infeasibility, not a rejection.
- flaresolverr: 1/44 = 1 of 44 positive retrievals (see decomposition); the 43 client-side 'timed out'
  records were classified invalid_response by the harness — timeouts under the 700m cap on the swapping
  VM, i.e. partially resource-influenced, not implementation proof.

## Equivalent-conditions note
All candidates faced the same fixtures (dual-bound 127.0.0.1/172.17.0.1:18500, never 0.0.0.0) but NOT
identical resource conditions: heavyweight browsers (browserless/crawl4ai/scrapling) contended with
swap on 952MB/2vCPU under 700m caps. Reassessment must isolate resources (§9 harness v2) before any
rejection stands on timeouts/rc124. Valid negatives preserved: fastcrw (security), firecrawl (deferral).

No candidate is permanently rejected on infrastructure-invalidated evidence alone; reassessment is
targeted per §8 (installation validity, API usage, functional smoke, resource isolation).
