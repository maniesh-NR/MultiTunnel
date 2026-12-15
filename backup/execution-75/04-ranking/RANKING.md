# E75 M4 — eligibility gates + normalized ranking (owner-controlled fixtures only)

Source: `E75 M3 campaign results dir C:\Users\Maniesh\multitunnel-checkpoint-75-retrieval-gateway\05-integration\bench\results-final`. Weights (§8): correctness .30, reliability .20, latency .15, RAM .10, CPU .10, session .05, MCP-compat .05, maintenance .05. Normalization defined before ranking: min-max per metric across measured candidates; missing metrics score 0 and are recorded, never fabricated.

Gate order (before scoring): no warm data -> DEFERRED; overall success 0 -> REJECTED (correctness gate); bench rc=124 -> eligible with partial-data note; license -> APPROVED vs APPROVED WITH RESTRICTIONS (copyleft/SSPL: separate service only, never bundled).

## Global ranking (eligible first, then score)

| # | backend | class | eligible | score | detail |
|---|---------|-------|----------|-------|--------|
| 1 | flaresolverr | APPROVED (MIT) | True | 92.1 | benchmark hit the campaign time cap; partial data | warm=44 ok=1 errors={'invalid_response': 43, None: 1} |
| 2 | solverr | REJECTED (GPL-3.0) | False | 54.9 | correctness gate: 0% success on owner-controlled fixtures | warm=44 ok=0 errors={'invalid_response': 44} |
| 3 | trawl | REJECTED (AGPL-3.0) | False | 50.0 | correctness gate: 0% success on owner-controlled fixtures | warm=44 ok=0 errors={'invalid_response': 43, 'origin_status_0': 1} |
| 4 | byparr | REJECTED (GPL-3.0) | False | 44.7 | correctness gate: 0% success on owner-controlled fixtures | warm=44 ok=0 errors={'invalid_response': 44} |
| 5 | browserless | REJECTED (SSPL-1.0-or-commercial) | False | 44.6 | correctness gate: 0% success on owner-controlled fixtures | warm=44 ok=0 errors={None: 23, 'http_408': 14, 'http_400': 5, 'http_None': 2} |
| 6 | fastcrw | REJECTED (AGPL-3.0) | False | 35.0 | correctness gate: 0% success on owner-controlled fixtures | warm=44 ok=0 errors={'tool_error': 44} |
| 7 | crawl4ai | REJECTED (Apache-2.0) | False | 30.0 | correctness gate: 0% success on owner-controlled fixtures | warm=44 ok=0 errors={'invalid_response': 44} |
| 8 | scrapling | DEFERRED (BSD-3-Clause) | False | 0.0 | not benchmarked (no warm measurements recorded) | no result file |
| 9 | firecrawl | DEFERRED (AGPL-3.0) | False | 0.0 | not benchmarked (no warm measurements recorded) | no result file |

## Weight sensitivity (§8)
- latency+50%/correctness-50%: base top3=['flaresolverr'] alt top3=['flaresolverr'] -> STABLE

## Per-operation ladders (top 3 eligible per operation)
- extract: no eligible backend measured
- html: ['flaresolverr(34)']
- json: no eligible backend measured
- markdown: no eligible backend measured
- render: no eligible backend measured
- screenshot: no eligible backend measured
- xml: no eligible backend measured

## Candidate dispositions (install / smoke / bench / security)

- **flaresolverr** — install OK (docker v3.5.2, 1.07GB); health 200 @150s; bench 1/44 ok (static marker OK, 55.3s; rest 40-60s timeouts under 700m cap on swapping 952MB VM); recovery OK. MIT -> APPROVED. Only candidate passing the correctness gate.
- **trawl** — install OK (2.0.0, 3.48GB); health 200; bench ~0.5ms invalid_response (connection refused after start), 0/44 ok. AGPL -> REJECTED.
- **byparr** — install OK (only :latest exists, 3.62GB; v3.1.1 tag not found); bench rc124, all 40s timeouts, 0/44 ok; recovery 0 ok. GPL -> REJECTED on correctness gate (fixture-only; no circumvention attempted).
- **solverr** — :latest only (v1.9.2 not found, 2.44GB); health timeout, fast invalid_response (conn reset), 84MiB; 0/44 ok. GPL -> REJECTED.
- **browserless** — install OK (v2.66.0, 3.78GB); ?token= query auth OK, header 401; /scrape requires elements; bench medians 31-35s 408 timeouts, 0/44 ok. SSPL -> REJECTED (internal-only license anyway).
- **scrapling** — venv install remediation: scrapling 0.5.4 needs the [fetchers] extra set (click, curl_cffi, playwright, playwright-blocker, patchright, browserforge, apify-fingerprint-datapoints, anyio, protego) + `scrapling install` browsers. Runs 3-7 hit missing modules one at a time (curl_cffi, playwright_blocker, patchright, browserforge); run 8 with the pinned full set is queued behind VM SSH recovery. BSD -> pending.
- **crawl4ai** — venv v0.9.6 + playwright chromium; bench rc124 both runs, all 60-83s invalid_response timeouts (browser under swap on 952MB VM), 0/44 ok. Apache-2.0 -> REJECTED on correctness gate.
- **firecrawl** — DEFERRED: v2.11.0 root compose needs foundationdb+rabbitmq+redis+source builds; infeasible on authorized 2vCPU/952MB/28GB VM, no resizing allowed. Evidence in campaign.jsonl (compose_locate/compose_up). AGPL. No fabricated measurements.
- **fastcrw** — crw-mcp@0.56.0 (AGPL) binary hardcodes SSRF CIDR blocklist (0.0.0.0/8,10/8,127/8,169.254/16,172.16/12,...) with no owner-configurable allowlist (strings in binary; only CRW_API_URL/API_KEY/CONFIG env). All 44 warm records: tool_error 'Access to 127.0.0.1 is not allowed'. Destination denial is terminal -> REJECTED; never retried on other backends.

No credentials, tokens, SSH keys, cookies or server secrets appear in this directory.
