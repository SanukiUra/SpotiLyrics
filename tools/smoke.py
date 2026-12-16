"""Run only via tools/x11.sh smoke (private X11 and session bus)."""
from pathlib import Path
import os
import json
from subprocess import Popen, run, DEVNULL, PIPE, check_output
from tempfile import TemporaryDirectory
from time import monotonic, sleep
import wave

from gi.repository import GLib, Gio
from PIL import ImageGrab

ROOT = Path(__file__).resolve().parents[1]
BIN = ROOT / "target" / os.environ.get("SPOTILYRICS_PROFILE", "release") / "spotilyrics"
PREFIX = "org.mpris.MediaPlayer2."
PLAYER = PREFIX + "Player"
PATH = "/org/mpris/MediaPlayer2"
V = GLib.Variant
os.environ["WINIT_X11_SCALE_FACTOR"] = "1"

def wait(check, timeout=10):
    end = monotonic()+timeout
    while True:
        while GLib.MainContext.default().iteration(False):
            pass
        result = check()
        if result:
            return result
        if monotonic()>end:
            raise TimeoutError(check)
        sleep(.005)

def delay(t):
    end = monotonic()+t
    wait(lambda:monotonic()>end)

def players():
    p = Popen([BIN,'--list'],stdout=PIPE,text=True)
    wait(lambda:p.poll() is not None)
    assert p.returncode==0
    return [json.loads(line) for line in p.stdout]

def x(*args):
    return check_output(['xdotool',*map(str,args)],text=True).strip()

def launch(*args):
    global window
    p = Popen([BIN,"--offline",*args])
    try:
        def visible():
            assert p.poll() is None
            return run(['xdotool','search','--onlyvisible','--pid',str(p.pid),'--name','SpotiLyrics'],
                       stdout=PIPE,text=True).stdout.strip()
        window=wait(visible).splitlines()[-1]
        x("windowfocus",window)
        wait(lambda:grab().getextrema()[0][1]>210,20)
        delay(.5)
        return p
    except BaseException:
        p.terminate()
        p.wait()
        raise

def grab():
    return ImageGrab.grab(xdisplay=os.environ['DISPLAY']).crop((0,0,1100,730))

def mouse(x1,y1,x2=None,y2=None):
    x('mousemove','--window',window,x1,y1)
    x('mousedown',1)
    if x2 is not None:
        x('mousemove','--window',window,x2,y2)
        delay(.12)
    x('mouseup',1)

def exit_app(p):
    try:
        x('key','Escape')
        assert p.wait(5)==0
    finally:
        if p.poll() is None:
            p.terminate()
            p.wait()

