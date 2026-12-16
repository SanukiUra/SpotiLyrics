#!/usr/bin/env bash
# Build only the local-session native library. Gradle owns Kotlin and packaging.
set -euo pipefail
cd "$(dirname "$0")/.."
source tools/release-paths.sh
spotilyrics_release_paths -Clink-arg=-Wl,-z,max-page-size=16384
ndk=${ANDROID_NDK_HOME:-${ANDROID_NDK_ROOT:-${ANDROID_HOME:?set ANDROID_HOME}/ndk/27.2.12479018}}
case "$(uname -s)" in
    Linux) tag=linux-x86_64 ;;
    Darwin) tag=darwin-x86_64 ;;
    *) echo 'Use a Linux or macOS build host' >&2; exit 2 ;;
esac
bin="$ndk/toolchains/llvm/prebuilt/$tag/bin"
lint=false
if [[ ${1:-} == --clippy ]]; then lint=true; shift; fi
for abi in "${@:-arm64-v8a}"; do
    case "$abi" in
        arm64-v8a) target=aarch64-linux-android ;;
        x86_64) target=x86_64-linux-android ;;
        *) echo "Unsupported ABI $abi" >&2; exit 2 ;;
    esac
    cc="$bin/${target}29-clang"
    [[ -x "$cc" ]] || { echo "Missing $cc" >&2;exit 1; }
    prefix=${target//-/_}
    upper=$(tr '[:lower:]' '[:upper:]' <<< "$prefix")
    export "CC_$prefix=$cc" "CXX_$prefix=$cc++" "AR_$prefix=$bin/llvm-ar"
    export "CARGO_TARGET_${upper}_LINKER=$cc"
    flags=(-j "${CARGO_BUILD_JOBS:-8}" --locked --target-dir target --target "$target" --release -p spotilyrics-android)
    if [[ $lint == true ]]; then
        cargo clippy "${flags[@]}" -- -D warnings
        continue
    fi
    cargo build "${flags[@]}"
    dst=apps/android/build/spotilyrics-libs/$abi
    mkdir -p "$dst"
    install -m755 "target/$target/release/libspotilyrics_android.so" "$dst/"
done
