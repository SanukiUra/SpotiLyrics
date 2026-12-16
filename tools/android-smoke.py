"""Check the installed app on an isolated, disposable Android API 35 emulator.

Requires ANDROID_SERIAL=emulator-N, adb and Pillow. All actions target that
one emulator. Never pairs a device, requests media access or plays audio.
"""
import io
import os
from pathlib import Path
import re
import subprocess
import time

from PIL import Image

SERIAL = os.environ.get("ANDROID_SERIAL", "")
APP = "app.spotilyrics.local"
OUT = Path(os.environ.get("SPOTILYRICS_CAPTURE", Path(__file__).resolve().parents[1] / "work/android-ui"))
if not re.fullmatch(r"emulator-\d+", SERIAL):
    raise SystemExit("Set ANDROID_SERIAL to the isolated emulator. USB devices are excluded.")


def adb(*args):
    return subprocess.check_output(["adb", "-s", SERIAL, *map(str, args)], timeout=25)


def shell(*args):
    return adb("shell", *args).decode().strip()


if shell("getprop", "ro.kernel.qemu") != "1" or shell("getprop", "sys.boot_completed") != "1":
    raise SystemExit("A fully booted Android emulator is required")
if not shell("pm", "path", APP):
    raise SystemExit("Install the test APK on the emulator first")
OUT.mkdir(parents=True, exist_ok=True)


def override(key):
    value = re.search(r"Override \w+: (\S+)", shell("wm", key))
    return value[1] if value else "reset"


def image():
    return Image.open(io.BytesIO(adb("exec-out", "screencap", "-p"))).convert("RGB")


def wait(test, seconds=12):
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        value = test()
        if value:
            return value
        time.sleep(.12)
    raise TimeoutError(test)


def app_id():
    return shell("pidof", APP)


def capture(name, w, h):
    def ready():
        assert app_id() == pid
        frame = image()
        if frame.size != (w, h):
            return
        lo, hi = frame.crop((int(w*.45), int(h*.17), int(w*.88), int(h*.60))).getextrema()[0]
        if hi > 238 and 15 < lo < 195:
            return frame
    wait(ready)
    time.sleep(.65)
    frame = image()
    frame.save(OUT / (name + ".png"))
    return frame


def overlay():
    return "SpotiLyrics 桌面歌词" in shell("dumpsys", "window", "windows")


def launch():
    shell("am", "start", "-W", "-n", APP + "/.MainActivity",
          "--ez", "demo", "true", "--ez", "offline", "true",
          "--ez", "paused", "true", "--ei", "position", "11320")


size = override("size")
density = override("density")
op = re.search(r"SYSTEM_ALERT_WINDOW: (\w+)", shell("appops", "get", APP, "SYSTEM_ALERT_WINDOW"))
try:
    shell("am", "force-stop", APP)
    shell("appops", "set", APP, "SYSTEM_ALERT_WINDOW", "allow")
    shell("wm", "size", "432x864")
    shell("wm", "density", "160")
    launch()
    pid = app_id()
    capture("portrait", 432, 864)
    shell("input", "tap", "384", "72")  # reveal controls
    panel = capture("controls", 432, 864)
    # Locate the pause-independent progress track using its filled left edge.
    y = next(y for y in range(653, 753) if min(panel.getpixel((71, y))) > 225
             and min(panel.getpixel((112, y))) > 225 and max(panel.getpixel((260, y))) < 220)
    shell("input", "swipe", "104", y, "310", y, "400")
    wait(lambda: min(image().getpixel((260, y))) > 225)
    capture("sought", 432, 864)
    shell("input", "tap", "314", "52")
    wait(overlay)
    time.sleep(.7)
    shell("input", "swipe", 182, 188, 194, 441, 400)
    shell("input", "keyevent", "KEYCODE_HOME")
    time.sleep(.9)
    assert overlay()
    launch()
    capture("floating", 432, 864)
    shell("input", "tap", "314", "52")
    wait(lambda: not overlay())
    shell("input", "keyevent", "KEYCODE_BACK")
    capture("restored", 432, 864)
    for i in range(int(os.environ.get("SPOTILYRICS_ROTATIONS", 3))):
        for w, h in ((1120, 720), (432, 864)):
            shell("wm", "size", f"{w}x{h}")
            capture("landscape" if w > h else "portrait-return", w, h)
        print(f"rotation {i+1} OK", flush=True)
    assert app_id() == pid
    errors = adb("logcat", "-d", "--pid", pid, "-s", "SpotiLyrics:E", "AndroidRuntime:E").decode()
    assert " E SpotiLyrics" not in errors and "FATAL EXCEPTION" not in errors, errors
    shell("input", "keyevent", "KEYCODE_BACK")
    wait(lambda: not any(APP in l and "mCurrentFocus=" in l for l in shell("dumpsys", "window").splitlines()))
    print("Android OK · portrait, scrub, overlay, drag, home, close, restore, landscape, back")
finally:
    shell("am", "force-stop", APP)
    shell("appops", "set", APP, "SYSTEM_ALERT_WINDOW", op[1] if op else "default")
    shell("wm", "density", density)
    shell("wm", "size", size)
