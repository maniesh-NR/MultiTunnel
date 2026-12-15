"""Minimal MCP stdio client for fastCRW (crw-mcp). Persistent session."""
import json, subprocess, threading, time


class McpStdio:
    def __init__(self, cmd, cwd=None):
        self.p = subprocess.Popen(cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                  stderr=subprocess.DEVNULL, cwd=cwd,
                                  bufsize=0)
        self.next_id = 1
        self.lock = threading.Lock()
        self.buf = b""

    def _send(self, obj):
        self.p.stdin.write(json.dumps(obj).encode() + b"\n")
        self.p.stdin.flush()

    def _read_msg(self, timeout):
        deadline = time.time() + timeout
        while time.time() < deadline:
            if b"\n" in self.buf:
                line, self.buf = self.buf.split(b"\n", 1)
                if line.strip():
                    try:
                        return json.loads(line)
                    except Exception:
                        continue
            import select, os
            r, _, _ = select.select([self.p.stdout], [], [], 0.5)
            if r:
                chunk = os.read(self.p.stdout.fileno(), 65536)
                if not chunk:
                    raise RuntimeError("mcp eof")
                self.buf += chunk
        raise TimeoutError("mcp read timeout")

    def call(self, method, params=None, timeout=60):
        with self.lock:
            mid = self.next_id
            self.next_id += 1
            self._send({"jsonrpc": "2.0", "id": mid, "method": method, "params": params or {}})
            while True:
                m = self._read_msg(timeout)
                if m.get("id") == mid:
                    return m

    def notify(self, method, params=None):
        self._send({"jsonrpc": "2.0", "method": method, "params": params or {}})

    def initialize(self, timeout=90):
        r = self.call("initialize", {
            "protocolVersion": "2024-11-05",
            "capabilities": {},
            "clientInfo": {"name": "e75-bench", "version": "0.1"}}, timeout)
        self.notify("notifications/initialized")
        return r

    def tools(self):
        r = self.call("tools/list", timeout=30)
        return r.get("result", {}).get("tools", [])

    def call_tool(self, name, args, timeout=90):
        return self.call("tools/call", {"name": name, "arguments": args}, timeout)
