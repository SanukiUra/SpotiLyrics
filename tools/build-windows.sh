#!/usr/bin/env bash
# Git Bash on a Windows Rust host, or Linux with a configured MinGW linker.
set -euo pipefail
cd "$(dirname "$0")/.."
source tools/release-paths.sh
spotilyrics_release_paths
args=(--locked --manifest-path Cargo.toml --target-dir target --release -p spotilyrics-desktop --bins)
bin=target/release
if [[ -n ${SPOTILYRICS_WINDOWS_TARGET:-} ]]; then
    args+=(--target "$SPOTILYRICS_WINDOWS_TARGET")
    bin="target/$SPOTILYRICS_WINDOWS_TARGET/release"
elif [[ $OSTYPE != msys* && $OSTYPE != cygwin* ]]; then
    echo 'Set SPOTILYRICS_WINDOWS_TARGET to a configured Windows target when cross-compiling' >&2
    exit 1
fi
cargo build "${args[@]}"
out=${SPOTILYRICS_WINDOWS_OUT:-dist/SpotiLyrics-Windows}
mkdir -p "$out"
install -m755 "$bin/spotilyrics.exe" "$bin/spotilyrics-engine.exe" "$out/"
install -m644 LICENSE licenses/*.txt crates/spotilyrics-lyrics/data/opencc/LICENSE.* "$out/"
install -m644 crates/spotilyrics-lyrics/data/opencc/NOTICE "$out/NOTICE-OpenCC"
(cd "$out"; sha256sum spotilyrics.exe spotilyrics-engine.exe > SHA256SUMS; sha256sum -c SHA256SUMS)
