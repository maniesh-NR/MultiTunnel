#!/usr/bin/env python3
"""E75 benchmark fixture server. Owner-controlled destinations only.
Dual-binds loopback (host-local candidates) and the docker bridge gateway IP
(container candidates). Never binds 0.0.0.0. Deterministic content with
recorded sha256 markers in /manifest.json."""
import hashlib, json, threading, time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

STATIC = """<!doctype html><html><head><title>fixture-static</title></head>
<body><h1>FIXTURE-STATIC-OK</h1><p id="p">static-body-4c1f</p></body></html>"""

JS = """<!doctype html><html><head><title>fixture-js-pending</title></head>
<body><div id="root">loading</div><script>
setTimeout(function(){document.getElementById('root').textContent='FIXTURE-JS-OK';
document.title='fixture-js-done';},300);
</script></body></html>"""

DATA_JSON = json.dumps({"fixture": "json", "marker": "FIXTURE-JSON-OK",
                        "items": [{"id": i, "name": f"item-{i}", "value": i * 7} for i in range(50)]})

DATA_XML = """<?xml version="1.0"?><fixture><marker>FIXTURE-XML-OK</marker>
<rows>""" + "".join(f"<row id='{i}' val='{i*3}'/>" for i in range(40)) + "</rows></fixture>"

LONG = ("<!doctype html><html><head><title>fixture-long</title></head><body><p>START-TOKEN-a91c</p>"
        + ("lorem ipsum dolor sit amet consectetur adipiscing elit sed do eiusmod. " * 4000)
        + "<p>MID-TOKEN-55be</p>"
        + ("tempor incididunt ut labore et dolore magna aliqua ut enim ad minim. " * 4000)
        + "<p>END-TOKEN-0ff3</p></body></html>")

EXTRACT = """<!doctype html><html><head><title>fixture-extract</title></head><body>
<table id="products"><tr><th>sku</th><th>price</th></tr>
<tr class="p"><td>SKU-1</td><td>10.50</td></tr>
<tr class="p"><td>SKU-2</td><td>20.25</td></tr>
<tr class="p"><td>SKU-3</td><td>7.99</td></tr>
<tr class="p"><td>SKU-4</td><td>99.00</td></tr>
<tr class="p"><td>SKU-5</td><td>1.49</td></tr></table>
<div id="total">TOTAL-139.23</div></body></html>"""

SHOT = """<!doctype html><html><head><title>fixture-shot</title><style>
body{background:#102030;color:#ffdd00;font-family:sans-serif}
h1{font-size:64px}</style></head>
<body><h1>SHOT-MARKER-7f3a</h1><p>screenshot fixture page</p></body></html>"""

MANIFEST = {}

def rec(name, body):
    if isinstance(body, str):
        body = body.encode()
    MANIFEST[name] = {"sha256": hashlib.sha256(body).hexdigest(), "bytes": len(body)}
    return body

BODIES = {
    "/static.html": rec("static", STATIC),
    "/js.html": rec("js", JS),
    "/data.json": rec("json", DATA_JSON),
    "/data.xml": rec("xml", DATA_XML),
    "/long.html": rec("long", LONG),
    "/extract.html": rec("extract", EXTRACT),
    "/shot.html": rec("shot", SHOT),
}
MARKERS = {"static": "FIXTURE-STATIC-OK", "js": "FIXTURE-JS-OK", "json": "FIXTURE-JSON-OK",
           "xml": "FIXTURE-XML-OK", "long": "END-TOKEN-0ff3", "extract": "TOTAL-139.23",
           "shot": "SHOT-MARKER-7f3a"}


class H(BaseHTTPRequestHandler):
    def log_message(self, *a):
        pass

    def _send(self, code, body, ctype="text/html", extra=None):
        if isinstance(body, str):
            body = body.encode()
        self.send_response(code)
        self.send_header("Content-Type", ctype)
        self.send_header("Content-Length", str(len(body)))
        for k, v in (extra or {}).items():
            self.send_header(k, v)
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        p = self.path.split("?")[0]
        if p == "/manifest.json":
            self._send(200, json.dumps({"bodies": MANIFEST, "markers": MARKERS}, indent=1),
                       "application/json")
        elif p in BODIES:
            self._send(200, BODIES[p])
        elif p == "/redirect":
            self._send(302, b"", extra={"Location": "/static.html"})
        elif p == "/redirect-chain":
            self._send(302, b"", extra={"Location": "/redirect"})
        elif p == "/slow":
            time.sleep(6)
            self._send(200, "slow-done")
        elif p == "/status/500":
            self._send(500, "fixture-error")
        elif p == "/session/set-cookie":
            self._send(200, "cookie-set", extra={"Set-Cookie": "e75sess=abc123; Path=/"})
        elif p == "/session/check-cookie":
            ok = "e75sess=abc123" in (self.headers.get("Cookie") or "")
            self._send(200, json.dumps({"cookie_ok": ok}), "application/json")
        elif p == "/headers":
            self._send(200, json.dumps(dict(self.headers)), "application/json")
        else:
            self._send(404, "no-such-fixture")


def serve(host, port):
    srv = ThreadingHTTPServer((host, port), H)
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    return srv


if __name__ == "__main__":
    import subprocess
    servers = [serve("127.0.0.1", 28197)]
    try:
        ip = subprocess.run(["ip", "-4", "-o", "addr", "show", "docker0"],
                            capture_output=True, text=True).stdout
        m = ip.split()
        gw = None
        for tok in ip.split():
            if "/" in tok and tok.replace(".", "").replace("/", "").isdigit():
                gw = tok.split("/")[0]
                break
        if gw:
            servers.append(serve(gw, 28197))
            print(f"fixture listening 127.0.0.1:28197 + {gw}:28197", flush=True)
        else:
            print("docker0 not found; loopback only", flush=True)
    except Exception as e:
        print("gw detect failed:", e, flush=True)
    if len(servers) == 1:
        print("fixture listening 127.0.0.1:28197", flush=True)
    (open("/home/maniesh93/e75-bench/fixture-manifest.json", "w")).write(
        json.dumps({"bodies": MANIFEST, "markers": MARKERS}, indent=1))
    print("manifest written", flush=True)
    threading.Event().wait()
