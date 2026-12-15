#!/usr/bin/env python3
"""E75 sequential candidate campaign. Runs on the VM under a supervised
runner (run_campaign.sh / e75-campaign@.service) — interruption tolerant:
unique run id, atomic meta file with pid/start/end/exit, incremental
results (bench.py appends+flushes), resume via E75_SKIP_EXISTING=1.\n\nE76 section 9 resource protection (v2): global watchdog (default
5400s), per-candidate watchdog (1800s), teardown in finally, docker
pids/tmpfs limits, resource snapshots, bounded log rotation."""
import json, os, pathlib, subprocess, sys, tempfile, threading, time

BENCH = pathlib.Path("/home/maniesh93/e75-bench")
RESULTS = BENCH / "results"
RESULTS.mkdir(exist_ok=True)

RUN_ID = os.environ.get("E75_RUN_ID") or time.strftime("run%Y%m%d-%H%M%S")
META = RESULTS / f"campaign-{RUN_ID}.meta.json"
SKIP_EXISTING = os.environ.get("E75_SKIP_EXISTING") == "1"
# E76 section 9 resource protection: global campaign deadline + per-candidate
# deadline. Defaults: 5400s global (VM headroom for SSH/Xray/OS/MultiTunnel),
# 1800s per candidate. Override via env.
GLOBAL_DEADLINE_S = int(os.environ.get("E75_GLOBAL_DEADLINE_S", "5400"))
CAND_DEADLINE_S = int(os.environ.get("E75_CAND_DEADLINE_S", "1800"))
threading.Thread(target=_watchdog_global, daemon=True).start()


def write_meta(**kw):
    data = {}
    if META.exists():
        try:
            data = json.loads(META.read_text())
        except Exception:
            data = {}
    data.update(kw)
    fd, tmp = tempfile.mkstemp(dir=RESULTS, suffix=".meta.tmp")
    with os.fdopen(fd, "w") as f:
        json.dump(data, f)
    os.replace(tmp, META)  # atomic


def sh(cmd, timeout=900, cwd=BENCH):
    try:
        return subprocess.run(cmd, shell=True, capture_output=True, text=True, timeout=timeout, cwd=cwd)
    except subprocess.TimeoutExpired as e:
        return subprocess.CompletedProcess(cmd, 124, "", f"TIMEOUT after {timeout}s")


def log(*a):
    print(*a, flush=True)


def _cleanup_resources(name, c):
    """Teardown for one candidate: containers, venv wrappers, host playwright
    browsers (venv candidates only; docker candidates are namespace-isolated)."""
    sh(f"docker rm -f e75-{name} 2>/dev/null")
    pf = BENCH / f"{name}.pid"
    if pf.exists():
        sh(f"kill $(cat {pf}) 2>/dev/null")
        pf.unlink(missing_ok=True)
    sh("pkill -f 'venv-scrapling/bin/chromium' 2>/dev/null || true")
    sh("pkill -f 'venv-crawl4ai/bin/chromium' 2>/dev/null || true")
    sh("pkill -f 'ms-playwright/chromium-*' 2>/dev/null || true")
    sh(f"rm -f {BENCH / (name + '-wrap.log')}")


def _rot(path, limit=2000000):
    try:
        if path.exists() and path.stat().st_size > limit:
            path.replace(path.with_suffix(path.suffix + ".1"))
    except OSError:
        pass


def _resources():
    return sh("free -m | head -2; df -h / | tail -1; vmstat 1 2 | tail -1").stdout.strip()


def _watchdog_global():
    time.sleep(GLOBAL_DEADLINE_S)
    write_meta(status="aborted-global-deadline", ended_ts=time.time(), exit=2,
               deadline_s=GLOBAL_DEADLINE_S)
    log(f"GLOBAL DEADLINE ({GLOBAL_DEADLINE_S}s) reached - cleaning all and aborting")
    _cleanup_resources("all", {})
    sys.stdout.flush()
    os._exit(2)


def _watchdog_cand(name, t0):
    if time.time() - t0 < CAND_DEADLINE_S:
        return
    write_meta(current_candidate=name, status="aborted-candidate-deadline",
              ended_ts=time.time(), exit=2, deadline_s=CAND_DEADLINE_S)
    log(f"CANDIDATE DEADLINE ({CAND_DEADLINE_S}s) reached for {name} - cleaning {name}")
    _cleanup_resources(name, {})
    sys.stdout.flush()
    os._exit(2)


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


def bench_run(name, cfg, timeout=None):
    p = BENCH / f"cfg-{name}.json"
    p.write_text(json.dumps(cfg))
    r = sh(f"python3 bench.py cfg-{name}.json results/{name}.jsonl",
           timeout=timeout or max(60, CAND_DEADLINE_S - 60))
    record(name, "bench", {"rc": r.returncode, "stdout_tail": r.stdout[-2500:],
                           "stderr_tail": r.stderr[-400:]})
    return r


