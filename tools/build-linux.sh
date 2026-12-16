#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
source tools/release-paths.sh
spotilyrics_release_paths
if [[ $(uname -s) != Linux ]]; then
    echo 'Linux host required' >&2
    exit 1
fi
cargo build --locked --manifest-path Cargo.toml --target-dir target \
    --release -p spotilyrics-desktop --bins
out=dist/SpotiLyrics
mkdir -p "$out"
install -m755 target/release/spotilyrics "$out/"
install -m755 target/release/spotilyrics-engine "$out/spotilyrics-engine"
install -m644 LICENSE licenses/*.txt "$out/"
install -m644 assets/icon.svg "$out/spotilyrics.svg"
install -m644 crates/spotilyrics-lyrics/data/opencc/LICENSE.* "$out/"
install -m644 crates/spotilyrics-lyrics/data/opencc/NOTICE "$out/NOTICE-OpenCC"
(
    cd "$out"
    ./spotilyrics --help > USAGE.txt
    sha256sum spotilyrics spotilyrics-engine > SHA256SUMS
    sha256sum -c SHA256SUMS
)
