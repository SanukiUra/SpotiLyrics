#!/usr/bin/env bash
# Each run gets a private display, bus, preferences, cache and media players.
set -euo pipefail
cd "$(dirname "$0")/.."
if [[ -z ${VK_DRIVER_FILES:-} && -z ${VK_ICD_FILENAMES:-} ]]; then
    for icd in /usr/share/vulkan/icd.d/lvp*.json; do
        if [[ -f $icd ]]; then export VK_DRIVER_FILES="$icd"; break; fi
    done
fi
export GDK_BACKEND=x11 GDK_SCALE=1 GIO_USE_VFS=local LIBGL_ALWAYS_SOFTWARE=1 NO_AT_BRIDGE=1
export SPOTILYRICS_PROFILE="${SPOTILYRICS_PROFILE:-release}"
export PYTHONDONTWRITEBYTECODE=1
unset WAYLAND_DISPLAY
if [[ "$#" -eq 0 ]]; then set -- smoke interactions interlude stress; fi
for suite in "$@"; do
    case "$suite" in smoke|interactions|interlude|stress|idle|matching|visual|fonts) ;; *) echo "Unknown suite: $suite" >&2; exit 2 ;; esac
    echo "Running $suite on an isolated display"
    (
        temp=$(mktemp -d)
        trap 'rm -r -- "$temp"' EXIT
        export XDG_CACHE_HOME="$temp/cache" XDG_CONFIG_HOME="$temp/config" XDG_DATA_HOME="$temp/data"
        export XDG_RUNTIME_DIR="$temp/run" HOME="$temp"
        mkdir -m700 "$XDG_RUNTIME_DIR"
        # Keep this suite's display alive between consecutive application launches.
        dbus-run-session -- xvfb-run -a -s "-screen 0 1440x960x24 -nolisten tcp -noreset" \
            /usr/bin/python3 "tools/$suite.py"
    )
done
