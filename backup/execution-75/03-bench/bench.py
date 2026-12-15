#!/usr/bin/env python3
"""E75 standardized benchmark harness.
Usage: bench.py <candidate.json> <results.jsonl>
Candidate config: {"name", "base", "kind", "auth", "cases"(optional override), "timeout_s"}
Normalized probe result: {ok, status, ctype, bytes, latency_ms, text, markers_ok, error_class}
Only owner-controlled fixture destinations (127.0.0.1 / docker-gw 172.17.0.1) are used.
"""
import json, sys, time, hashlib, threading, urllib.request, urllib.error, subprocess, statistics

FIXTURE_HOST_LOCAL = "127.0.0.1"
FIXTURE_PORT = 18500
GW = "172.17.0.1"

CASES = [
    {"id": "static", "path": "/static.html", "marker": "FIXTURE-STATIC-OK", "op": "html"},
    {"id": "js", "path": "/js.html", "marker": "FIXTURE-JS-OK", "op": "render"},
    {"id": "json", "path": "/data.json", "marker": "FIXTURE-JSON-OK", "op": "json"},
    {"id": "xml", "path": "/data.xml", "marker": "FIXTURE-XML-OK", "op": "xml"},
    {"id": "long", "path": "/long.html", "marker": "END-TOKEN-0ff3", "op": "html"},
    {"id": "redirect", "path": "/redirect", "marker": "FIXTURE-STATIC-OK", "op": "html"},
    {"id": "extract", "path": "/extract.html", "marker": "TOTAL-139.23", "op": "extract"},
    {"id": "shot", "path": "/shot.html", "marker": "SHOT-MARKER-7f3a", "op": "screenshot"},
]


def http_json(url, body=None, headers=None, timeout=30):
    data = json.dumps(body).encode() if body is not None else None
    req = urllib.request.Request(url, data=data, method="POST" if data else "GET",
                                 headers={"Content-Type": "application/json", **(headers or {})})
    t0 = time.perf_counter()
    try:
        with urllib.request.urlopen(req, timeout=timeout) as r:
            raw = r.read()
            return time.perf_counter() - t0, r.status, dict(r.headers), raw
    except urllib.error.HTTPError as e:
        return time.perf_counter() - t0, e.code, dict(e.headers or {}), e.read()
    except Exception as e:
        return time.perf_counter() - t0, None, {}, str(e).encode()


def probe_flaresolverr_family(cfg, url, op, timeout_s):
    """FlareSolverr / Byparr / Solverr / TRAWL /v1 request.get (TRAWL also supports it)."""
    body = {"cmd": "request.get", "url": url, "maxTimeout": int(timeout_s * 1000)}
    dt, status, hdrs, raw = http_json(cfg["base"].rstrip("/") + "/v1", body,
                                      cfg.get("auth"), timeout_s + 10)
    try:
        j = json.loads(raw)
    except Exception:
        return {"ok": False, "status": status, "latency_ms": dt * 1000, "error_class": "invalid_response",
                "text": raw[:500].decode("utf-8", "replace")}
    sol = j.get("solution") or {}
    resp = sol.get("response") or ""
    cookies = sol.get("cookies")
    return {"ok": status == 200 and sol.get("status") == 200,
            "status": sol.get("status"), "ctype": "text/html", "bytes": len(resp),
            "latency_ms": dt * 1000, "text": resp, "cookies": bool(cookies),
            "error_class": None if sol.get("status") == 200 else f"origin_status_{sol.get('status')}"}


