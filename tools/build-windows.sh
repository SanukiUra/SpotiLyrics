#!/usr/bin/env bash
# Git Bash on a Windows Rust host, or Linux with a configured MinGW linker.
set -euo pipefail
cd "$(dirname "$0")/.."
source tools/release-paths.sh
target=${SPOTILYRICS_WINDOWS_TARGET:-}
if [[ -z $target ]]; then
    if [[ $OSTYPE != msys* && $OSTYPE != cygwin* ]]; then
        echo 'Set SPOTILYRICS_WINDOWS_TARGET to a configured Windows target when cross-compiling' >&2
        exit 1
    fi
    target=$(rustc -vV | sed -n 's/^host: //p' | tr -d '\r')
fi
# Keep both installed executables usable without the Visual C++ Redistributable.
# An explicit target leaves host build scripts and proc macros on the host CRT.
if [[ $target == *-windows-msvc ]]; then
    spotilyrics_release_paths -Ctarget-feature=+crt-static
else
    spotilyrics_release_paths
fi
cargo build --locked --manifest-path Cargo.toml --target-dir target --target "$target" \
    --release -p spotilyrics-desktop --bins
bin="target/$target/release"
if [[ $target == *-windows-msvc ]] && \
    LC_ALL=C grep -aiEq '(vcruntime|msvcp)14[0-9](_[0-9]+)?\.dll' "$bin"/spotilyrics{,-engine}.exe; then
    echo 'The release still depends on a separate Visual C++ runtime.' >&2
    exit 1
fi
out=${SPOTILYRICS_WINDOWS_OUT:-dist/SpotiLyrics-Windows}
mkdir -p "$out"
install -m755 "$bin/spotilyrics.exe" "$bin/spotilyrics-engine.exe" "$out/"
install -m644 LICENSE licenses/*.txt crates/spotilyrics-lyrics/data/opencc/LICENSE.* "$out/"
install -m644 crates/spotilyrics-lyrics/data/opencc/NOTICE "$out/NOTICE-OpenCC"
(cd "$out"; sha256sum spotilyrics.exe spotilyrics-engine.exe > SHA256SUMS; sha256sum -c SHA256SUMS)
