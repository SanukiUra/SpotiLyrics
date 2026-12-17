#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
source tools/release-paths.sh
spotilyrics_release_paths
if [[ $(uname -s) != Linux ]]; then
    echo 'Linux host required' >&2
    exit 1
fi
args=(--locked --manifest-path Cargo.toml --target-dir target --release -p spotilyrics-desktop --bins)
bin=target/release
# Only release packaging opts into the older glibc baseline. Regular builds
# and the test suite keep using the host toolchain.
if [[ -n ${SPOTILYRICS_ZIG:-} ]]; then
    target=x86_64-unknown-linux-gnu
    args+=(--target "$target")
    bin="target/$target/release"
    export CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER="$PWD/tools/linux-gnu-cc.sh"
    export CC_x86_64_unknown_linux_gnu="$PWD/tools/linux-gnu-cc.sh"
    export AR_x86_64_unknown_linux_gnu=ar
fi
cargo build "${args[@]}"
out=dist/SpotiLyrics
mkdir -p "$out"
install -m755 "$bin/spotilyrics" "$bin/spotilyrics-engine" "$out/"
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
