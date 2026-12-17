#!/usr/bin/env bash
# The debug signature lets the developer install and test locally. This
# script never starts adb, connects to a phone or changes any permission.
set -euo pipefail
cd "$(dirname "$0")/.."
variant=Debug
name=SpotiLyrics-debug.apk
abis=()
if [[ ${1:-} == --preview ]]; then
    shift
    variant=Preview
    name=SpotiLyrics-0.2.0-android-arm64-v8a.apk
    abis=(-Pabis=arm64-v8a)
fi
bash apps/android/gradlew -p apps/android --no-daemon "assemble$variant" "${abis[@]}" "$@"
out=dist/SpotiLyrics-Android
mkdir -p "$out"
flavor=$(tr '[:upper:]' '[:lower:]' <<<"$variant")
install -m644 "apps/android/build/outputs/apk/$flavor/SpotiLyrics-$flavor.apk" "$out/$name"
(cd "$out"; shasum -a 256 -- *.apk > SHA256SUMS; shasum -a 256 -c SHA256SUMS)
