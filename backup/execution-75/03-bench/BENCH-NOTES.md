# E75 M3 benchmark evidence (owner-controlled fixtures only)

Harness: fixture_server.py (dual-bound 127.0.0.1:18500 + 172.17.0.1:18500, never 0.0.0.0,
deterministic bodies + sha256 manifest at /manifest.json), bench.py (8 cases x 5 warm trials +
concurrent4-static + malformed-url + slow-timeout + origin-500 probes), campaign.py (sequential,
one resource-heavy candidate at a time: docker --memory=700m --cpus=1.5 --shm-size=256m,
loopback port map 2819x, images removed after each candidate; venv wrappers for scrapling/crawl4ai;
npx crw-mcp stdio for fastcrw). Deployed to the GCP VM ~/e75-bench, campaign detached.

Run 1 (results-run1/): harness bug — probe URLs were built without the http:// scheme
("172.17.0.1:18500/..."), so every candidate failed with 0% success. Root cause confirmed by
per-record error classes (invalid_response / http_400 / origin_status_0 / URL validation errors).
Also: firecrawl compose picked the wrong file and hit a pre-existing 0.0.0.0:8080 listener;
scrapling venv lacked playwright; fastcrw first-run npx download exceeded the MCP init timeout.

Run 2 (results/): harness fixed (scheme added, crw init 300s, bench cap 2400s, scrapling
playwright install). flaresolverr and byparr benches hit the 2400s cap: per-request browser
launch under the 700m container cap on a swapping 952MB VM exceeds the 40s client timeout
(evidence: ~40s latencies, invalid_response, swap ~0.8-1.3GB, docker stats 165-259MiB/700MiB).
byparr ghcr tag v3.1.1 not found -> fell back to :latest (3.62GB). Container->fixture
reachability (172.17.0.1:18500) verified with a busybox pull-through.

Firecrawl: DEFERRED — v2.11.0 root docker-compose.yaml requires foundationdb + rabbitmq + redis
plus source-built api/playwright services; infeasible on the authorized 2vCPU/952MB/28GB VM
(no resizing allowed). Not scored; no fabricated measurements.

Planned: targeted flaresolverr re-run with TEST_URL pointed at the fixture (startup browser check
must not depend on external egress), results archived as run3.

All credentials/tokens are env-injected at runtime; the local bench token string is redacted here.
No SSH keys, GCP/VPN credentials, cookies, or server secrets appear in this directory.


## Runs 3-7 (added at milestone 4; harness fixes: bench detail field, browserless
## elements+waitUntil+raw-body, scrapling/crawl4ai venv deps, campaign pull retry,
## crw_mcp os.read, TEST_URL pointed at the fixture, scrapling[fetchers]==0.5.4 pin
## + scrapling install browsers + pip freeze manifest, interruption-tolerant
## run_campaign.sh + e75-campaign@.service with atomic meta + resume).
## Run3 (vm-results5): flaresolverr 1/44 ok (static 55.3s marker OK, rest 40-60s
##   timeouts under 700m cap on swapping 952MB VM); byparr rc124 all timeouts;
##   solverr health timeout/conn-reset; trawl health 200 but bench conn-refused;
##   browserless 408 timeouts 31-35s; scrapling ModuleNotFoundError (curl_cffi);
##   fastcrw empty (mcp eof).
## Run4 (vm-results6): scrapling missing playwright_blocker; fastcrw all 44 records
##   tool_error 'Access to 127.0.0.1 is not allowed' (crw-mcp binary hardcodes an
##   SSRF CIDR blocklist, no owner allowlist knob -> terminal destination denial).
## Run5 (campaign5): scrapling missing patchright (0.5.4 engine); crawl4ai rc124
##   again (60-83s timeouts, browser under swap).
## Run6/7 (campaign6/7): scrapling missing browserforge (0.5.4 fetchers extra chain:
##   browserforge, apify-fingerprint-datapoints, protego, anyio...). Full pinned set
##   scrapling[fetchers]==0.5.4 + scrapling install queued as run8 behind VM SSH
##   recovery (sshd banner stall observed 2026-12-15 ~05:00-12:00+; TCP/ICMP/443 OK).
## Best-of assembly: 03-bench/results-final (run3 for the five docker candidates,
##   run4 for fastcrw, run2 for crawl4ai; firecrawl result file excluded -> DEFERRED,
##   its compose evidence stays in campaign.jsonl). Ranking: 04-ranking/.