def docker_cand(c):
    name = c["name"]
    img = c["image"]
    log(f"=== {name}: pulling {img}")
    t0 = time.time()
    r = sh(f"docker pull {img}", timeout=1200)
    for attempt in range(2):  # transient registry resets seen on this VM
        if r.returncode == 0:
            break
        time.sleep(5)
        log(f"pull retry {attempt + 1} for {img}: {r.stderr[-120:]}")
        r = sh(f"docker pull {img}", timeout=1200)
    if r.returncode != 0 and c.get("image_fallback"):
        img = c["image_fallback"]
        log(f"fallback pull {img}: {r.stderr[-150:]}")
        r = sh(f"docker pull {img}", timeout=1200)
        for attempt in range(2):
            if r.returncode == 0:
                break
            time.sleep(5)
            log(f"fallback pull retry {attempt + 1} for {img}: {r.stderr[-120:]}")
            r = sh(f"docker pull {img}", timeout=1200)
    pull_s = round(time.time() - t0, 1)
    size = sh(f"docker images --format '{{{{.Size}}}}' {img}").stdout.strip()
    record(name, "pull", {"image": img, "pull_s": pull_s, "size": size, "rc": r.returncode,
                          "err_tail": r.stderr[-200:]})
    if r.returncode != 0:
        return
    hp, cp = c["host_port"], c["cport"]
    env = " ".join(f"-e {e}" for e in c.get("env", []))
    r = sh(f"docker run -d --name e75-{name} --memory=700m --memory-swap=1500m "
           f"--cpus=1.5 --pids-limit=384 --shm-size=256m --tmpfs /tmp:rw,size=512m "
           f"-p 127.0.0.1:{hp}:{cp} {env} {img}", timeout=120)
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
        # Complete pinned fetcher dependency set per upstream metadata:
        # scrapling[fetchers]==0.5.4 pulls click, curl_cffi, playwright,
        # playwright-blocker, patchright, browserforge,
        # apify-fingerprint-datapoints, anyio, protego. `scrapling install`
        # fetches the browser binaries + system deps. Manifest preserved.
        r = sh(f"{pip} install -q 'scrapling[fetchers]==0.5.4' 2>&1 | tail -3; "
               f"{venv}/bin/scrapling install 2>&1 | tail -3 || true; "
               f"sudo -n {venv}/bin/playwright install --with-deps chromium 2>&1 | tail -2 "
               f"|| {venv}/bin/playwright install chromium 2>&1 | tail -2 || true; "
               f"{pip} freeze > {BENCH}/requirements-scrapling.txt 2>/dev/null || true",
               timeout=1800)
        record(name, "pip_install", {"rc": r.returncode, "tail": r.stdout[-300:] + r.stderr[-300:],
                                     "manifest": "requirements-scrapling.txt"})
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
    write_meta(run_id=RUN_ID, status="running", pid=os.getpid(),
               started_ts=time.time(), cmd=" ".join(sys.argv),
               skip_existing=SKIP_EXISTING)
    exit_code = 0
    try:
        cands = json.loads((BENCH / "candidates.json").read_text())
        only = sys.argv[1:] if len(sys.argv) > 1 else None
        for c in cands:
            if only and c["name"] not in only:
                continue
            if SKIP_EXISTING and (RESULTS / f"{c['name']}.jsonl").exists():
                log(f"########## SKIP {c['name']} (results exist, resume mode) ##########")
                continue
            log(f"########## CANDIDATE {c['name']} ##########")
            t0 = time.time()
            record(c["name"], "resource_start", {"resources": _resources()})
            threading.Thread(target=_watchdog_cand, args=(c["name"], t0), daemon=True).start()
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
            finally:
                _cleanup_resources(c["name"], c)
                record(c["name"], "resource_end", {"resources": _resources()})
            _rot(BENCH / f"{c['name']}-wrap.log")
            log(f"########## {c['name']} finished in {round(time.time()-t0,1)}s ##########")
        log("CAMPAIGN COMPLETE")
    except Exception as e:
        exit_code = 1
        write_meta(status="failed", error=f"{type(e).__name__}: {e}",
                   ended_ts=time.time(), exit=exit_code)
        log(f"CAMPAIGN FAILED: {type(e).__name__}: {e}")
        sys.exit(exit_code)
    write_meta(status="complete", ended_ts=time.time(), exit=0)
    log(f"CAMPAIGN COMPLETE run_id={RUN_ID}")


if __name__ == "__main__":
    main()
