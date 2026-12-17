"""Check presentation, not just equal screenshots, on a private Xvfb display."""
import ctypes as ct
import json
import os
from pathlib import Path
import subprocess as sp
import time


class DamageEvent(ct.Structure):
    _fields_ = [
        ("kind", ct.c_int), ("serial", ct.c_ulong), ("sent", ct.c_int),
        ("display", ct.c_void_p), ("drawable", ct.c_ulong), ("padding", ct.c_long * 24),
    ]


def run(*args):
    return sp.run(["xdotool", *map(str, args)], capture_output=True, text=True, timeout=4)


def changes(seconds):
    end = time.monotonic() + seconds
    seen = set()
    while time.monotonic() < end:
        assert proc.poll() is None
        while x.XPending(display):
            x.XNextEvent(display, ct.byref(event))
            if event.kind == base.value:
                seen.add(event.drawable)
        time.sleep(0.01)
    return seen


def settle():
    for _ in range(16):
        if not changes(0.5):
            return
    raise AssertionError("Paused static windows kept presenting")


root = Path(__file__).resolve().parents[1]
app = root / "target" / os.environ.get("SPOTILYRICS_PROFILE", "release") / "spotilyrics"
prefs = Path(os.environ["XDG_CONFIG_HOME"]) / "spotilyrics/settings.json"
prefs.parent.mkdir(parents=True, exist_ok=True)
# Exclusive creation prevents a stand-alone invocation overwriting preferences.
with prefs.open("x") as f:
    json.dump({"motion": False, "bass": False, "online": False}, f)
x = ct.CDLL("libX11.so.6")
d = ct.CDLL("libXdamage.so.1")
x.XOpenDisplay.restype = ct.c_void_p
display = ct.c_void_p(x.XOpenDisplay(None))
base, error = ct.c_int(), ct.c_int()
assert display and d.XDamageQueryExtension(display, ct.byref(base), ct.byref(error))
event = DamageEvent()
proc = sp.Popen([app, "--demo", "--offline", "--paused", "--position-ms", "11320", "--desktop"])
try:
    for _ in range(300):
        ids = run("search", "--onlyvisible", "--all", "--pid", proc.pid, "--name", "SpotiLyrics")
        windows = set(map(int, ids.stdout.split()))
        if len(windows) == 2:
            break
        assert proc.poll() is None
        time.sleep(0.05)
    assert len(windows) == 2
    for w in windows:
        d.XDamageCreate(display, ct.c_ulong(w), 0)
    primary = max(windows, key=lambda w: int(
        run("getwindowgeometry", "--shell", w).stdout.split("HEIGHT=")[1].split()[0]
    ))
    run("windowfocus", primary, "mousemove", "--window", primary, 3, 3).check_returncode()
    settle()
    for key in ("Right", "space", "space"):
        run("key", key).check_returncode()
        assert changes(1.2) >= windows, f"one window did not wake on {key}"
        if key == "Right":
            settle()
    settle()
    assert not changes(1.0)
    run("key", "Escape").check_returncode()
    assert proc.wait(timeout=10) == 0
    print("OK · both surfaces rest, seek, play and return to idle")
finally:
    if proc.poll() is None:
        proc.terminate()
        proc.wait(timeout=5)
    x.XCloseDisplay(display)
