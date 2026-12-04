#!/bin/bash
set -euo pipefail

binary="$1"
wire="$2"
unset XDG_SESSION_ID WAYLAND_SOCKET
export PRESSENSE_KWIN_LAB=1
lab="$(mktemp -d)"
install -d -m 700 "$lab/run" "$lab/config" "$lab/data" "$lab/cache"
export XDG_RUNTIME_DIR="$lab/run" XDG_CONFIG_HOME="$lab/config" XDG_DATA_HOME="$lab/data" XDG_CACHE_HOME="$lab/cache"
export XDG_CURRENT_DESKTOP=KDE XDG_SESSION_TYPE=wayland LIBGL_ALWAYS_SOFTWARE=1 WAYLAND_DISPLAY=pressense-kde-lab

kwin_wayland --virtual --socket "$WAYLAND_DISPLAY" --no-lockscreen --no-global-shortcuts --no-kactivities >"$lab/kwin.log" 2>&1 &
compositor=$!
cleanup() {
    kill "$compositor" 2>/dev/null || true
    wait "$compositor" 2>/dev/null || true
    if [[ -f "$lab/kwin.log" ]]; then cat "$lab/kwin.log"; fi
    rm -rf "$lab"
}
trap cleanup EXIT
for attempt in $(seq 1 60); do
    [[ ! -S "$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY" ]] || break
    kill -0 "$compositor"
    sleep .2
done
test -S "$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY"
kwin_wayland --version
"$binary" linux-probe | tee "$lab/probe"
grep -F 'Plasma Wayland environment yes' "$lab/probe"
grep -E 'KWin DPMS protocol (advertised|unavailable; OS idle)' "$lab/probe"
grep -E '^[^ ]+[[:space:]]+DPMS (on|unavailable)' "$lab/probe"
"$binary" monitors | tee "$lab/outputs"
grep -E '^[^ ]+[[:space:]]+DPMS (on|unavailable)' "$lab/outputs"
if grep -qF 'KWin DPMS protocol advertised' "$lab/probe"; then
    "$wire" --nested-kwin
else
    echo "KWin did not advertise DPMS on the virtual output. Verified the OS idle fallback."
fi
