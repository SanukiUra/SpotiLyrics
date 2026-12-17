#!/usr/bin/env bash
# Build the x64 Debian package against Zig's glibc headers and stubs.
set -euo pipefail
# Host build scripts run on the CI machine and use its native libc.
if [[ " $* " == *"/target/release/build/"* ]]; then
    exec cc "$@"
fi
args=()
for opt in "$@"; do
    case "$opt" in
        # Use the system unwinder. Zig supplies compiler-rt and its own LLD.
        -lgcc_s) args+=("$(gcc -print-file-name=libgcc_s.so.1)") ;;
        --target=*|-lgcc|-Wl,--as-needed|-Wl,--no-as-needed|-Wl,-Bdynamic|-Wl,-Bstatic|\
        -Wl,-z,nostart-stop-gc|-m64|-fuse-ld=lld|-B*/gcc-ld) ;;
        *) args+=("$opt") ;;
    esac
done
exec "${SPOTILYRICS_ZIG:?}" cc -target x86_64-linux-gnu.2.31 "${args[@]}"
