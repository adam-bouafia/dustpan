#!/usr/bin/env python3
"""Time from start until the DustPan window is on screen, and its memory 5 seconds later.

    cargo build --release
    python3 bench/window.py [path/to/dustpan]

Needs an X11 display (DISPLAY; the Xwayland of a Wayland desktop works too) and libX11.
The window opens six times; the first run only warms the disk cache. DustPan's settings
come from an empty temporary folder, so yours are neither read nor changed, and the app
starts on the Health page without a scan.
"""
import ctypes
import os
import statistics
import subprocess
import sys
import tempfile
import time
from ctypes import POINTER, byref, c_int, c_long, c_uint, c_ulong, c_void_p
from pathlib import Path

BIN = sys.argv[1] if len(sys.argv) > 1 else str(Path(__file__).resolve().parent.parent / "target/release/dustpan")


class XWindowAttributes(ctypes.Structure):
    _fields_ = [("x", c_int), ("y", c_int), ("width", c_int), ("height", c_int), ("border_width", c_int),
                ("depth", c_int), ("visual", c_void_p), ("root", c_ulong), ("class_", c_int),
                ("bit_gravity", c_int), ("win_gravity", c_int), ("backing_store", c_int),
                ("backing_planes", c_ulong), ("backing_pixel", c_ulong), ("save_under", c_int),
                ("colormap", c_ulong), ("map_installed", c_int), ("map_state", c_int),
                ("all_event_masks", c_long), ("your_event_mask", c_long), ("do_not_propagate_mask", c_long),
                ("override_redirect", c_int), ("screen", c_void_p)]


x11 = ctypes.CDLL("libX11.so.6")
x11.XOpenDisplay.restype = c_void_p
x11.XDefaultRootWindow.restype = c_ulong
x11.XDefaultRootWindow.argtypes = [c_void_p]
x11.XQueryTree.argtypes = [c_void_p, c_ulong, POINTER(c_ulong), POINTER(c_ulong), POINTER(POINTER(c_ulong)),
                           POINTER(c_uint)]
x11.XGetWindowAttributes.argtypes = [c_void_p, c_ulong, POINTER(XWindowAttributes)]
x11.XFree.argtypes = [c_void_p]
display = x11.XOpenDisplay(None)
if not display:
    sys.exit("No X11 display: set DISPLAY.")
root = x11.XDefaultRootWindow(display)


def shown() -> set[int]:
    """Top-level windows that are on screen and wider than 300 pixels (a window, not a tooltip)."""
    r, p, children, n = c_ulong(), c_ulong(), POINTER(c_ulong)(), c_uint()
    x11.XQueryTree(display, root, byref(r), byref(p), byref(children), byref(n))
    out = set()
    for i in range(n.value):
        a = XWindowAttributes()
        if x11.XGetWindowAttributes(display, children[i], byref(a)) and a.map_state == 2 and a.width > 300:
            out.add(children[i])
    if children:
        x11.XFree(children)
    return out


def status_kb(pid: int, key: str, file: str = "status") -> int:
    for line in open(f"/proc/{pid}/{file}"):
        if line.startswith(key + ":"):
            return int(line.split()[1])
    return 0


config = tempfile.TemporaryDirectory(prefix="dustpan-window-")
env = dict(os.environ, GDK_BACKEND="x11", XDG_CONFIG_HOME=config.name)
start, rss, pss = [], [], []
for run in range(6):
    before = shown()
    t0 = time.perf_counter()
    app = subprocess.Popen([BIN], env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    while not shown() - before:
        if app.poll() is not None or time.perf_counter() - t0 > 20:
            sys.exit("DustPan did not open a window (is another DustPan already running?)")
        time.sleep(0.002)
    seconds = time.perf_counter() - t0
    time.sleep(5)
    if run:
        start.append(seconds)
        rss.append(status_kb(app.pid, "VmRSS"))
        pss.append(status_kb(app.pid, "Pss", "smaps_rollup"))
    app.terminate()
    app.wait()
    time.sleep(1)
print(f"Window on screen after {statistics.median(start) * 1000:.0f} ms (median of {len(start)}, "
      f"{min(start) * 1000:.0f} to {max(start) * 1000:.0f} ms). Memory 5 s later: "
      f"{statistics.median(rss) / 1024:.0f} MB resident, {statistics.median(pss) / 1024:.0f} MB PSS.")
