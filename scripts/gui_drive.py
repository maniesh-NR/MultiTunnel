#!/usr/bin/env python3
"""gui_drive.py — one-shot Xvfb GUI drive rig (S10/S13/S15).

Usage:
    python3 scripts/gui_drive.py <binary> <out_dir> <screen_WxH> <sf> <verbs...>
    python3 scripts/gui_drive.py <binary> <out_dir> <screen_WxH> <sf> --fixture <name> --s29

Verbs (space-separated arguments, executed in order):
    wait:<sec>            sleep
    shot:<name>           screenshot to <out_dir>/<name>.png (ffmpeg x11grab)
    click:<x>,<y>         XTEST button-1 press+release at physical root coordinates
    rclick:<x>,<y>        XTEST button-3 press+release (context menu)
    dclick:<x>,<y>        two clicks 60 ms apart
    type:<text>           XTEST typed ASCII (keymap-level shift handling)
    key:<keysym>          XTEST single keysym (e.g. Return, Escape)
    scroll:<x>,<y>        one XTEST wheel-down (button 5) at coords
                          (append ",up" for button 4, ",N" to repeat)
    resize:<W>x<H>        XConfigureWindow on the app window (no WM runs)
    alive                 assert the app process is still alive (exit 4 if not)
    gone                  assert the app process EXITED (exit 5 if not)

Exit 0 = all verbs done + the alive/gone assertions passed. Everything is
one-shot: the whole process tree (Xvfb, app, ffmpeg) is torn down at the
end (the sandbox kills daemons between tool calls anyway).
"""

import argparse
from contextlib import ExitStack
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import time

sys.path.insert(0, "/home/z/my-project/tools/pypkgs-xlib")

XKBLIBS = "/tmp/xkblibs/usr/lib/x86_64-linux-gnu"
DISPLAY = ":99"

KEYSYM_NAMES = {
    "Return": 0xFF0D,
    "Escape": 0xFF1B,
    "BackSpace": 0xFF08,
    "Tab": 0xFF09,
    "space": 0x20,
}

SHIFTED = {
    "~": "`", "!": "1", "@": "2", "#": "3", "$": "4", "%": "5", "^": "6",
    "&": "7", "*": "8", "(": "9", ")": "0", "_": "-", "+": "=",
    "{": "[", "}": "]", ":": ";", '"': "'", "<": ",", ">": ".", "?": "/",
    "|": "\\",
}


def sha256(path):
    with open(path, "rb") as data:
        return hashlib.file_digest(data, "sha256").hexdigest()


def stop(process):
    if process.poll() is None:
        process.terminate()
        try:
            process.wait(timeout=3)
        except subprocess.TimeoutExpired:
            process.kill()
            process.wait()


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("out_dir", type=Path)
    parser.add_argument("screen")
    parser.add_argument("sf")
    parser.add_argument("--fixture", choices=("default", "no-adapters"))
    parser.add_argument("--s29", action="store_true")
    parser.add_argument("verbs", nargs="*")
    args = parser.parse_intermixed_args()
    if args.s29 and (not args.fixture or args.verbs):
        parser.error("--s29 requires --fixture and runs its own sequence")
    args.binary = args.binary.resolve(strict=True)
    args.out_dir.mkdir(parents=True, exist_ok=True)
    with ExitStack() as stack:
        return drive(args, stack)