def probe_browserless(cfg, url, op, timeout_s):
    tok = cfg.get("token", "")
    if op == "screenshot":
        body = {"url": url, "elements": [], "options": {"type": "png", "fullPage": False}}
        ep = "/screenshot"
    else:
        # browserless v2 schema requires "elements" (array) in the body
        body = {"url": url, "elements": [],
                "gotoOptions": {"waitUntil": "load", "timeout": int(timeout_s * 1000)}}
        ep = "/scrape"
    dt, status, hdrs, raw = http_json(
        f"{cfg['base'].rstrip('/')}{ep}?token={tok}", body, None, timeout_s + 15)
    try:
        j = json.loads(raw)
    except Exception:
        return {"ok": False, "status": status, "latency_ms": dt * 1000,
                "error_class": "invalid_response" if status == 200 else f"http_{status}",
                "text": raw[:500].decode("utf-8", "replace")}
    if ep == "/screenshot":
        import base64
        png = base64.b64decode(j.get("data", "")) if isinstance(j.get("data"), str) else raw
        return {"ok": status == 200 and len(png) > 1000, "status": status, "ctype": "image/png",
                "bytes": len(png), "latency_ms": dt * 1000, "text": "", "png": len(png),
                "error_class": None if status == 200 else f"http_{status}"}
    data = j.get("data") or {}
    md = data.get("markdown") or ""
    html = data.get("html") or ""
    text = md or html
    if status != 200:
        # keep the raw body so 4xx schema mismatches are diagnosable
        text = raw[:500].decode("utf-8", "replace")
    return {"ok": status == 200 and bool(md or html), "status": status,
            "ctype": data.get("contentType", "text/html"), "bytes": len(md or html),
            "latency_ms": dt * 1000, "text": (md or html) if status == 200 else text,
            "error_class": None if status == 200 else f"http_{status}"}


def probe_firecrawl(cfg, url, op, timeout_s):
    fmt = ["markdown", "html"] if op != "screenshot" else ["screenshot"]
    body = {"url": url, "formats": fmt, "timeout": int(timeout_s * 1000)}
    dt, status, hdrs, raw = http_json(cfg["base"].rstrip("/") + "/v1/scrape", body,
                                      cfg.get("auth"), timeout_s + 20)
    try:
        j = json.loads(raw)
    except Exception:
        return {"ok": False, "status": status, "latency_ms": dt * 1000,
                "error_class": "invalid_response" if status == 200 else f"http_{status}",
                "text": raw[:500].decode("utf-8", "replace")}
    if not j.get("success"):
        return {"ok": False, "status": status, "latency_ms": dt * 1000,
                "error_class": j.get("error", "origin_error"), "text": ""}
    d = j.get("data") or {}
    text = d.get("markdown") or d.get("html") or ""
    shot = d.get("screenshot")
    return {"ok": True, "status": status, "ctype": "text/html", "bytes": len(text),
            "latency_ms": dt * 1000, "text": text, "png": len(shot) if shot else 0,
            "error_class": None}


def probe_scrapling_wrap(cfg, url, op, timeout_s):
    """Local wrapper service exposing POST /fetch {url, render} implemented with scrapling lib."""
    body = {"url": url, "render": op in ("render", "screenshot"), "wait": 1500}
    dt, status, hdrs, raw = http_json(cfg["base"].rstrip("/") + "/fetch", body, None, timeout_s + 15)
    try:
        j = json.loads(raw)
    except Exception:
        return {"ok": False, "status": status, "latency_ms": dt * 1000, "error_class": "invalid_response",
                "text": raw[:500].decode("utf-8", "replace")}
    return {"ok": j.get("ok", False), "status": j.get("status"), "ctype": j.get("ctype", "text/html"),
            "bytes": j.get("bytes", 0), "latency_ms": dt * 1000, "text": j.get("text", ""),
            "png": j.get("png", 0), "error_class": j.get("error_class")}


def probe_crawl4ai_wrap(cfg, url, op, timeout_s):
    body = {"url": url, "wait": 1500}
    dt, status, hdrs, raw = http_json(cfg["base"].rstrip("/") + "/crawl", body, None, timeout_s + 20)
    try:
        j = json.loads(raw)
    except Exception:
        return {"ok": False, "status": status, "latency_ms": dt * 1000, "error_class": "invalid_response",
                "text": raw[:500].decode("utf-8", "replace")}
    return {"ok": j.get("ok", False), "status": 200, "ctype": "text/html", "bytes": len(j.get("markdown", "")),
            "latency_ms": dt * 1000, "text": j.get("markdown", "") or j.get("html", ""),
            "error_class": j.get("error_class")}


