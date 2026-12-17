#!/usr/bin/env bash
# Run on macOS with the Xcode command line tools. Use an ad hoc signature
# locally. No bundle, entitlement or certificate is submitted externally.
set -euo pipefail
cd "$(dirname "$0")/.."
source tools/release-paths.sh
spotilyrics_release_paths
[[ $(uname -s) == Darwin ]] || { echo 'macOS host required' >&2; exit 1; }
export MACOSX_DEPLOYMENT_TARGET="${MACOSX_DEPLOYMENT_TARGET:-14.2}"
# Stripping intermediate proc-macro dylibs can make their Rust metadata
# unreadable to rustc with the macOS 27 linker. Strip only the final binaries.
export CARGO_PROFILE_RELEASE_STRIP=none
args=(--locked --manifest-path Cargo.toml --target-dir target --release -p spotilyrics-desktop)
cargo build "${args[@]}" --bins
temp=$(mktemp -d)
trap 'rm -rf -- "$temp"' EXIT
cargo run "${args[@]}" --example icons -- "$temp"
app="$temp/SpotiLyrics.app"
contents="$app/Contents"
mkdir -p "$contents/MacOS" "$contents/Resources"
install -m755 target/release/spotilyrics "$contents/MacOS/SpotiLyrics"
xcrun strip -x "$contents/MacOS/SpotiLyrics"
# These winit imports are first called on opening the floating window. An
# incorrect framework ordinal can leave a null lazy binding at that point.
xcrun nm -mu "$contents/MacOS/SpotiLyrics" > "$temp/imports"
if grep -E '_CGDisplay(CreateUUIDFromDisplayID|GetDisplayIDFromUUID) ' "$temp/imports" | grep -vE '\(from (ColorSync|ApplicationServices)\)'; then
    echo 'Invalid display identity bindings. Rebuild using the system SDK.' >&2
    exit 1
fi
install -m644 LICENSE licenses/*.txt crates/spotilyrics-lyrics/data/opencc/LICENSE.* "$contents/Resources/"
install -m644 crates/spotilyrics-lyrics/data/opencc/NOTICE "$contents/Resources/NOTICE-OpenCC"
iconutil --convert icns --output "$contents/Resources/SpotiLyrics.icns" "$temp/SpotiLyrics.iconset"
cp apps/desktop/Info.plist "$contents/Info.plist"
plutil -lint "$contents/Info.plist"
codesign --force --sign - --timestamp=none "$app"
codesign --verify --strict "$app"
out=dist/SpotiLyrics-macOS
mkdir -p "$out"
ditto -c -k --keepParent "$app" "$out/SpotiLyrics.app.zip"
install -m755 target/release/spotilyrics-engine "$out/"
xcrun strip -x "$out/spotilyrics-engine"
codesign --force --sign - --timestamp=none "$out/spotilyrics-engine"
codesign --verify --strict "$out/spotilyrics-engine"
(cd "$out"; shasum -a 256 SpotiLyrics.app.zip spotilyrics-engine > SHA256SUMS; shasum -a 256 -c SHA256SUMS)
volume="$temp/volume"
mkdir "$volume"
ditto "$app" "$volume/SpotiLyrics.app"
ln -s /Applications "$volume/Applications"
image="dist/SpotiLyrics-0.2.0-macos-$(uname -m).dmg"
hdiutil create -ov -format UDZO -fs HFS+ -volname SpotiLyrics -srcfolder "$volume" "$image"
hdiutil verify "$image"
