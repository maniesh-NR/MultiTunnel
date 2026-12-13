#!/usr/bin/env python3
"""E75 sequential candidate campaign. Runs on the VM detached.
One resource-heavy candidate at a time; records everything to results/."""
import json, pathlib, subprocess, time

BENCH = pathlib.Path("/home/maniesh93/e75-bench")
RESULTS = BENCH / "results"
RESULTS.mkdir(exist_ok=True)


def sh(cmd, timeout=900, cwd=BENCH):
    try:
        return subprocess.run(cmd, shell=True, capture_output=True, text=True, timeout=timeout, cwd=cwd)
    except subprocess.TimeoutExpired as e:
        return subprocess.CompletedProcess(cmd, 124, "", f"TIMEOUT after {timeout}s")


def log(*a):
    print(*a, flush=True)


def record(name, phase, data):
    data.update({"candidate": name, "phase": phase, "ts": time.time(),
                 "disk_free": sh("df -h / | tail -1").stdout.strip()})
    with open(RESULTS / "campaign.jsonl", "a") as f:
        f.write(json.dumps(data) + "\n")
    log(f"[{name}] {phase}: {json.dumps(data)[:400]}")


def wait_health(base, timeout=150):
    t0 = time.time()
    while time.time() - t0 < timeout:
        r = sh(f"curl -s -o /dev/null -w '%{{http_code}}' -m 3 {base}")
        code = r.stdout.strip()
        if code and code != "000":
            return round(time.time() - t0, 1), code
        time.sleep(2)
    return None, "timeout"


def bench_run(name, cfg):
    p = BENCH / f"cfg-{name}.json"
    p.write_text(json.dumps(cfg))
    r = sh(f"python3 bench.py cfg-{name}.json results/{name}.jsonl", timeout=2400)
    record(name, "bench", {"rc": r.returncode, "stdout_tail": r.stdout[-2500:],
                           "stderr_tail": r.stderr[-400:]})
    return r


def docker_cand(c):
    name = c["name"]
    img = c["image"]
    log(f"=== {name}: pulling {img}")
    t0 = time.time()
    r = sh(f"docker pull {img}", timeout=1200)
    if r.returncode != 0 and c.get("image_fallback"):
        img = c["image_fallback"]
        log(f"fallback pull {img}: {r.stderr[-150:]}")
        r = sh(f"docker pull {img}", timeout=1200)
    pull_s = round(time.time() - t0, 1)
    size = sh(f"docker images --format '{{{{.Size}}}}' {img}").stdout.strip()
    record(name, "pull", {"image": img, "pull_s": pull_s, "size": size, "rc": r.returncode,
                          "err_tail": r.stderr[-200:]})
    if r.returncode != 0:
        return
    hp, cp = c["host_port"], c["cport"]
    env = " ".join(f"-e {e}" for e in c.get("env", []))
    r = sh(f"docker run -d --name e75-{name} --memory=700m --memory-swap=1500m --cpus=1.5 "
           f"--shm-size=256m -p 127.0.0.1:{hp}:{cp} {env} {img}", timeout=120)
    if r.returncode != 0:
        record(name, "start", {"error": r.stderr[-300:]})
        return
    cold, code = wait_health(f"http://127.0.0.1:{hp}/", 180)
    record(name, "start", {"cold_start_s": cold, "health_code": code})
    cfg = {"name": name, "kind": c["kind"], "base": f"http://127.0.0.1:{hp}",
           "container": f"e75-{name}", "fixture_host": c["fixture_host"],
           "timeout_s": c.get("timeout_s", 30)}
    if c.get("auth"):
        cfg["auth"] = c["auth"]
    if c.get("token"):
        cfg["token"] = c["token"]
    bench_run(name, cfg)
    # recovery: kill + restart + single-case probe
    sh(f"docker kill e75-{name}")
    time.sleep(2)
    sh(f"docker start e75-{name}")
    cold2, code2 = wait_health(f"http://127.0.0.1:{hp}/", 180)
    cfg2 = dict(cfg)
    cfg2["cases"] = ["static"]
    p = BENCH / f"cfg-{name}-recovery.json"
    p.write_text(json.dumps(cfg2))
    r = sh(f"python3 bench.py cfg-{name}-recovery.json results/{name}-recovery.jsonl", timeout=400)
    record(name, "recovery", {"restart_s": cold2, "health_code": code2, "bench_rc": r.returncode})
    st = sh(f"docker stats --no-stream --format '{{{{.MemUsage}}}}|{{{{.CPUPerc}}}}' e75-{name}").stdout.strip()
    record(name, "final_stats", {"stats": st})
    sh(f"docker stop e75-{name}; docker rm -f e75-{name}")
    if c.get("rm_image"):
        sh(f"docker image rm {img}")
    record(name, "done", {})


