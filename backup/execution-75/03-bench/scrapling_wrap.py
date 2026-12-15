#!/usr/bin/env python3
"""E75 scrapling library adapter wrapper (bench + later gateway use).
POST /fetch {url, render, wait} -> {ok,status,ctype,bytes,text,png,error_class}
Binds 127.0.0.1 only."""
import json, sys
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer


def do_fetch(url, render, wait):
    from scrapling_fetcher import fetch  # type: ignore
    return fetch(url, render=render, wait=wait)


class H(BaseHTTPRequestHandler):
    def log_message(self, *a):
        pass

    def do_POST(self):
        n = int(self.headers.get("Content-Length", 0))
        body = json.loads(self.rfile.read(n) or b"{}")
        try:
            res = do_fetch(body["url"], bool(body.get("render")), int(body.get("wait", 0)))
            out = json.dumps(res).encode()
        except Exception as e:
            out = json.dumps({"ok": False, "error_class": type(e).__name__, "text": str(e)[:300]}).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(out)))
        self.end_headers()
        self.wfile.write(out)


if __name__ == "__main__":
    port = int(sys.argv[1]) if len(sys.argv) > 1 else 28197
    ThreadingHTTPServer(("127.0.0.1", port), H).serve_forever()
