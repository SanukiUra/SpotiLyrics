#!/usr/bin/env bash
# No real system session, input device, or speakers. Use the isolated null sink.
set -euo pipefail
cd "$(dirname "$0")/.."
if [[ "${SPOTILYRICS_ISOLATED_AUDIO:-}" != yes ]]; then
    cargo test --locked --manifest-path Cargo.toml -p spotilyrics-client --lib --no-run
    exec dbus-run-session -- env SPOTILYRICS_ISOLATED_AUDIO=yes bash "$PWD/tools/bass.sh"
fi
dir=$(mktemp -d)
export XDG_RUNTIME_DIR="$dir" XDG_STATE_HOME="$dir/state" XDG_CONFIG_HOME="$dir/config" XDG_CACHE_HOME="$dir/cache"
export PULSE_SERVER="unix:$dir/pulse/native"
unset PIPEWIRE_REMOTE
pids=()
cleanup() {
    for pid in "${pids[@]}"; do kill "$pid" 2>/dev/null || true; done
    wait || true
    rm -r -- "$dir"
}
trap cleanup EXIT
pipewire >"$dir/pw.log" 2>&1 & pids+=("$!")
pipewire-pulse >"$dir/pulse.log" 2>&1 & pids+=("$!")
wireplumber >"$dir/wp.log" 2>&1 & pids+=("$!")
for _ in {1..120}; do if pactl info >/dev/null 2>&1; then break; fi; sleep .04; done
pactl load-module module-null-sink sink_name=spotilyrics_test >/dev/null
pactl set-default-sink spotilyrics_test
pactl list short sources | grep 'spotilyrics_test.monitor'
python3 - "$dir/tone.wav" <<'PY'
import math,sys,struct,wave
with wave.open(sys.argv[1],'wb') as out:
    out.setparams((1,2,48000,0,'NONE',''))
    out.writeframes(b''.join(struct.pack('<h',int(31500*math.sin(math.tau*i/600)) if i%24000>13200 else 0) for i in range(48000*4)))
PY
paplay --device=spotilyrics_test "$dir/tone.wav" & pids+=("$!")
cargo test --locked --manifest-path Cargo.toml -p spotilyrics-client --lib pulse::tests::output_monitor -- --ignored --nocapture
