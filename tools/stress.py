"""Exercise X11 resize, scrubbing and both application exits under tools/x11.sh."""
import ctypes as c
import os
from pathlib import Path
from subprocess import Popen, check_output, run
from time import monotonic, sleep
from PIL import ImageGrab

ROOT=Path(__file__).resolve().parents[1]
APP=ROOT/'target'/os.environ.get('SPOTILYRICS_PROFILE','release')/'spotilyrics'
os.environ['WINIT_X11_SCALE_FACTOR']='1'

def wm_delete(window):
    # Send the ICCCM close request, not XDestroyWindow. There is no WM on bare Xvfb.
    class Client(c.Structure):
        _fields_=[('kind',c.c_int),('serial',c.c_ulong),('sent',c.c_int),('display',c.c_void_p),
                  ('id',c.c_ulong),('atom',c.c_ulong),('format',c.c_int),('data',c.c_long*5),
                  ('padding',c.c_long*24)]
    x=c.CDLL('libX11.so.6')
    x.XOpenDisplay.restype=c.c_void_p
    d=c.c_void_p(x.XOpenDisplay(None))
    assert d
    e=Client(kind=33,display=d,id=int(window),atom=x.XInternAtom(d,b'WM_PROTOCOLS',0),format=32)
    e.data[0]=x.XInternAtom(d,b'WM_DELETE_WINDOW',0)
    assert x.XSendEvent(d,e.id,0,0,c.byref(e))
    x.XSync(d,0)
    x.XCloseDisplay(d)

def x(*args):
    return check_output(['xdotool',*map(str,args)],text=True,timeout=4).strip()

def wait(proc,test,timeout=15):
    end=monotonic()+timeout
    while True:
        assert proc.poll() is None, f'premature exit {proc.returncode}'
        value=test()
        if value:
            return value
        if monotonic()>end:
            raise TimeoutError(f'frame or geometry timeout {test}')
        sleep(.025)

def image():
    return ImageGrab.grab(xdisplay=os.environ['DISPLAY']).convert('RGB')

def exercise(i):
    p=Popen([APP,'--demo','--offline'])
    try:
        def visible():
            return run(['xdotool','search','--onlyvisible','--all','--pid',str(p.pid),'--name','SpotiLyrics'],
                        capture_output=True,text=True,timeout=2).stdout.strip()
        w=wait(p,visible).splitlines()[0]
        x('windowfocus',w)
        wait(p,lambda:min(image().getpixel((264,610)))>180 or image().crop((90,80,440,454)).getextrema()[0][1]>200)
        def resize(width,height):
            x('windowsize','--sync',w,width,height)
            wait(p,lambda:f'WIDTH={width}\nHEIGHT={height}' in x('getwindowgeometry','--shell',w))
            wait(p,lambda:max(image().getpixel((width-5,height-5)))>10)
        resize(440,780)
        resize(920,502)
        resize(385,610)
        resize(1100,730)
        x('key','space')
        sleep(.15)
        x('mousemove','--window',w,103,547)
        x('mousedown',1)
        for px in (128,219,358,413):
            x('mousemove','--window',w,px,547)
        x('mouseup',1)
        # The filled part of the bar must move past 70%. Launch alone cannot pass.
        wait(p,lambda:min(image().getpixel((363,547)))>205)
        resize(430,800)
        resize(1100,730)
        # Protect against the post-close crash. Closing an overlay can
        # succeed, yet the next acquire on the main swapchain can segfault.
        def overlay():
            return next((other for other in visible().splitlines() if other!=w),None)
        def open_overlay():
            x('windowfocus',w,'key','d')
            second=wait(p,overlay)
            def rendered():
                pos=dict(row.split('=',1) for row in x('getwindowgeometry','--shell',second).splitlines())
                x0,y0,width,height=(int(pos[k]) for k in ('X','Y','WIDTH','HEIGHT'))
                return image().crop((x0,y0,x0+width,y0+height)).getextrema()[0][1]>210
            wait(p,rendered)
            return second
        second=open_overlay()
        how=i%5
        if how==0:
            x('mousemove','--window',second,120,38,'click',3)
        elif how==1:
            x('windowfocus',w,'key','d')
        elif how==2:
            x('windowfocus',second,'key','Escape')
        elif how==3:
            wm_delete(second)
        else:
            x('mousemove','--window',w,941,28,'click',1)
        wait(p,lambda:visible()==w)
        x('windowfocus',w,'mousemove','--window',w,127,547,'click',1)
        wait(p,lambda:max(image().getpixel((363,547)))<208)
        open_overlay()
        x('windowfocus',w)
        if i%2:
            wm_delete(w)
        else:
            x('key','Escape')
        code=p.wait(timeout=10)
        assert code==0, f'exit code {code}'
        print(f'{i+1:02} OK  launch → 6 resizes → scrub → overlay close {how} → seek → reopen → {"WM_DELETE_WINDOW" if i%2 else "Esc"}',flush=True)
    finally:
        if p.poll() is None:
            p.terminate()
            p.wait(timeout=6)
for trial in range(int(os.environ.get('SPOTILYRICS_STRESS_COUNT','10'))):
    exercise(trial)
