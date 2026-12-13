#!/usr/bin/env python3
"""E75 Crawl4AI library adapter wrapper. POST /crawl {url, wait} -> normalized.
Binds 127.0.0.1 only."""
import json, sys, asyncio
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer


async def do_crawl(url, wait):
    from crawl4ai import AsyncWebCrawler
    async with AsyncWebCrawler() as crawler:
        r = await crawler.arun(url, wait_for=f"css:#root, body", delay_before_return_ms=wait)
        md = getattr(r, "markdown", None)
        md = md if isinstance(md, str) else (md.raw_markdown if md else "")
        return {"ok": r.success, "status": r.status_code, "ctype": "text/html",
                "bytes": len(md or r.html or ""), "text": (md or r.html or "")[:200000],
                "error_class": None if r.success else (r.error_message or "failed")[:200]}


class H(BaseHTTPRequestHandler):
    def log_message(self, *a):
        pass

    def do_POST(self):
        n = int(self.headers.get("Content-Length", 0))
        body = json.loads(self.rfile.read(n) or b"{}")
        try:
            res = asyncio.run(do_crawl(body["url"], int(body.get("wait", 0))))
            out = json.dumps(res).encode()
        except Exception as e:
            out = json.dumps({"ok": False, "error_class": type(e).__name__, "text": str(e)[:300]}).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(out)))
        self.end_headers()
        self.wfile.write(out)


if __name__ == "__main__":
    port = int(sys.argv[1]) if len(sys.argv) > 1 else 28198
    ThreadingHTTPServer(("127.0.0.1", port), H).serve_forever()
