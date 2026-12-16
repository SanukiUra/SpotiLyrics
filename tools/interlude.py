"""Exercise a real-time instrumental bridge and a seek into it under Xvfb.

Run with bash tools/x11.sh interlude. Uses only the
project's demo and the same desktop binary used by the other UI tests.
"""
import os
from pathlib import Path
import subprocess as sp
import tempfile
import time

from PIL import ImageGrab
from visual import APP, OUT, ROOT, wait_for, x


def demo(folder):
    # End at 12.700 s, next onset at 22.100 s. Include the translation.
    for suffix in ("yrc", "trans.lrc"):
        rows = (ROOT / "assets" / f"demo.{suffix}").read_text().splitlines()
        (folder / f"潮汐来信.{suffix}").write_text("\n".join(rows[:3] + rows[5:]) + "\n")
    return folder / "潮汐来信.yrc"


def check(path, play):
    p = sp.Popen([APP, "--offline", "--lyrics", path, "--paused",
                  "--position-ms", "12000" if play else "18600"])
    try:
        def visible():
            return sp.run(["xdotool", "search", "--onlyvisible", "--all", "--pid",
                           str(p.pid), "--name", "SpotiLyrics"],
                          capture_output=True, text=True).stdout.strip()

        win = wait_for(p, visible).splitlines()[0]
        x("windowfocus", win)

        def prepare(w, h):
            x("windowsize", "--sync", win, w, h)
            x("mousemove", "--window", win, 3, 4)
            wait_for(p, lambda: f"WIDTH={w}\nHEIGHT={h}" in x("getwindowgeometry", "--shell", win))
            time.sleep(.8)

        def grab():
            return ImageGrab.grab(xdisplay=os.environ["DISPLAY"]).convert("RGB")

        def count(img, box):
            return sum(img.crop(box).convert("L").histogram()[230:])

        def clear(img, cx, cy):
            # Only dots are bright in this space. A leftover highlight or
            # translation would light the area to the right of the strip.
            assert count(img, (cx + 40, cy - 75, cx + 290, cy + 85)) == 0
            assert count(img, (cx - 35, cy - 10, cx + 35, cy + 10)) > 45

        prepare(1120, 720)
        if play:
            box = (565, 245, 975, 341)
            assert count(grab(), box) > 650
            x("key", "space")
            start = time.monotonic()
            samples = 0
            while time.monotonic() - start < 11.2:
                assert p.poll() is None, p.returncode
                frame = grab()
                age = time.monotonic() - start
                if 4.6 < age < 9.0:
                    clear(frame, 588, 291)
                    samples += 1
                time.sleep(.03)
            assert samples >= 15, samples
            assert count(grab(), box) > 650
            print("Playback OK · focus left the previous line, dots alone, next line active",
                  samples, "frames during the gap", flush=True)
        else:
            for name, w, h, cx, cy in [("landscape", 1120, 720, 588, 291),
                                      ("portrait", 440, 780, 60, 250)]:
                prepare(w, h)
                frame = grab().crop((0, 0, w, h))
                clear(frame, cx, cy)
                frame.save(OUT / f"rust-interlude-{name}.png")
                print(name, "seek into instrumental passage OK", flush=True)
        x("key", "Escape")
        assert p.wait(timeout=12) == 0
    finally:
        if p.poll() is None:
            p.terminate()
            p.wait(timeout=6)


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as temp:
        path = demo(Path(temp))
        check(path, False)
        check(path, True)
