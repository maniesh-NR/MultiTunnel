#!/usr/bin/env python3
"""Fake Xray engine for mt-engine tests (contract: NO real xray in tests).

Usage: python3 fake_engine.py <engine-config.json>

- Reads the SAME config file a real Xray would get, takes the SOCKS
  listen address/port from inbounds[0], binds it and answers no-auth
  SOCKS5 CONNECT (RFC 1928 subset).
- After a successful CONNECT reply it enters ECHO mode: every byte
  received is sent back, so tests can round-trip data "through the
  tunnel" without any real upstream.
- Probe connections (connect + immediate close) are tolerated.
- Exit control (used by the lifecycle tests to simulate an unexpected
  crash): if the file `<config-path>.exit` exists, the engine exits.
  Bind first, then poll, so a stale exit file never masks the port.
- MUTE mode (S24 issue #5 test): if `<config-path>.mute` exists, a
  CONNECT is answered with success but NO payload ever comes back —
  the handshake-lies regression the honest probe guards against.
- BADSIG mode (S24 issue #4 test): if `<config-path>.badsig` exists,
  the stale-bind error signature (WSAEADDRNOTAVAIL wording) is emitted
  to stderr repeatedly at startup, tripping the engine's bind-broken
  detector.
"""
import json
import os
import socket
import sys
import threading
import time


def recvn(conn, n):
    """Read exactly n bytes or None (EOF / timeout / error)."""
    if n == 0:
        return b""
    buf = b""
    while len(buf) < n:
        try:
            chunk = conn.recv(n - len(buf))
        except Exception:
            return None
        if not chunk:
            return None
        buf += chunk
    return buf


def serve(conn, cfg_path):
    """One SOCKS5 no-auth CONNECT + echo session."""
    try:
        conn.settimeout(2.0)
        head = recvn(conn, 2)
        if head is None or head[0] != 5:
            return
        methods = recvn(conn, head[1])
        if methods is None:
            return
        if 0 not in methods:
            conn.sendall(b"\x05\xff")
            return
        conn.sendall(b"\x05\x00")
        head = recvn(conn, 4)
        if head is None or head[0] != 5:
            return
        _ver, cmd, _rsv, atyp = head
        if cmd != 1:
            conn.sendall(b"\x05\x07\x00\x01" + b"\x00" * 6)  # BIND/UDP -> 07
            return
        if atyp == 1:
            if recvn(conn, 4) is None:
                return
        elif atyp == 3:
            ln = recvn(conn, 1)
            if ln is None or recvn(conn, ln[0]) is None:
                return
        elif atyp == 4:
            if recvn(conn, 16) is None:
                return
        else:
            conn.sendall(b"\x05\x08\x00\x01" + b"\x00" * 6)  # bad ATYP -> 08
            return
        if recvn(conn, 2) is None:
            return
        slow_path = cfg_path + ".slow"
        if os.path.exists(slow_path):
            # S29 test-only mode: delay the CONNECT reply so the engine's
            # verification probe is slow (M03 completes) or cancellable
            # (M06) through the ENGINE, not a special target.
            try:
                with open(slow_path) as _f:
                    _d = float(_f.read().strip() or "3")
            except Exception:
                _d = 3.0
            time.sleep(_d)
        conn.sendall(b"\x05\x00\x00\x01" + b"\x00" * 6)
        if os.path.exists(cfg_path + ".mute"):
            # S24 issue #5 regression mode: inbound answered success but the
            # outbound dial is dead — read+discard, never send a payload byte.
            conn.settimeout(2.0)
            try:
                while conn.recv(4096):
                    pass
            except Exception:
                pass
            return
        conn.settimeout(10.0)
        while True:
            data = conn.recv(4096)
            if not data:
                break
            conn.sendall(data)
    except Exception as exc:
        sys.stderr.write("fake-engine: conn error: %r\n" % (exc,))
        sys.stderr.flush()
    finally:
        try:
            conn.close()
        except Exception:
            pass


def main():
    if len(sys.argv) < 2:
        sys.stderr.write("usage: fake_engine.py <config.json>\n")
        return 2
    cfg_path = sys.argv[1]
    with open(cfg_path, "r", encoding="utf-8") as f:
        cfg = json.load(f)
    inbound = cfg["inbounds"][0]
    listen = inbound.get("listen", "127.0.0.1")
    port = int(inbound["port"])
    exit_file = cfg_path + ".exit"

    srv = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    srv.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    srv.bind((listen, port))
    srv.listen(16)
    srv.settimeout(0.1)
    sys.stderr.write("fake-engine ready on %s:%d\n" % (listen, port))
    if os.path.exists(cfg_path + ".badsig"):
        # S24 issue #4 regression mode: pretend the pinned sendThrough is
        # stale (Xray's exact WSAEADDRNOTAVAIL wording) — 5 consecutive
        # lines, well past the engine's trip threshold.
        for ident in range(5):
            sys.stderr.write(
                f"2026/11/29 00:00:00 [Warning] [{ident}] failed to dial outbound: "
                "socks > tcp/xray: bind: The requested address is not valid "
                "in its context.\n"
            )
    sys.stderr.flush()

    while True:
        try:
            conn, addr = srv.accept()
        except socket.timeout:
            if os.path.exists(exit_file):
                sys.stderr.write("fake-engine: exit file seen; exiting\n")
                sys.stderr.flush()
                # Die INSTANTLY: the listening socket and the process must
                # disappear together, so a port-free check implies the
                # process is reaped (plain interpreter shutdown closes the
                # socket before the process dies, which races supervisors).
                srv.close()
                os._exit(0)
            continue
        except Exception as exc:
            sys.stderr.write("fake-engine: accept error: %r\n" % (exc,))
            sys.stderr.flush()
            return 1
        # Exit file is only checked between connections; tests close
        # their connections before killing via the exit file.
        # Serve each connection in its own thread so concurrent dials
        # (M15) are not serialized behind an open connection.
        threading.Thread(target=serve, args=(conn, cfg_path), daemon=True).start()


if __name__ == "__main__":
    sys.exit(main())
