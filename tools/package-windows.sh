#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
input=${SPOTILYRICS_WINDOWS_OUT:-"$PWD/dist/SpotiLyrics-Windows"}
input=$(cd "$input" && pwd)
(cd "$input" && sha256sum -c SHA256SUMS)
mkdir -p dist
output=${SPOTILYRICS_WINDOWS_INSTALLER:-"$PWD/dist/SpotiLyrics-0.1.0-windows-x64-setup.exe"}
mkdir -p "$(dirname "$output")"
case "$OSTYPE" in
    msys*|cygwin*)
        # The stock Windows installer for NSIS can omit amd64 stubs.
        # In MSYS2 use: pacman -S mingw-w64-ucrt-x86_64-nsis
        # Also detect the default MSYS2 location when run from Git Bash.
        if [[ -z ${MAKENSIS:-} && -z ${NSISDIR:-} ]]; then
            for prefix in /ucrt64 /c/msys64/ucrt64; do
                if [[ -x "$prefix/bin/makensis.exe" && -f "$prefix/share/nsis/Stubs/zlib-amd64-unicode" ]]; then
                    MAKENSIS="$prefix/bin/makensis.exe"
                    NSISDIR=$(cygpath -w "$prefix/share/nsis")
                    export NSISDIR
                    break
                fi
            done
        fi
        input=$(cygpath -w "$input")
        output=$(cygpath -w "$output")
        ;;
esac
"${MAKENSIS:-makensis}" -V3 "-DINPUT=$input" "-DOUTPUT=$output" packaging/windows/SpotiLyrics.nsi
