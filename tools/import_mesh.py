"""Translate the upstream preset literals into Rust. No build-time dependency on C#."""
import argparse
import re
from pathlib import Path
root=Path(__file__).resolve().parents[1]
parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("mesh", type=Path, help="Path to AppleMusicIosMesh.cs at revision cbef8a6")
source = parser.parse_args().mesh.read_text(encoding="utf-8")
out=['// Numeric presets adapted from WXRIW background mesh cbef8a6, Apache-2.0.',
     '// Regenerate with tools/import_mesh.py.']
for portrait,n in [(True,6),(False,9)]:
    count=4 if portrait else 5
    name='PORTRAIT' if portrait else 'LANDSCAPE'
    out.append(f'#[rustfmt::skip]\npub const {name}: [[[f32;4];{n*n}];{count}] = [')
    def values(key):
        body=source.split('Vector2[] '+key+' =')[1].split('];')[0]
        pairs=re.findall(r'new\(([-\d.]+)f, ([-\d.]+)f\)',body)
        assert len(pairs)==n*n
        return [(float(x),float(y)) for x,y in pairs]
    for i in range(count):
        key=('' if portrait else 'Landscape')+f'Preset{i}'
        a=values(key+'From') if portrait else [(x/8,y/8) for y in range(9) for x in range(9)]
        b=values(key+'To')
        out.append('  [')
        for start in range(0,n*n,n):
            out.append('    '+','.join(str(list(a[j]+b[j])) for j in range(start,start+n))+',')
        out.append('  ],')
    out.append('];')
(root/'crates/spotilyrics-render/src/presets.rs').write_text('\n'.join(out)+'\n')
