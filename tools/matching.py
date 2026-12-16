"""Online end-to-end test using synthetic public metadata on a private session bus.
Run via tools/x11.sh matching. It sends no playback commands."""
import os,sys,json,subprocess as sp,time
from pathlib import Path
from gi.repository import GLib,Gio
from PIL import ImageGrab
ROOT=Path(__file__).resolve().parents[1]
BIN=ROOT/'target'/os.environ.get('SPOTILYRICS_PROFILE','release')/'spotilyrics'
CACHE=Path(os.environ['XDG_CACHE_HOME'])/'spotilyrics'
OUT=Path(os.environ.get('SPOTILYRICS_CAPTURE',ROOT/'work/spotilyrics-ui'))
OUT.mkdir(parents=True,exist_ok=True)
os.environ['WINIT_X11_SCALE_FACTOR']='1'
V=GLib.Variant
address='org.mpris.MediaPlayer2.spotilyricsmatch'
path='/org/mpris/MediaPlayer2'
iface='org.mpris.MediaPlayer2.Player'
metadata=V('a{sv}',{'mpris:trackid':V('o','/test/yellow'),'mpris:length':V('x',266000000),
    'xesam:title':V('s','Yellow'),'xesam:artist':V('as',['Coldplay']),'xesam:album':V('s','Parachutes')})
props={'Metadata':metadata,'PlaybackStatus':V('s','Paused'),'Rate':V('d',1.0),'Position':V('x',38300000)}
for k in ['Control','Play','Pause','Seek','GoNext','GoPrevious']:props['Can'+k]=V('b',False)
xml=f'<node><interface name="{iface}">'+''.join(f'<property name="{name}" type="{val.get_type_string()}" access="read"/>' for name,val in props.items())+'</interface></node>'
bus=Gio.bus_get_sync(Gio.BusType.SESSION,None)
interface=Gio.DBusNodeInfo.new_for_xml(xml).interfaces[0]
obj=bus.register_object(path,interface,None,lambda *a:props[a[-1]],None)
owner=Gio.bus_own_name_on_connection(bus,address,Gio.BusNameOwnerFlags.NONE,None,None)
def wait(fn,limit=24):
    end=time.monotonic()+limit
    while time.monotonic()<end:
        while GLib.MainContext.default().iteration(False):pass
        assert proc.poll() is None,proc.returncode
        r=fn()
        if r:return r
        time.sleep(.006)
    raise TimeoutError(fn)
def delay(n):
    at=time.monotonic()+n
    wait(lambda:time.monotonic()>at,n+3)
def x(*args):
    return sp.check_output(['xdotool',*map(str,args)],text=True,timeout=5).strip()
def visible():
    return sp.run(['xdotool','search','--onlyvisible','--all','--pid',str(proc.pid),'--name','SpotiLyrics'],capture_output=True,text=True).stdout.strip()
def grab():
    return ImageGrab.grab(xdisplay=os.environ['DISPLAY']).crop((0,0,1100,730)).convert('RGB')
def click(px,py):
    x('mousemove','--window',window,px,py,'click',1)
    delay(.3)
def lines(img):
    return img.crop((554,150,1000,418)).convert('L').histogram()[252:]
def check(record):
    sheet=json.loads(record.read_text())['sheet']
    assert len(sheet['rows'])>30 and all(r['timing'] for r in sheet['rows'])
    print(sheet['source'],sheet['match'],len(sheet['rows']),sum(1 for r in sheet['rows'] if r['trans']),flush=True)
    return sheet['source']
try:
    for offline in (False,True):
        proc=sp.Popen([BIN,'--player','spotilyricsmatch']+(['--offline'] if offline else []))
        try:
            window=wait(visible).splitlines()[0]
            x('windowfocus',window)
            if not offline:
                initial=wait(lambda:next(CACHE.glob('*.json'),None))
                check(initial)
            wait(lambda:sum(lines(grab()))>100)
            delay(.5)
            grab().save(OUT/('offline.png' if offline else 'matched.png'))
            if not offline:
                x('key','ctrl+f')
                delay(.4)
                # Pick a particular provider, use the prefilled query and click result one.
                click(692,226)
                click(692,226)
                click(909,226)
                wait(lambda:sum(grab().crop((626,279,974,382)).convert('L').histogram()[205:])>65)
                delay(.35)
                grab().save(OUT/'results.png')
                click(749,299)
                pin=wait(lambda:next(CACHE.glob('selected-*.json'),None))
                assert check(pin)=='Netease'
                delay(.6)
                wait(lambda:sum(lines(grab()))>100)
                grab().save(OUT/'corrected.png')
            else:
                assert check(pin)=='Netease'
                assert len(list(CACHE.glob('*.json')))==2
                print('OK · offline restart with pinned lyrics',flush=True)
            x('key','Escape')
            assert proc.wait(timeout=12)==0
        finally:
            if proc.poll() is None:
                grab().save(OUT/'match-failure.png')
                proc.terminate();proc.wait(timeout=8)
finally:
    Gio.bus_unown_name(owner)
    bus.unregister_object(obj)
