"""Actual scrapling-based fetch used by scrapling_wrap (import lazily so the
wrapper starts even before scrapling is installed)."""


def fetch(url, render=False, wait=0):
    try:
        from scrapling.fetchers import StealthyFetcher
        page = StealthyFetcher.fetch(url, headless=render, wait=wait, network_idle=True,
                                     timeout=25000)
        text = page.html_content or ""
        return {"ok": page.status == 200, "status": page.status,
                "ctype": "text/html", "bytes": len(text), "text": text[:200000],
                "png": 0, "error_class": None if page.status == 200 else f"origin_{page.status}"}
    except ImportError:
        from scrapling.fetchers import Fetcher
        page = Fetcher.fetch(url)
        text = page.html_content or ""
        return {"ok": page.status == 200, "status": page.status, "ctype": "text/html",
                "bytes": len(text), "text": text[:200000], "png": 0,
                "error_class": None if page.status == 200 else f"origin_{page.status}"}
