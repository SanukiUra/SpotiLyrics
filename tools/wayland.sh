#!/usr/bin/env bash
# Independent compositor and runtime directory. No interaction with the user's session.
set -euo pipefail
cd "$(dirname "$0")/.."
cargo build --locked --manifest-path Cargo.toml -p spotilyrics-desktop --features lifecycle-test --bin spotilyrics
runtime=$(mktemp -d)
export XDG_RUNTIME_DIR=$runtime
export XDG_CONFIG_HOME=$runtime/config XDG_CACHE_HOME=$runtime/cache XDG_DATA_HOME=$runtime/data
export GSETTINGS_BACKEND=memory WAYLAND_DISPLAY=spotilyrics-qa
unset DISPLAY
weston=${SPOTILYRICS_WESTON:-weston}
# With no input seat, kiosk-shell never reactivates a covered view after
# its replacement closes. A desktop shell services both frame callbacks.
# Keep the compositor's helper process group separate from the test runner.
# Weston signals its shell helpers on exit, including on missing seat setups.
setsid "$weston" --no-config -B headless --renderer=pixman --width=1100 --height=730 --shell=desktop-shell.so -S "$WAYLAND_DISPLAY" --idle-time=0 >"$runtime/weston.log" 2>&1 &
compositor=$!
cleanup() {
  kill "$compositor" 2>/dev/null || true
  wait "$compositor" || true
  rm -r -- "$runtime"
}
trap cleanup EXIT
for _ in {1..150}; do
  if ! kill -0 "$compositor"; then tail -20 "$runtime/weston.log"; exit 1; fi
  if [[ -S "$runtime/$WAYLAND_DISPLAY" ]]; then break; fi
  sleep .02
done
for ((i=1; i<=${SPOTILYRICS_STRESS_COUNT:-10}; ++i)); do
  SPOTILYRICS_LIFECYCLE_TEST=1 timeout 40 target/debug/spotilyrics --demo --offline >"$runtime/trial.log" 2>&1 || { code=$?; tail -25 "$runtime/trial.log"; exit "$code"; }
  SPOTILYRICS_OVERLAY_TEST=2 timeout 50 target/debug/spotilyrics --demo --offline >"$runtime/close.log" 2>&1 || { code=$?; tail -25 "$runtime/close.log"; exit "$code"; }
  grep -q 'main still presenting after 2 overlays' "$runtime/close.log"
  echo "Wayland $i OK · zero size, restore, close/reopen overlay, main present, exit"
done
# A normal debug build must remain usable afterwards.
cargo build --locked --manifest-path Cargo.toml -p spotilyrics-desktop --bin spotilyrics