def drive(args, stack):
    out_dir, screen, sf, verbs = args.out_dir, args.screen, args.sf, args.verbs
    binary_hash = sha256(args.binary)
    evidence = stack.enter_context((out_dir / "rig.jsonl").open("x"))

    def record(event, **data):
        print(json.dumps(dict(event=event, time=time.time(), **data)), file=evidence, flush=True)

    def start(argv, log, **kwargs):
        output = stack.enter_context((out_dir / log).open("x"))
        process = subprocess.Popen(argv, stdout=output, stderr=subprocess.STDOUT, **kwargs)
        stack.callback(stop, process)
        return process

    xvfb_argv = ["Xvfb", DISPLAY, "-screen", "0", f"{screen}x24", "-nolisten", "tcp"]
    xvfb = start(xvfb_argv, "xvfb.log")
    record("display", argv=xvfb_argv, requested_size=screen, requested_scale=sf)
    env = dict(os.environ)
    env.pop("WAYLAND_DISPLAY", None)
    env["DISPLAY"] = DISPLAY
    env["WINIT_UNIX_BACKEND"] = "x11"
    if os.path.isdir(XKBLIBS):
        env["LD_LIBRARY_PATH"] = XKBLIBS
    env["WINIT_X11_SCALE_FACTOR"] = sf
    env["RUST_LOG"] = "info"
    env.pop("MT_MOCK_GUI_DIAGNOSTICS", None)
    argv = [str(args.binary)]
    if args.fixture:
        argv.extend(["--fixture", args.fixture])
    if args.s29:
        env["MT_MOCK_GUI_DIAGNOSTICS"] = "1"
        for kind in ("CONFIG", "DATA", "CACHE", "STATE"):
            directory = (out_dir / kind.lower()).resolve()
            directory.mkdir()
            env[f"XDG_{kind}_HOME"] = str(directory)

    # XTEST driver -----------------------------------------------------------
    from Xlib import X, display as xdisplay, error as xerror
    from Xlib.ext import xtest

    for _ in range(40):
        if xvfb.poll() is not None:
            raise RuntimeError("Xvfb exited; see xvfb.log")
        try:
            d = xdisplay.Display(DISPLAY)
            break
        except xerror.DisplayConnectionError:
            time.sleep(0.1)
    else:
        raise RuntimeError("Xvfb did not become ready")
    stack.callback(d.close)
    if xvfb.poll() is not None:
        raise RuntimeError("Xvfb exited after display connection")
    root = d.screen().root
    actual_size = (d.screen().width_in_pixels, d.screen().height_in_pixels)
    if actual_size != tuple(map(int, screen.split("x"))):
        raise RuntimeError(f"Display is {actual_size}, expected {screen}")

    record("prelaunch", argv=argv, executable_sha256=binary_hash, resolution=actual_size)
    app = start(argv, "app.log", env=env)
    proc = Path(f"/proc/{app.pid}")

    def process_identity():
        running = (proc / "exe").resolve(strict=True)
        running_hash = sha256(proc / "exe")
        running_argv = [os.fsdecode(arg) for arg in (proc / "cmdline").read_bytes().split(b"\0")[:-1]]
        if (running, running_hash, running_argv) != (args.binary, binary_hash, argv):
            raise RuntimeError(f"Unexpected executable or arguments for PID {app.pid}")
        return dict(pid=app.pid, executable=str(running), executable_sha256=running_hash, argv=running_argv)

    record("launch", **process_identity())

    def find_app_window():
        """The REAL app window: winit also creates an UNMAPPED helper
        window ('winit window') under Xvfb — SetInputFocus on an unviewable
        window is a BadMatch protocol error. Match by WM_NAME + viewable."""
        for child in root.query_tree().children:
            try:
                name = child.get_wm_name() or ""
                viewable = child.get_attributes().map_state == X.IsViewable
            except Exception:
                continue
            if viewable and "MultiTunnel" in name:
                return child
        return None

    for _ in range(100):
        if app.poll() is not None:
            raise RuntimeError(f"Application exited ({app.returncode}); see app.log")
        app_win = find_app_window()
        if app_win is not None:
            break
        time.sleep(0.1)
    else:
        raise RuntimeError("No mapped MultiTunnel window")

    def window_bounds():
        size = app_win.get_geometry()
        origin = root.translate_coords(app_win, 0, 0)
        return origin.x, origin.y, size.width, size.height

    def focus():
        nonlocal app_win
        if app_win is None:
            app_win = find_app_window()
        if app_win is not None:
            app_win.configure(stack_mode=X.Above)
            # explicit input focus (no WM under Xvfb — never granted
            # otherwise)
            d.set_input_focus(app_win, X.RevertToPointerRoot, X.CurrentTime)
        d.flush()

    def click(x, y):
        xtest.fake_input(d, X.MotionNotify, x=int(x), y=int(y))
        d.flush()
        time.sleep(0.05)
        xtest.fake_input(d, X.ButtonPress, 1)
        d.sync()
        time.sleep(0.06)
        xtest.fake_input(d, X.ButtonRelease, 1)
        d.sync()
        time.sleep(0.15)

    def rclick(x, y):
        # S16: button-3 press+release (titlebar context menu).
        xtest.fake_input(d, X.MotionNotify, x=int(x), y=int(y))
        d.flush()
        time.sleep(0.05)
        xtest.fake_input(d, X.ButtonPress, 3)
        d.sync()
        time.sleep(0.06)
        xtest.fake_input(d, X.ButtonRelease, 3)
        d.sync()
        time.sleep(0.15)

    def key(code, press):
        xtest.fake_input(d, X.KeyPress if press else X.KeyRelease, code)
        d.sync()

    def type_text(t):
        for ch in t:
            base, shifted = ch, False
            if ch.isupper():
                base, shifted = ch.lower(), True
            elif ch in SHIFTED:
                base, shifted = SHIFTED[ch], True
            code = d.keysym_to_keycode(ord(base))
            if shifted:
                shift_code = d.keysym_to_keycode(0xFFE1)
                key(shift_code, True)
            key(code, True)
            time.sleep(0.02)
            key(code, False)
            if shifted:
                key(shift_code, False)
            time.sleep(0.03)

    def press_named(name):
        code = d.keysym_to_keycode(
            KEYSYM_NAMES.get(name, ord(name) if len(name) == 1 else 0xFF1B)
        )
        key(code, True)
        time.sleep(0.02)
        key(code, False)

    pixel_hashes = set()

    def shot(name, **details):
        from rig_analyze import load

        path = out_dir / f"{name}.png"
        identity = process_identity()
        subprocess.run(
            [
                "ffmpeg", "-nostdin", "-n", "-loglevel", "error", "-f", "x11grab",
                "-video_size", screen, "-i", DISPLAY, "-frames:v", "1",
                "-threads", "1", str(path),
            ],
            check=True,
        )
        rgb = subprocess.check_output([
            "ffmpeg", "-nostdin", "-v", "error", "-xerror", "-i", str(path),
            "-frames:v", "1", "-pix_fmt", "rgb24", "-f", "rawvideo", "-threads", "1", "-",
        ])
        img = load(path)
        if img[:2] != actual_size or rgb != img[2]:
            raise RuntimeError(f"Unexpected PNG dimensions or decoder disagreement: {path}")
        rgb_hash = hashlib.sha256(rgb).hexdigest()
        if args.s29 and rgb_hash in pixel_hashes:
            raise RuntimeError(f"Inappropriate duplicate frame: {path}")
        pixel_hashes.add(rgb_hash)
        analysis = out_dir / f"{name}.analysis.txt"
        with analysis.open("x") as output:
            subprocess.run(
                [sys.executable, "-B", str(Path(__file__).with_name("rig_analyze.py")), str(path)],
                stdout=output, check=True,
            )
        process_identity()
        record("frame", **identity, **details, path=str(path), bytes=path.stat().st_size,
               file_sha256=sha256(path), rgb_sha256=rgb_hash, resolution=actual_size,
               scale=sf, window_id=app_win.id, window_bounds=window_bounds(),
               analyzer=str(analysis), external_visual_inspection="pending")
        return img

    def scroll(x, y, up=False, n=1):
        # XTEST wheel needs generous timings under Xvfb: a 0.2 s settle
        # after the warp, 80 ms hold, 200 ms between clicks (fast
        # press/release pairs get coalesced and lost).
        xtest.fake_input(d, X.MotionNotify, x=int(x), y=int(y))
        d.flush()
        time.sleep(0.2)
        for _ in range(n):
            xtest.fake_input(d, X.ButtonPress, 4 if up else 5)
            d.sync()
            time.sleep(0.08)
            xtest.fake_input(d, X.ButtonRelease, 4 if up else 5)
            d.sync()
            time.sleep(0.2)

    def app_log(prefix):
        return [line for line in (out_dir / "app.log").read_text(errors="replace").splitlines()
                if line.startswith(prefix)]

    def settings_offsets():
        prefix = "GUI-RIG scroll screen=Settings offset_y="
        return [float(line.removeprefix(prefix)) for line in app_log(prefix)]

    def expect_state(screen_name):
        empty = args.fixture == "no-adapters"
        counts = "available=0 selected=0 bonded=0 links=0" if empty else (
            "available=8 selected=3 bonded=3 links=3"
        )
        fixture = "NoAdapters" if empty else "Default"
        expected = (
            f"GUI-RIG state fixture={fixture} screen={screen_name} state=Disconnected {counts} "
            f"status_empty={str(empty and screen_name == 'Status').lower()}"
        )
        for _ in range(32):
            rows = app_log("GUI-RIG state")
            if rows[-2:] == [expected, expected]:
                return expected
            if app.poll() is not None:
                break
            time.sleep(0.25)
        raise RuntimeError(f"Did not observe settled state: {expected}; last samples {rows[-2:]}")

    def settings_point(img):
        """Locate the fifth rail label using this launch's captured pixels."""
        from rig_analyze import px

        x, y, _, height = window_bounds()
        scale = float(sf)
        bands = []
        for row in range(y + round(45 * scale), y + min(height, round(360 * scale))):
            bg = px(img, x + round(4 * scale), row)
            if any(max(abs(a - b) for a, b in zip(px(img, col, row), bg)) > 80
                   for col in range(x + round(26 * scale), x + round(100 * scale))):
                if bands and row - bands[-1][1] <= round(5 * scale):
                    bands[-1][1] = row
                else:
                    bands.append([row, row])
        record("rail-label-bands", bands=bands)
        if len(bands) != 6:
            raise RuntimeError(f"Expected six rail label bands; found {bands}")
        top, bottom = bands[4]
        return x + round(53 * scale), (top + bottom) // 2

    def capture_s29():
        tag = sf.replace(".", "")
        suffix = "-no-adapters" if args.fixture == "no-adapters" else ""
        status = shot(f"status{suffix}-sf{tag}", intended_screen="Status",
                      intended_fixture=args.fixture, runtime_state=expect_state("Status"))
        if args.fixture == "no-adapters":
            return
        point = settings_point(status)
        record("navigation", target="Settings", physical_root_point=point)
        focus()
        click(*point)
        state = expect_state("Settings")
        offsets = settings_offsets()
        if not offsets or any(offset != 0 for offset in offsets):
            raise RuntimeError(f"Expected the initial Settings viewport at zero; observed {offsets}")
        shot(f"settings-initial-sf{tag}", intended_screen="Settings initial",
             intended_fixture=args.fixture, runtime_state=state, scroll_y_logical=offsets[-1])
        x, y, width, height = window_bounds()
        point = (x + width * 3 // 4, y + height // 2)
        record("wheel", target="Settings", physical_root_point=point, count=6)
        scroll(*point, n=6)
        time.sleep(0.8)
        offset = settings_offsets()[-1]
        if offset <= 0:
            raise RuntimeError("No observed positive Settings viewport displacement")
        shot(f"settings-scrolled-sf{tag}", intended_screen="Settings scrolled",
             intended_fixture=args.fixture, runtime_state=expect_state("Settings"),
             scroll_y_logical=offset)

    focus()
    if args.s29:
        capture_s29()
        return 0

    time.sleep(3)
    code = 0
    for v in verbs:
        op, _, arg = v.partition(":")
        if op == "wait":
            time.sleep(float(arg))
        elif op == "shot":
            shot(arg)
        elif op == "click":
            x, y = arg.split(",")
            focus()
            click(int(x), int(y))
        elif op == "rclick":
            x, y = arg.split(",")
            focus()
            rclick(int(x), int(y))
        elif op == "dclick":
            x, y = arg.split(",")
            focus()
            click(int(x), int(y))
            click(int(x), int(y))
        elif op == "type":
            focus()
            type_text(arg)
        elif op == "key":
            focus()
            press_named(arg)
        elif op == "scroll":
            parts = arg.split(",")
            up = len(parts) > 2 and parts[2] == "up"
            n = int(parts[3]) if len(parts) > 3 else 1
            focus()
            scroll(int(parts[0]), int(parts[1]), up, n)
        elif op == "resize":
            w, h = arg.split("x")
            app_win.configure(width=int(w), height=int(h))
            d.flush()
            time.sleep(0.6)
            focus()
        elif op == "alive":
            if app.poll() is not None:
                print(f"ALIVE-ASSERT-FAILED rc={app.returncode}")
                code = 4
        elif op == "gone":
            for _ in range(40):
                if app.poll() is not None:
                    break
                time.sleep(0.25)
            if app.poll() is None:
                print("GONE-ASSERT-FAILED still running")
                code = 5
        elif op == "focus":
            focus()
        else:
            raise ValueError(f"Unknown verb: {v}")
    return code


if __name__ == "__main__":
    raise SystemExit(main())
