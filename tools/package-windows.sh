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
    msys*|cygwin*) input=$(cygpath -w "$input"); output=$(cygpath -w "$output");;
esac
"${MAKENSIS:-makensis}" -V3 "-DINPUT=$input" "-DOUTPUT=$output" packaging/windows/SpotiLyrics.nsi
