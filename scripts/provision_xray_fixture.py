#!/usr/bin/env python3
"""Provision the pinned real-Xray acceptance fixture (E108).

Downloads the official Xray-core release pinned below for the current
platform, verifies its SHA-256 against the pinned digest, extracts the
``xray`` executable, generates an isolated self-signed TLS certificate /
key pair for the REALITY fallback destination, verifies the extracted
binary's version string and prints the environment variables required
by the E101 real-Xray acceptance scenario.

The fixture is loopback-only test material: no production credentials,
no owner-specific paths, and no network destinations are configured.

Usage:
    python scripts/provision_xray_fixture.py --out-dir <dir> [--github-env <file>]
"""

from __future__ import annotations

import argparse
import hashlib
import platform
import shutil
import subprocess
import sys
import urllib.request
import zipfile
from pathlib import Path

XRAY_VERSION = "26.11.9"
RELEASE_BASE = "https://github.com/XTLS/Xray-core/releases/download/v26.11.9"

# Pinned official release assets (per-platform SHA-256 of the zip).
ASSETS = {
    "linux": {
        "name": "Xray-linux-64.zip",
        "sha256": "b651f7e1d9966ee2c1b1ee1bf8b52c72771824d3065dce96bbc8bcc19ed95f82",
        "exe": "xray",
    },
    "win32": {
        "name": "Xray-windows-64.zip",
        "sha256": "1262522266337b824f07beb8e1375786b437683b3890105469088f8e17e0a69d",
        "exe": "xray.exe",
    },
}


# Expected archive members of the pinned releases (all top-level files).
ALLOWED_ENTRIES = {
    "linux": {"xray", "geoip.dat", "geosite.dat", "LICENSE", "README.md"},
    "win32": {
        "xray.exe",
        "geoip.dat",
        "geosite.dat",
        "LICENSE",
        "LICENSE-Wintun",
        "README.md",
        "wintun.dll",
        "xray_no_window.cmd",
        "xray_no_window.ps1",
        "xray_no_window.vbs",
    },
}

MAX_ZIP_BYTES = 64 * 1024 * 1024


def platform_key() -> str:
    if sys.platform.startswith("linux"):
        key = "linux"
    elif sys.platform == "win32":
        key = "win32"
    else:
        raise SystemExit(f"unsupported platform for the pinned Xray fixture: {sys.platform}")
    machine = platform.machine().lower()
    if machine not in ("x86_64", "amd64"):
        raise SystemExit(f"unsupported architecture for the pinned Xray fixture: {machine}")
    return key


def download(url: str, dst: Path) -> None:
    req = urllib.request.Request(url, headers={"User-Agent": "multitunnel-ci-fixture"})
    with urllib.request.urlopen(req, timeout=120) as resp, open(dst, "wb") as fh:
        length = resp.headers.get("Content-Length")
        if length is not None and int(length) > MAX_ZIP_BYTES:
            raise SystemExit(f"download exceeds bounded size: {length} bytes")
        total = 0
        while True:
            chunk = resp.read(1 << 20)
            if not chunk:
                break
            total += len(chunk)
            if total > MAX_ZIP_BYTES:
                raise SystemExit(f"download exceeded {MAX_ZIP_BYTES} bytes")
            fh.write(chunk)


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with open(path, "rb") as fh:
        for chunk in iter(lambda: fh.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--out-dir", required=True, help="directory for the fixture")
    ap.add_argument(
        "--github-env",
        default="",
        help="append E101_XRAY_EXE / E101_XRAY_ASSETS_DIR here (GitHub Actions GITHUB_ENV)",
    )
    args = ap.parse_args()

    key = platform_key()
    asset = ASSETS[key]
    out = Path(args.out_dir).resolve()
    out.mkdir(parents=True, exist_ok=True)
    assets_dir = out / "assets"
    assets_dir.mkdir(parents=True, exist_ok=True)

    zip_path = out / asset["name"]
    print(f"provisioning Xray {XRAY_VERSION} ({key}): {asset['name']}")
    download(f"{RELEASE_BASE}/{asset['name']}", zip_path)

    got = sha256_file(zip_path)
    if got != asset["sha256"]:
        raise SystemExit(
            f"checksum mismatch for {asset['name']}: expected {asset['sha256']}, got {got}"
        )
    print(f"sha256 OK: {got}")

    with zipfile.ZipFile(zip_path) as zf:
        names = zf.namelist()
        allowed = ALLOWED_ENTRIES[key]
        for name in names:
            if name not in allowed or "/" in name or "\\" in name or ".." in Path(name).parts:
                raise SystemExit(f"unexpected archive entry in {asset['name']}: {name!r}")
        for wanted in (asset["exe"],):
            if wanted not in names:
                raise SystemExit(f"{wanted} missing from {asset['name']}")
        zf.extractall(out)

    exe = out / asset["exe"]
    if not exe.is_file():
        exe = out / "xray"
    if key == "linux":
        exe.chmod(0o755)

    ver = subprocess.run(
        [str(exe), "version"], capture_output=True, text=True, timeout=60, check=False
    )
    out_text = (ver.stdout or "") + (ver.stderr or "")
    if XRAY_VERSION not in out_text:
        raise SystemExit(f"Xray version check failed: {out_text[:400]!r}")

    cert = assets_dir / "dest_cert.pem"
    keyfile = assets_dir / "dest_key.pem"
    if not cert.is_file() or not keyfile.is_file():
        openssl = shutil.which("openssl")
        if not openssl:
            raise SystemExit("openssl is required to generate the TLS dest fixture")
        subprocess.run(
            [
                openssl,
                "req",
                "-x509",
                "-newkey",
                "ec",
                "-pkeyopt",
                "ec_paramgen_curve:prime256v1",
                "-keyout",
                str(keyfile),
                "-out",
                str(cert),
                "-days",
                "90",
                "-nodes",
                "-subj",
                "/CN=reality.test",
                "-addext",
                "subjectAltName=DNS:reality.test",
            ],
            check=True,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )
    print(f"tls fixture: {cert} / {keyfile}")

    lines = [
        f"E101_XRAY_EXE={exe}",
        f"E101_XRAY_ASSETS_DIR={assets_dir}",
    ]
    if args.github_env:
        with open(args.github_env, "a", encoding="utf-8") as fh:
            for line in lines:
                fh.write(line + "\n")
    else:
        for line in lines:
            print(line)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
