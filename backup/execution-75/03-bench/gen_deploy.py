import base64, json, pathlib, sys
sys.stdout.reconfigure(encoding="utf-8", errors="replace")

BENCH = pathlib.Path(r"C:\Users\Maniesh\multitunnel-checkpoint-75-retrieval-gateway\05-integration\bench")
OUT = pathlib.Path(r"C:\Users\Maniesh\multitunnel-checkpoint-75-retrieval-gateway\04-gcp-local\vm_e75_deploy_bench.sh")

files = {}
for name in ["fixture_server.py", "bench.py", "scrapling_wrap.py", "scrapling_fetcher.py",
             "crawl4ai_wrap.py", "crw_mcp.py", "campaign.py", "run_campaign.sh"]:
    files[name] = base64.b64encode((BENCH / name).read_bytes()).decode()

candidates = [
    {"name": "flaresolverr", "kind": "flaresolverr-family", "image": "ghcr.io/flaresolverr/flaresolverr:v3.5.2",
     "image_fallback": "ghcr.io/flaresolverr/flaresolverr:latest", "host_port": 28191, "cport": 8191,
     # TEST_URL points at the owner-controlled fixture so the startup browser
     # check does not depend on external egress (and never touches anything else).
     "env": ["LOG_LEVEL=info", "TEST_URL=http://172.17.0.1:18500/static.html"],
     "fixture_host": "172.17.0.1", "timeout_s": 45, "rm_image": True},
    {"name": "byparr", "kind": "flaresolverr-family", "image": "ghcr.io/thephaseless/byparr:v3.1.1",
     "image_fallback": "ghcr.io/thephaseless/byparr:latest", "host_port": 28192, "cport": 8191,
     "env": [], "fixture_host": "172.17.0.1", "timeout_s": 30, "rm_image": True},
    {"name": "solverr", "kind": "flaresolverr-family", "image": "ghcr.io/unseensnick/solverr:v1.9.2",
     "image_fallback": "ghcr.io/unseensnick/solverr:latest", "host_port": 28193, "cport": 8191,
     "env": [], "fixture_host": "172.17.0.1", "timeout_s": 30, "rm_image": True},
    {"name": "trawl", "kind": "flaresolverr-family", "image": "ghcr.io/germondai/trawl:2.0.0",
     "image_fallback": "ghcr.io/germondai/trawl:latest", "host_port": 28194, "cport": 8191,
     "env": ["MCP_ENABLED=true"], "fixture_host": "172.17.0.1", "timeout_s": 30, "rm_image": True},
    {"name": "browserless", "kind": "browserless", "image": "ghcr.io/browserless/chromium:v2.66.0",
     "image_fallback": "ghcr.io/browserless/chromium:latest", "host_port": 28195, "cport": 3000,
     "env": ["TOKEN=REDACTED-BENCH-TOKEN", "CONCURRENT=2", "TIMEOUT=30000"], "fixture_host": "172.17.0.1",
     "timeout_s": 30, "token": "REDACTED-BENCH-TOKEN", "rm_image": True},
    {"name": "firecrawl", "kind": "firecrawl", "image": "compose:firecrawl-v2.11.0",
     "host_port": 28196, "cport": 3002, "env": [], "fixture_host": "172.17.0.1",
     "auth": {"Authorization": "Bearer REDACTED-BENCH-TOKEN"}, "timeout_s": 40, "rm_image": True, "compose": True},
    {"name": "scrapling", "kind": "scrapling-wrap", "image": "venv", "host_port": 28197,
     "env": [], "fixture_host": "127.0.0.1", "timeout_s": 30, "rm_image": False},
    {"name": "crawl4ai", "kind": "crawl4ai-wrap", "image": "venv", "host_port": 28198,
     "env": [], "fixture_host": "127.0.0.1", "timeout_s": 40, "rm_image": False},
    {"name": "fastcrw", "kind": "crw-mcp", "image": "npm", "host_port": 28199,
     "env": [], "fixture_host": "127.0.0.1", "timeout_s": 30, "rm_image": False},
]

script = f"""#!/bin/bash
set -u
mkdir -p ~/e75-bench/results ~/e75-bench/venv-scrapling ~/e75-bench/venv-crawl4ai
cd ~/e75-bench
# durable campaign runner + systemd unit (interruption tolerance)
cat > ~/e75-bench/run_campaign.sh <<'RUNEOF'
{(BENCH / "run_campaign.sh").read_text()}RUNEOF
chmod +x ~/e75-bench/run_campaign.sh
sudo cat > /etc/systemd/system/e75-campaign@.service <<'UNITEOF'
{(BENCH / "e75-campaign@.service").read_text()}UNITEOF
sudo systemctl daemon-reload || true
python3 - <<'PYEOF'
import base64
files = {json.dumps(files)}
for name, b64 in files.items():
    open('/home/maniesh93/e75-bench/' + name, 'wb').write(base64.b64decode(b64))
print('harness files written')
PYEOF
cat > ~/e75-bench/candidates.json <<'JSONEOF'
{json.dumps(candidates, indent=1)}
JSONEOF
echo '== deploy done =='
ls -la ~/e75-bench
"""
OUT.write_text(script, encoding="utf-8")
print("wrote", OUT, len(script), "chars")