def venv_cand(c):
    name = c["name"]
    venv = BENCH / f"venv-{name}"
    if not (venv / "bin" / "python").exists():
        r = sh(f"python3 -m venv {venv}", timeout=300)
        record(name, "venv_create", {"rc": r.returncode})
    pip = str(venv / "bin" / "pip")
    if name == "scrapling":
        r = sh(f"{pip} install -q scrapling playwright 2>&1 | tail -3; "
               f"sudo -n {venv}/bin/playwright install --with-deps chromium 2>&1 | tail -2 "
               f"|| {venv}/bin/playwright install chromium 2>&1 | tail -2 || true",
               timeout=1800)
        record(name, "pip_install", {"rc": r.returncode, "tail": r.stdout[-300:] + r.stderr[-300:]})
        wrap, port = "scrapling_wrap.py", c["host_port"]
    else:
        r = sh(f"{pip} install -q crawl4ai 2>&1 | tail -3; {venv}/bin/crawl4ai-setup 2>&1 | tail -3 || true",
               timeout=1800)
        record(name, "pip_install", {"rc": r.returncode, "tail": r.stdout[-300:] + r.stderr[-300:]})
        wrap, port = "crawl4ai_wrap.py", c["host_port"]
    pidfile = BENCH / f"{name}.pid"
    sh(f"nohup {venv}/bin/python {wrap} {port} > {name}-wrap.log 2>&1 & echo $! > {pidfile}; disown")
    cold, code = wait_health(f"http://127.0.0.1:{port}/", 30)  # wrap has no GET; just check port
    r = sh(f"ss -ltn | grep ':{port}' && echo UP || echo DOWN")
    record(name, "start", {"port_check": r.stdout.strip(), "cold_s": cold})
    cfg = {"name": name, "kind": c["kind"], "base": f"http://127.0.0.1:{port}",
           "pidfile": str(pidfile), "fixture_host": c["fixture_host"], "timeout_s": c.get("timeout_s", 30)}
    bench_run(name, cfg)
    # recovery: kill wrapper, restart, single-case
    sh(f"kill $(cat {pidfile}) 2>/dev/null; sleep 1")
    sh(f"nohup {venv}/bin/python {wrap} {port} > {name}-wrap.log 2>&1 & echo $! > {pidfile}; disown")
    time.sleep(2)
    cfg2 = dict(cfg)
    cfg2["cases"] = ["static"]
    p = BENCH / f"cfg-{name}-recovery.json"
    p.write_text(json.dumps(cfg2))
    r = sh(f"python3 bench.py cfg-{name}-recovery.json results/{name}-recovery.jsonl", timeout=400)
    record(name, "recovery", {"bench_rc": r.returncode})
    sh(f"kill $(cat {pidfile}) 2>/dev/null")
    record(name, "done", {})


def npm_cand(c):
    name = c["name"]
    cfg = {"name": name, "kind": "crw-mcp", "version": "0.56.0", "fixture_host": c["fixture_host"],
           "timeout_s": c.get("timeout_s", 30)}
    bench_run(name, cfg)
    cfg2 = dict(cfg)
    cfg2["cases"] = ["static"]
    p = BENCH / f"cfg-{name}-recovery.json"
    p.write_text(json.dumps(cfg2))
    r = sh(f"python3 bench.py cfg-{name}-recovery.json results/{name}-recovery.jsonl", timeout=400)
    record(name, "recovery", {"bench_rc": r.returncode})
    record(name, "done", {})


def firecrawl_compose(c):
    name = "firecrawl"
    repo = BENCH / "firecrawl-src"
    if not repo.exists():
        r = sh("git clone --depth 1 --branch v2.11.0 https://github.com/firecrawl/firecrawl.git firecrawl-src",
               timeout=600)
        record(name, "clone", {"rc": r.returncode, "tail": r.stderr[-200:]})
    # locate compose file: prefer the root compose, include .yaml variants
    r = sh("ls firecrawl-src/docker-compose.y*ml firecrawl-src/apps/*/docker-compose.y*ml 2>/dev/null; "
           "find firecrawl-src -maxdepth 3 -name 'docker-compose.y*ml' | head -8")
    log(f"[{name}] compose candidates: {r.stdout}")
    record(name, "compose_locate", {"files": r.stdout})
    compose = r.stdout.strip().splitlines()[0] if r.stdout.strip() else None
    if not compose:
        record(name, "done", {"status": "no-compose-file"})
        return
    env = ("PORT=3002 HOST=0.0.0.0 USE_DB_AUTHENTICATION=false "
           "REDIS_URL=redis://redis:6379 REDIS_RATE_LIMIT_URL=redis://redis:6379 "
           "PLAYWRIGHT_MICROSERVICE_URL=http://playwright-service:3000 "
           "NUM_WORKERS_PER_QUEUE=1 LOGGING_LEVEL=ERROR")
    r = sh(f"cd {compose.rsplit('/',1)[0]} && env {env} docker compose -f {compose.rsplit('/',1)[1]} up -d 2>&1 | tail -5",
           timeout=1800)
    record(name, "compose_up", {"rc": r.returncode, "tail": (r.stdout + r.stderr)[-600:]})
    cold, code = wait_health("http://127.0.0.1:28196/", 300)
    record(name, "start", {"cold_start_s": cold, "health_code": code})
    cfg = {"name": name, "kind": c["kind"], "base": "http://127.0.0.1:28196",
           "fixture_host": c["fixture_host"], "timeout_s": c.get("timeout_s", 40),
           "auth": c.get("auth")}
    bench_run(name, cfg)
    sh(f"cd {compose.rsplit('/',1)[0]} && docker compose -f {compose.rsplit('/',1)[1]} down -v 2>/dev/null")
    record(name, "done", {})


def main():
    cands = json.loads((BENCH / "candidates.json").read_text())
    only = __import__("sys").argv[1:] if len(__import__("sys").argv) > 1 else None
    for c in cands:
        if only and c["name"] not in only:
            continue
        log(f"########## CANDIDATE {c['name']} ##########")
        t0 = time.time()
        try:
            if c.get("compose"):
                firecrawl_compose(c)
            elif c["image"] == "venv":
                venv_cand(c)
            elif c["image"] == "npm":
                npm_cand(c)
            else:
                docker_cand(c)
        except Exception as e:
            record(c["name"], "error", {"error": f"{type(e).__name__}: {e}"})
        log(f"########## {c['name']} finished in {round(time.time()-t0,1)}s ##########")
    log("CAMPAIGN COMPLETE")


if __name__ == "__main__":
    main()
