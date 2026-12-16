"""Capture the running X11 client. Usage from repository root:
VK_DRIVER_FILES=/usr/share/vulkan/icd.d/lvp_icd.json bash tools/x11.sh visual
Only the development preview is exported. The GTK reference is read-only.
"""
import os
from pathlib import Path
import subprocess as sp
import time
from PIL import Image, ImageGrab

ROOT = Path(__file__).resolve().parents[1]
APP = ROOT / "target" / os.environ.get("SPOTILYRICS_PROFILE", "release") / "spotilyrics"
OUT = Path(os.environ.get("SPOTILYRICS_CAPTURE", ROOT / "work/spotilyrics-ui"))
OUT.mkdir(parents=True, exist_ok=True)
os.environ['WINIT_X11_SCALE_FACTOR']='1'


def x(*args):
    return sp.check_output(["xdotool", *map(str, args)], timeout=4, text=True).strip()


def wait_for(process, fn, limit=18):
    deadline = time.monotonic()+limit
    while time.monotonic() < deadline:
        assert process.poll() is None, process.returncode
        result = fn()
        if result:
            return result
        time.sleep(.05)
    raise TimeoutError(fn)


def capture(process, window, size):
    w,h=size
    x("windowsize", "--sync", window, w, h)
    x("mousemove","--window",window,2,2)
    wait_for(process,lambda:f"WIDTH={w}\nHEIGHT={h}" in x("getwindowgeometry","--shell",window))
    def painted():
        img=ImageGrab.grab(xdisplay=os.environ["DISPLAY"]).crop((0,0,w,h)).convert("RGB")
        if max(img.getpixel((w-1,h-1))) > 12 and img.getextrema()[0][1]>240:
            return img
    wait_for(process,painted)
    time.sleep(.75)
    frame=wait_for(process,painted)
    # Verify bright ink is present in the viewport, away from player chrome.
    crop=(w//2,80,w-40,h-126) if w>h else (28,165,w-28,h-205)
    assert frame.crop(crop).convert("L").histogram()[250:].count(0) < 6
    return frame


def both(extra, ms):
    p=sp.Popen([APP,*extra,"--offline","--paused","--position-ms",str(ms)])
    try:
        def visible():
            return sp.run(["xdotool","search","--onlyvisible","--all","--pid",str(p.pid),
                           "--name","SpotiLyrics"],capture_output=True,text=True).stdout.strip()
        w=wait_for(p,visible).splitlines()[0]
        x("windowfocus",w)
        landscape=capture(p,w,(1120,720))
        portrait=capture(p,w,(440,780))
        x("key","Escape")
        assert p.wait(timeout=12)==0
        return landscape,portrait
    finally:
        if p.poll() is None:
            p.terminate()
            p.wait(timeout=6)


if __name__=="__main__":
    a,b=both(["--demo"],11320)
    for name,img in (("landscape",a),("portrait",b)):
        img.save(OUT/f"rust-{name}.png")
        print(name,img.size)
    reference_file=ROOT/"docs/preview.png"
    if not reference_file.is_file():
        print("GTK comparison skipped, reference image unavailable")
        raise SystemExit(0)
    with Image.open(reference_file) as reference:
        assert reference.size==a.size
        comparison=Image.new("RGB",(a.width*2,a.height))
        comparison.paste(reference,(0,0))
        comparison.paste(a,(a.width,0))
        comparison.save(OUT/"rust-comparison.png")
