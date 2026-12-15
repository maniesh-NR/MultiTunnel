"""Actual scrapling-based fetch used by scrapling_wrap (import lazily so the
wrapper starts even before scrapling is installed).

Engine policy: try StealthyFetcher (playwright) first; on ANY failure fall
back to the plain curl_cffi Fetcher so non-rendered fixtures still work.
The engine actually used is reported in the result for honest reporting."""


def _mk(page, engine):
    text = page.html_content or ""
    status = page.status
    return {"ok": status == 200, "status": status, "ctype": "text/html",
            "bytes": len(text), "text": text[:200000], "png": 0, "engine": engine,
            "error_class": None if status == 200 else f"origin_{status}"}


def fetch(url, render=False, wait=0):
    stealth_err = None
    try:
        from scrapling.fetchers import StealthyFetcher
        page = StealthyFetcher.fetch(url, headless=True, wait=wait or 1500,
                                     network_idle=True, timeout=25000)
        return _mk(page, "stealthy")
    except Exception as e:  # noqa: BLE001 - deliberate fallback ladder
        stealth_err = f"{type(e).__name__}: {e}"
    try:
        from scrapling.fetchers import Fetcher
        page = Fetcher.fetch(url, timeout=25000)
        res = _mk(page, "fetcher")
        if stealth_err:
            res["stealth_err"] = stealth_err[:200]
        return res
    except Exception as e:  # noqa: BLE001
        return {"ok": False, "status": None, "ctype": None, "bytes": 0,
                "text": f"{type(e).__name__}: {e}"[:300],
                "png": 0, "engine": "none",
                "error_class": type(e).__name__, "detail": str(e)[:300],
                "stealth_err": (stealth_err or "")[:200]}