def probe_crw_cli(cfg, url, op, timeout_s):
    t0 = time.perf_counter()
    try:
        r = subprocess.run(["npx", "-y", "crw-mcp@0.56.0", "crawl", url],
                           capture_output=True, timeout=timeout_s + 10, cwd="/home/maniesh93/e75-bench")
        dt = time.perf_counter() - t0
        out = r.stdout.decode("utf-8", "replace") + r.stderr.decode("utf-8", "replace")
        return {"ok": r.returncode == 0 and len(out) > 50, "status": r.returncode,
                "ctype": "text/markdown", "bytes": len(out), "latency_ms": dt * 1000,
                "text": out[:20000], "error_class": None if r.returncode == 0 else f"cli_rc_{r.returncode}"}
    except subprocess.TimeoutExpired:
        return {"ok": False, "status": None, "latency_ms": (time.perf_counter() - t0) * 1000,
                "error_class": "timeout", "text": ""}


_CRW_SESSIONS = {}


def probe_crw_mcp(cfg, url, op, timeout_s):
    """fastCRW via persistent MCP stdio session (npx crw-mcp). Cold start measured on first use."""
    import crw_mcp
    key = cfg["name"]
    if key not in _CRW_SESSIONS:
        t0 = time.perf_counter()
        s = crw_mcp.McpStdio(["npx", "-y", f"crw-mcp@{cfg.get('version', '0.56.0')}"],
                             cwd="/home/maniesh93/e75-bench")
        s.initialize(timeout=300)
        tools = s.tools()
        cand = [t for t in tools if any(k in t["name"].lower() for k in ("crawl", "fetch", "scrape", "read"))]
        tool = cand[0] if cand else tools[0]
        props = (tool.get("inputSchema") or {}).get("properties", {})
        url_field = next((k for k in props if "url" in k.lower()), next(iter(props), "url"))
        _CRW_SESSIONS[key] = (s, tool["name"], url_field, time.perf_counter() - t0)
    s, tool, url_field, cold = _CRW_SESSIONS[key]
    dt = time.perf_counter()
    try:
        r = s.call_tool(tool, {url_field: url}, timeout=timeout_s + 30)
        dt = (time.perf_counter() - dt) * 1000
        res = r.get("result", {})
        content = res.get("content", [])
        text = "".join(c.get("text", "") for c in content if c.get("type") == "text")
        return {"ok": not res.get("isError", False) and len(text) > 20, "status": 200,
                "ctype": "text/markdown", "bytes": len(text), "latency_ms": dt,
                "text": text[:20000], "error_class": "tool_error" if res.get("isError") else None,
                "cold_start_s": cold}
    except Exception as e:
        return {"ok": False, "status": None, "latency_ms": (time.perf_counter() - dt) * 1000,
                "error_class": type(e).__name__, "text": ""}


PROBES = {
    "flaresolverr-family": probe_flaresolverr_family,
    "browserless": probe_browserless,
    "firecrawl": probe_firecrawl,
    "scrapling-wrap": probe_scrapling_wrap,
    "crawl4ai-wrap": probe_crawl4ai_wrap,
    "crw-cli": probe_crw_cli,
    "crw-mcp": probe_crw_mcp,
}


def sample_resources(cfg):
    """Best-effort RSS of the candidate (docker container or pid)."""
    out = {}
    name = cfg.get("container") or cfg.get("proc")
    if cfg.get("container"):
        r = subprocess.run(["docker", "stats", "--no-stream", "--format",
                            "{{.MemUsage}}|{{.CPUPerc}}", cfg["container"]],
                           capture_output=True, text=True)
        if r.returncode == 0:
            mem, cpu = r.stdout.strip().split("|")
            out = {"mem": mem, "cpu": cpu}
    elif cfg.get("pidfile"):
        try:
            pid = open(cfg["pidfile"]).read().strip()
            with open(f"/proc/{pid}/status") as f:
                for line in f:
                    if line.startswith("VmRSS"):
                        out["mem"] = line.split()[1] + "kB"
        except Exception:
            pass
    return out


