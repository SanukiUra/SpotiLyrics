"""Isolated host-font matrix. Use only fonts that are already installed."""
import json
import os
from pathlib import Path
import subprocess as sp
import time
from xml.sax.saxutils import escape
from PIL import ImageGrab, ImageChops, ImageStat

ROOT = Path(__file__).resolve().parents[1]
APP = ROOT/'target'/os.environ.get('SPOTILYRICS_PROFILE','release')/'spotilyrics'
OUT = Path(os.environ.get('SPOTILYRICS_CAPTURE', ROOT/'work/spotilyrics-ui'))
OUT.mkdir(parents=True, exist_ok=True)
os.environ['WINIT_X11_SCALE_FACTOR'] = '1'
base = Path(os.environ['XDG_RUNTIME_DIR'])/'font-tests'
base.mkdir()
installed = sp.check_output(['fc-list','-f','%{file}\\t%{family}\\n'], text=True)
variants = {'sfprodisplay': 'SF Pro Display', 'sfpro': 'SF Pro',
            'sfprotext': 'SF Pro Text', 'sfprorounded': 'SF Pro Rounded'}
sources = {k: set() for k in ('system', 'pf', *variants)}
for line in installed.splitlines():
    path, _, family = line.partition('\t')
    name = family.lower().replace(' ', '').lstrip('.')
    if name.split(',')[0] in variants:
        sources[name.split(',')[0]].add(path)
    elif name.startswith(('pingfang', '苹方', '蘋方')):
        sources['pf'].add(path)
    elif name.split(',')[0] in ('dejavusans', 'notosanscjksc', 'notosanscjkkr', 'notosanscjkjp',
                                 'notosanssc', 'sourcehansanssc', 'liberationsans'):
        sources['system'].add(path)
if not sources['system']:
    raise RuntimeError("Install a system sans font for the isolated test")

def x(*args):
    return sp.check_output(['xdotool', *map(str,args)], timeout=4, text=True).strip()
def wait(proc, check):
    limit = time.monotonic()+18
    while time.monotonic()<limit:
        assert proc.poll() is None, proc.returncode
        value = check()
        if value: return value
        time.sleep(.05)
    raise TimeoutError(check)

def profile(sf, pf, single=False, only=None):
    tag = f'fonts-{int(sf)}{int(pf)}' + ('-single' if single else '')
    families = [only] if only else [k for k in variants if sources[k]]
    if only:
        tag += '-' + only
    folder = base/tag
    fonts = folder/'fonts'
    fonts.mkdir(parents=True)
    paths = set(sources['system'])
    for kind in (families if sf else []) + (['pf'] if pf else []):
        ordered = sorted(sources[kind])
        paths.update(ordered[:1] if single else ordered)
    for i, path in enumerate(sorted(paths)):
        (fonts/(str(i)+Path(path).suffix)).symlink_to(path)
    conf = folder/'fonts.conf'
    conf.write_text('<fontconfig><dir>'+escape(str(fonts))+'</dir><cachedir>'+
                    escape(str(folder/'cache'))+'</cachedir><alias><family>sans-serif</family>'
                    '<prefer><family>DejaVu Sans</family><family>Noto Sans CJK SC</family>'
                    '</prefer></alias></fontconfig>')
    config = folder/'spotilyrics/settings.json'
    config.parent.mkdir()
    config.write_text('{"online":false,"motion":false}')
    env = dict(os.environ, FONTCONFIG_FILE=str(conf), XDG_CONFIG_HOME=str(folder))
    def diag():
        return sp.check_output([APP,'--fonts'],env=env, text=True)
    names = diag()
    (OUT/(tag+'.txt')).write_text(names)
    if sf:
        assert names.startswith(variants[families[0]] + '   已选用'), names
        assert families[0] in names.splitlines()[2].lower().replace(' ',''), names
    assert ('PingFang   已选用' in names) == pf, names
    assert names.count('系统检测不到该字体') == 2-int(sf)-int(pf)
    if pf: assert 'pingfang' in names.splitlines()[3].lower().replace(' ',''), names
    def settings():
        return json.loads(config.read_text())
    proc = sp.Popen([APP,'--demo','--paused','--offline','--position-ms','11320','--desktop'], env=env)
    try:
        def windows():
            result=sp.run(['xdotool','search','--onlyvisible','--all','--pid',str(proc.pid),
                           '--name','SpotiLyrics'],capture_output=True,text=True).stdout.splitlines()
            return result if len(result)==2 else None
        def geometry(w):
            info = dict(s.split('=',1) for s in x('getwindowgeometry','--shell',w).splitlines())
            return [int(info[k]) for k in ('X','Y','WIDTH','HEIGHT')]
        def grab(w):
            a,b,c,d=geometry(w)
            return ImageGrab.grab(xdisplay=os.environ['DISPLAY']).crop((a,b,a+c,b+d)).convert('RGB')
        ws = wait(proc, windows)
        main, overlay = sorted(ws, key=lambda w: geometry(w)[2], reverse=True)
        x('windowmove',overlay,32,790)
        x('windowfocus',main)
        wait(proc, lambda: grab(main).getextrema()[0][1]>230 and grab(overlay).getextrema()[0][1]>215)
        def click(a,b):
            x('mousemove','--window',main,a,b,'click',1)
            time.sleep(.24)
        x('key','ctrl+comma')
        time.sleep(.38)
        click(949,137)
        x('mousemove','--window',main,340,80)
        time.sleep(.42)
        grab(main).crop((593,64,1016,585)).save(OUT/(tag+'.png'))
        before = grab(overlay)
        for y, key, exists in [(235,'systemWestern',sf),(367,'systemCjk',pf)]:
            click(901,y)
            wait(proc, lambda: settings().get(key) is True)
            click(706,y)
            if exists:
                wait(proc, lambda: settings().get(key) is False)
            else:
                assert settings()[key] is True
            click(901,y)
            wait(proc, lambda: settings()[key] is True)
        after = grab(overlay)
        if sf or pf:
            assert max(ImageStat.Stat(ImageChops.difference(before,after)).mean)>.1, tag
        x('key','Escape')
        time.sleep(.25)
        x('key','Escape')
        assert proc.wait(timeout=14)==0
        assert diag().count('已安装，选用系统字体')==int(sf)+int(pf)
        print(tag,'OK: defaults, disabled hits, system override, overlay and restart',flush=True)
    finally:
        if proc.poll() is None:
            proc.terminate()
            proc.wait(timeout=8)

installed = [k for k in variants if sources[k]]
for west in [False,True]:
    for east in [False,True]:
        if (west and not installed) or (east and not sources['pf']):
            print('Skipping optional fonts absent from this system:',west,east)
            continue
        profile(west,east)
if installed:
    profile(True, bool(sources['pf']), single=True, only=installed[0])
    for variant in installed:
        profile(True, False, only=variant)