def fake(tmp):
    calls=[]
    meta=lambda i: V('a{sv}',{
        'mpris:trackid':V('s' if i==1 else 'o',f'/test/{i}'),'mpris:length':V('t' if i==1 else 'x',36000000),
        'xesam:title':V('s',f'Test {i}'),'xesam:artist':V('as',['本地']),
        'xesam:url':V('s',(tmp/f'Test {i}.flac').as_uri())})
    props={'Metadata':meta(1),'PlaybackStatus':V('s','Playing'),'Rate':V('d',1.0),
           'Position':V('x',2000000),'Shuffle':V('b',False),'LoopStatus':V('s','None')}
    for key in ('Control','Play','Pause','GoNext','GoPrevious','Seek'):
        props['Can'+key]=V('b',True)
    xml=f'<node><interface name="{PLAYER}">'
    for key,val in props.items():
        access="readwrite" if key in ("Shuffle","LoopStatus") else "read"
        xml+=f'<property name="{key}" type="{val.get_type_string()}" access="{access}"/>'
    for name in ('Play','Pause','Next','Previous'):
        xml+=f'<method name="{name}"/>'
    xml+='<method name="SetPosition"><arg type="o" direction="in"/><arg type="x" direction="in"/></method></interface></node>'
    def command(bus,sender,path,iface,method,params,invocation):
        calls.append((method,params.unpack()))
        if method in ('Play','Pause'):
            props['PlaybackStatus']=V('s','Paused' if method=='Pause' else 'Playing')
        if method=='SetPosition':
            props['Position']=V('x',params.unpack()[1])
        if method in ('Next','Previous'):
            props['Metadata']=meta(2 if method=='Next' else 1)
        invocation.return_value(None)
    def write(bus,sender,path,iface,name,value):
        calls.append((name,value.unpack()))
        props[name]=value
        return True
    bus=Gio.bus_get_sync(Gio.BusType.SESSION,None)
    interface=Gio.DBusNodeInfo.new_for_xml(xml).interfaces[0]
    obj=bus.register_object(PATH,interface,command,lambda *args:props[args[-1]],write)
    name=Gio.bus_own_name_on_connection(bus,PREFIX+'spotilyricstest',Gio.BusNameOwnerFlags.NONE,None,None)
    (tmp/'Test 1.yrc').write_bytes((ROOT/'assets/demo.yrc').read_bytes())
    try:
        s=wait(players)[0]
        assert s['title']=='Test 1' and s['artists']==['本地'] and s['position_ms']==2000,s
        assert s['duration_ms']==36000 and s['can_shuffle'] and s['can_loop'] and s['can_seek'],s
        p=launch('--player','spotilyricstest')
        try:
            def expect(name):
                wait(lambda:calls)
                call=calls.pop(0)
                assert call[0]==name,call
                delay(.12)
                return call[1]
            mouse(264,610)
            expect('Pause')
            mouse(120,547,264,547)
            track,us=expect('SetPosition')
            assert track=='/test/1' and 17_800_000<us<18_300_000,(track,us)
            assert not calls
            mouse(270,230)
            expect('Play')
            x('key','s')
            assert expect('Shuffle') is True
            for val in ['Playlist','Track','None']:
                x('key','r')
                assert expect('LoopStatus')==val
            mouse(300,230,150,230)
            expect('Next')
            mouse(150,230,300,230)
            expect('Previous')
            # Change the track before the worker receives the release.
            x('mousemove','--window',window,160,547)
            x('mousedown',1)
            props['Metadata']=meta(2)
            x('mouseup',1)
            delay(.65)
            assert not calls,calls
            props['CanControl']=V('b',False)
            delay(.65)
            x('key','space','s','r','Right','n')
            delay(.6)
            assert not calls,calls
            print('MPRIS OK · play/pause, single seek, swipe, shuffle, repeat, stale track, disabled controls')
        finally:
            exit_app(p)
        # A second independent connection exposes another player at the same
        # MPRIS object path. It sorts first alphabetically after music pauses.
        props.update(CanControl=V('b',True),PlaybackStatus=V('s','Playing'))
        browser=Gio.DBusConnection.new_for_address_sync(
            os.environ['DBUS_SESSION_BUS_ADDRESS'],
            Gio.DBusConnectionFlags.AUTHENTICATION_CLIENT | Gio.DBusConnectionFlags.MESSAGE_BUS_CONNECTION,
            None,None)
        web=dict(props,Metadata=meta(3),PlaybackStatus=V('s','Paused'))
        wrong=[]
        def web_command(bus,sender,path,iface,method,params,invocation):
            wrong.append(method)
            invocation.return_value(None)
        web_obj=browser.register_object(PATH,interface,web_command,lambda *args:web[args[-1]],None)
        web_name=Gio.bus_own_name_on_connection(browser,PREFIX+'chrome',Gio.BusNameOwnerFlags.NONE,None,None)
        try:
            wait(lambda:len(players())==2)
            p=launch()
            try:
                mouse(270,230)
                wait(lambda:calls)
                assert calls.pop(0)[0]=='Pause'
                delay(.7)
                web['PlaybackStatus']=V('s','Playing')
                delay(1.6)
                mouse(270,230)
                wait(lambda:calls or wrong)
                assert not wrong and calls.pop(0)[0]=='Play',wrong
                print('Auto OK · cover pause, active browser, cover resumes original player')
            finally:
                exit_app(p)
        finally:
            Gio.bus_unown_name(web_name)
            browser.unregister_object(web_obj)
            browser.close_sync()
    finally:
        Gio.bus_unown_name(name)
        bus.unregister_object(obj)

def vlc(tmp):
    audio=tmp/'Silent song.wav'
    with wave.open(str(audio),'wb') as f:
        f.setparams((1,2,8000,0,'NONE','not compressed'))
        f.writeframes(bytes(16000*36))
    audio.with_suffix('.yrc').write_bytes((ROOT/'assets/demo.yrc').read_bytes())
    proc=Popen(['cvlc','--ignore-config','--no-video','--no-media-library','--no-metadata-network-access',
                '--aout=dummy','--extraintf=dbus','--play-and-exit',audio],stdin=DEVNULL)
    def state():
        return next((s for s in players() if s['player'].startswith(PREFIX+'vlc')), {})
    try:
        wait(lambda:state().get("playing"))
        p=launch('--player',state()['player'])
        try:
            x('key','space')
            wait(lambda:state().get('playing') is False)
            mouse(264,547)
            wait(lambda:abs(state().get('position_ms',0)-18000)<500)
            x('key','space')
            wait(lambda:state().get('playing') and state().get('position_ms',0)>19000)
            print('VLC OK · paused, sought to 18 s, resumed',state())
        finally:
            exit_app(p)
    finally:
        proc.terminate()
        proc.wait(timeout=6)

with TemporaryDirectory() as tmp:
    assert not players(), "Only run in a private session"
    fake(Path(tmp))
    vlc(Path(tmp))
