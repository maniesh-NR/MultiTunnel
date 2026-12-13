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
