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
    clear=shot('overlay-transparent',overlay)
    assert max(clear.crop((20,12,130,65)).getextrema()[0])<5
    assert clear.getextrema()[0][1]>204
    assert not ({'overlayArtwork','overlayOpacity','artworkOpacity','artworkBlur'} & json.loads(config.read_text()).keys())
    print('OK · transparent overlay, no cover or background fill',flush=True)
    # Changes must be visible in a paused overlay before settings are saved.
    slider(435,740,'overlayStrokeWidth',0)
    click(727,485)
    shot('overlay-text-picker')
    click(711,202)
    pref('overlayTextColor',0xffffff)
    red=shot('overlay-preview',overlay)
    assert red.getextrema()[0][1]>204 and red.getextrema()[1][1]<115
    click(710,540)
    restored=shot('overlay-cancel',overlay)
    assert restored.getextrema()[1][1]>204
    click(727,485)
    click(711,202)
    click(903,540)
    pref('overlayTextColor',0xff5266)
    slider(435,960,'overlayStrokeWidth',40)
    click(962,485)
    click(899,202)
    click(903,540)
    pref('overlayStrokeColor',0x508bff)
    outlined=shot('overlay-outlined',overlay)
    assert outlined.getextrema()[2][1]>213 and outlined.getextrema()[0][1]>204
    assert max(c[1] for c in outlined.crop((20,12,130,65)).getextrema())<5
    click(962,485)
    click(635,202)
    key('Escape')
    pref('overlayStrokeColor',0x508bff)
    click(727,485)
    x('mousemove','--window',main,805,347,'mousedown',1)
    try:
        x('mousemove','--window',main,950,347)
        time.sleep(.16)
    finally:
        x('mouseup',1)
    click(803,493)
    click(903,540)
    wait(lambda:json.loads(config.read_text())['overlayTextColor']!=0xff5266)
    rgb=json.loads(config.read_text())['overlayTextColor']
    assert 120<=(rgb>>16)<=135 and (rgb&0xffff)<0x0303,hex(rgb)
    key('Escape')
    print('OK · live presets, wheel, brightness, cancel and save, colored stroke at 0–4 px',flush=True)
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
