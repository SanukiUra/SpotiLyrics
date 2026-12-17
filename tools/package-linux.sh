#!/usr/bin/env bash
# Package an existing release, computing its real glibc lower bound.
set -euo pipefail
cd "$(dirname "$0")/.."
bin=${SPOTILYRICS_LINUX_BIN:-target/release}
stage=$(mktemp -d)
trap 'rm -r -- "$stage"' EXIT
mkdir -p dist "$stage/DEBIAN" "$stage/usr/bin" "$stage/usr/share/doc/spotilyrics"
doc="$stage/usr/share/doc/spotilyrics"
out=dist/spotilyrics_0.4.0-1_amd64.deb
for exe in spotilyrics spotilyrics-engine; do
    LC_ALL=C readelf -h "$bin/$exe" | grep 'Machine:.*X86-64' >/dev/null
    install -m755 "$bin/$exe" "$stage/usr/bin/"
done
glibc=$(LC_ALL=C readelf -V "$stage"/usr/bin/* | grep -oE 'GLIBC_[0-9]+(\.[0-9]+)+' | sort -Vu | tail -1 | cut -d_ -f2)
test -n "$glibc"
install -Dm644 assets/icon.svg "$stage/usr/share/icons/hicolor/scalable/apps/spotilyrics.svg"
install -Dm644 packaging/linux/spotilyrics.desktop "$stage/usr/share/applications/spotilyrics.desktop"
if command -v desktop-file-validate >/dev/null; then
    desktop-file-validate "$stage/usr/share/applications/spotilyrics.desktop"
fi
install -m644 LICENSE licenses/*.txt crates/spotilyrics-lyrics/data/opencc/LICENSE.* "$doc/"
install -m644 LICENSE "$doc/copyright"
install -m644 crates/spotilyrics-lyrics/data/opencc/NOTICE "$doc/NOTICE-OpenCC"
install -m644 docs/usage.md "$doc/README.md"
install -m644 docs/usage.en.md "$doc/README.en.md"
# The optional extension is inert. Never write to a user's extension list
# from a package manager or overwrite their own copy.
python3 - "$doc" <<'PY'
from pathlib import Path
from zipfile import ZipFile, ZIP_DEFLATED
import sys
extension = Path("apps/gnome/spotilyrics@spotilyrics.local")
with ZipFile(Path(sys.argv[1]) / (extension.name + ".shell-extension.zip"), "w", ZIP_DEFLATED) as z:
    for f in ["metadata.json", "extension.js"]:
        z.write(extension/f, f)
PY
(cd "$stage"; find usr -type f -print0 | LC_ALL=C sort -z | xargs -0 md5sum >DEBIAN/md5sums)
cat > "$stage/DEBIAN/control" <<EOF
Package: spotilyrics
Version: 0.4.0-1
Architecture: amd64
Section: sound
Priority: optional
Maintainer: SpotiLyrics contributors <spotilyrics@localhost>
Installed-Size: $(du -sk "$stage/usr"|cut -f1)
Depends: libc6 (>= $glibc), libgcc-s1, libfontconfig1, libxkbcommon0, libxkbcommon-x11-0, libwayland-client0, libx11-6, libx11-xcb1, libxcursor1, libxi6, libxrandr2, libegl1, libvulkan1
Recommends: fonts-noto-cjk, pulseaudio-utils, zenity | xdg-desktop-portal
Description: Synchronized lyrics for local media players
 Displays word-level timing, translations and floating desktop lyrics.
 Uses MPRIS for local playback control and supports offline lyrics files.
EOF
chmod 755 "$stage" "$stage/DEBIAN"
dpkg-deb --root-owner-group -Zxz -z6 --build "$stage" "$out"
dpkg-deb --info "$out"