def run_case(probe, cfg, case, fixture_base, warm=False):
    url = f"http://{fixture_base}:{FIXTURE_PORT}{case['path']}"
    res = probe(cfg, url, case["op"], cfg.get("timeout_s", 25))
    text = res.get("text") or ""
    marker_ok = case["marker"] in text
    sha_ok = None
    if case["id"] in ("static", "json", "xml"):
        pass  # marker check suffices; sha recorded from manifest at report time
    ok = res.get("ok", False) and marker_ok
    if case["op"] == "screenshot":
        ok = res.get("ok", False) and res.get("png", 0) > 1000
    return {"case": case["id"], "op": case["op"], "warm": warm, "ok": ok,
            "marker_ok": marker_ok, "status": res.get("status"),
            "latency_ms": round(res.get("latency_ms", 0), 1), "bytes": res.get("bytes", 0),
            "ctype": res.get("ctype"), "error_class": res.get("error_class"),
            "detail": (res.get("text") or "")[:300],
            "resources": sample_resources(cfg)}


def main():
    cfg = json.load(open(sys.argv[1]))
    outpath = sys.argv[2]
    probe = PROBES[cfg["kind"]]
    fixture_base = cfg.get("fixture_host", FIXTURE_HOST_LOCAL)
    results = []
    f = open(outpath, "a")

    def emit(rec):
        rec["candidate"] = cfg["name"]
        rec["ts"] = time.time()
        f.write(json.dumps(rec) + "\n")
        f.flush()
        results.append(rec)

    # warm series: 5 trials per case
    for case in CASES:
        if case["id"] not in cfg.get("cases", [c["id"] for c in CASES]):
            continue
        for i in range(5):
            emit(run_case(probe, cfg, case, fixture_base, warm=True))
    # concurrency: 4 parallel static requests
    conc = []
    def worker():
        conc.append(run_case(probe, cfg, CASES[0], fixture_base, warm=True))
    ths = [threading.Thread(target=worker) for _ in range(4)]
    t0 = time.perf_counter()
    for t in ths: t.start()
    for t in ths: t.join()
    for r in conc:
        r["case"] = "concurrent4-static"
        r["wall_ms"] = round((time.perf_counter() - t0) * 1000, 1)
        emit(r)
    # malformed input
    res = probe(cfg, "not-a-valid-url", "html", 10)
    emit({"case": "malformed-url", "ok": not res.get("ok"), "status": res.get("status"),
          "latency_ms": round(res.get("latency_ms", 0), 1), "error_class": res.get("error_class")})
    # timeout behavior (slow endpoint, client timeout via short maxTimeout)
    res = probe(cfg, f"http://{fixture_base}:{FIXTURE_PORT}/slow", "html", 3)
    emit({"case": "slow-timeout", "ok": False, "error_class": res.get("error_class") or "no_timeout?",
          "latency_ms": round(res.get("latency_ms", 0), 1), "status": res.get("status")})
    # origin 500
    res = probe(cfg, f"http://{fixture_base}:{FIXTURE_PORT}/status/500", "html", 15)
    emit({"case": "origin-500", "ok": False, "status": res.get("status"),
          "error_class": res.get("error_class"), "latency_ms": round(res.get("latency_ms", 0), 1)})
    f.close()
    # summary
    lat = {}
    for r in results:
        if r.get("warm") and r.get("case") in lat:
            lat[r["case"]].append(r["latency_ms"])
        elif r.get("warm"):
            lat[r["case"]] = [r["latency_ms"]]
    summ = {c: {"median": round(statistics.median(v), 1),
                "p95": round(sorted(v)[max(0, int(len(v) * 0.95) - 1)], 1),
                "n": len(v)} for c, v in lat.items()}
    oks = {}
    for r in results:
        if r.get("warm"):
            oks.setdefault(r["case"], []).append(bool(r["ok"]))
    summ["success_rate"] = {c: round(sum(oks[c]) / len(oks[c]), 3) for c in oks}
    summ["concurrent4_ok"] = sum(1 for r in results if r["case"] == "concurrent4-static" and r["ok"])
    print(json.dumps({"candidate": cfg["name"], "summary": summ}, indent=1))


if __name__ == "__main__":
    main()
