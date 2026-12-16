"""X11 integration test in the temporary home of tools/x11.sh."""
from pathlib import Path
import json
import os
import subprocess as sp
import time
from PIL import ImageGrab,ImageChops,ImageStat

ROOT=Path(__file__).resolve().parents[1]
APP=ROOT/'target'/os.environ.get('SPOTILYRICS_PROFILE','release')/'spotilyrics'
OUT=Path(os.environ.get('SPOTILYRICS_CAPTURE', ROOT/'work/spotilyrics-ui'))
OUT.mkdir(parents=True,exist_ok=True)
os.environ['WINIT_X11_SCALE_FACTOR']='1'
config=Path(os.environ['XDG_CONFIG_HOME'])/'spotilyrics/settings.json'
def x(*args):
    return sp.check_output(['xdotool',*map(str,args)],timeout=4,text=True).strip()
def wait(fn,timeout=14):
    end=time.monotonic()+timeout
    while time.monotonic()<end:
        assert proc.poll() is None,proc.returncode
        value=fn()
        if value:return value
        time.sleep(.04)
    raise TimeoutError(fn)
def windows():
    return sp.run(['xdotool','search','--onlyvisible','--all','--pid',str(proc.pid),'--name','SpotiLyrics'],capture_output=True,text=True).stdout.strip().splitlines()
def geo(w):
    info=dict(s.split('=',1) for s in x('getwindowgeometry','--shell',w).splitlines())
    return [int(info[k]) for k in ('X','Y','WIDTH','HEIGHT')]
def capture(w):
    a,b,c,d=geo(w)
    return ImageGrab.grab(xdisplay=os.environ['DISPLAY']).crop((a,b,a+c,b+d)).convert('RGB')
def shot(name,w=None):
    time.sleep(.45)
    img=capture(w or main)
    img.save(OUT/(name+'.png'))
    return img
def click(px,py,button=1):
    x('mousemove','--window',main,px,py,'click',button)
    time.sleep(.24)
def key(*keys):
    x("key",*keys)
    time.sleep(.19)
def pref(name,value):
    wait(lambda:config.exists() and json.loads(config.read_text()).get(name)==value)
def changed(a,b,box):
    return ImageStat.Stat(ImageChops.difference(a.crop(box),b.crop(box))).mean[0]
def slider(y, end, field, value):
    x('mousemove','--window',main,860,y,'mousedown',1)
    try:
        x('mousemove','--window',main,end,y)
        time.sleep(.13)
    finally:
        x('mouseup',1)
    pref(field,value)
proc=sp.Popen([APP,'--demo','--paused','--offline','--position-ms','11320'])
try:
    main=wait(windows)[0]
    x('windowfocus',main)
    wait(lambda:capture(main).getextrema()[0][1]>240)
    base=shot('full')
    click(941,700)
    pref('translation',False)
    key('t','bracketright')
    pref('translation',True);pref('offset',100)
    key('bracketleft')
    pref('offset',0)
    click(982,29)
    settings=shot('settings')
    assert changed(base,settings,(640,80,1035,555))>18
    click(980,188)
    assert json.loads(config.read_text())['online']
    click(772,137)
    motion=shot('motion')
    assert changed(settings,motion,(652,168,1021,500))>4
    click(873,137)
    shot('desktop-panel')
    key('Escape')
    click(550,29)
    shot('players')
    key('Escape')
    click(423,511)
    x('key','ctrl+a')
    x('type','--delay','65','Yellow')
    key('Tab')
    x('type','--delay','65','Coldplay')
    shot('search')
    key('Escape')
    click(817,389,5)
    scroll=shot('browse')
    assert changed(base,scroll,(554,107,1000,645))>8
    time.sleep(4.2)
    followed=shot('follow')
    assert changed(followed,scroll,(554,107,1000,645))>8
    print('OK · toggles, settings, panels, manual search, browse, resume',flush=True)
    key('d')
    overlay=wait(lambda:next((i for i in windows() if i!=main),None))
    wait(lambda:capture(overlay).getextrema()[0][1]>215)
    initial=geo(overlay)
    panel=shot('overlay',overlay)
    assert panel.width>350 and panel.height>60
    x('mousemove','--window',overlay,200,32,'mousedown',1)
    time.sleep(.15)
    x('mousemove_relative','--',-80,-50)
    time.sleep(.25)
    x('mouseup',1)
    wait(lambda:geo(overlay)[:2]!=initial[:2])
    x('windowfocus',main)
    key('Right')
    later=shot('overlay-next',overlay)
    assert changed(panel,later,(80,8,740,82))>3
    x('windowmove',overlay,50,790)
    key('ctrl+comma')
    click(873,137)
    click(910,385)
    pref('overlayArtwork',True)
    slider(435,960,'artworkOpacity',100)
    slider(485,740,'artworkBlur',0)
    sharp=shot('overlay-artwork-sharp',overlay)
    slider(485,960,'artworkBlur',40)
    soft=shot('overlay-artwork-soft',overlay)
    assert changed(sharp,soft,(20,6,200,80))>1
    slider(435,740,'artworkOpacity',0)
    clear=shot('overlay-transparent',overlay)
    assert max(clear.crop((20,12,130,65)).getextrema()[0])<5
    assert clear.getextrema()[0][1]>204
    click(910,385)
    pref('overlayArtwork',False)
    pref('overlayOpacity',84)
    slider(435,960,'overlayOpacity',100)
    click(910,385)
    pref('overlayArtwork',True)
    pref('artworkOpacity',0)
    pref('artworkBlur',40)
    click(910,385)
    pref('overlayOpacity',100)
    key('Escape')
    print('OK · independent backdrop preferences, GPU blur and readable text with no fill',flush=True)
    x('mousemove','--window',overlay,120,38,'click',3)
    wait(lambda:len(windows())==1)
    print('OK · drag overlay, synchronized seek, secondary click closes overlay alone',flush=True)
    x('windowfocus',main)
    key('d')
    wait(lambda:len(windows())==2)
    x('windowfocus',main)
    key('Escape')
    assert proc.wait(timeout=12)==0
    print('OK · exit with both windows alive',flush=True)
finally:
    if proc.poll() is None:
        proc.terminate();proc.wait(timeout=6)
