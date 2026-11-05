#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "$0")/.."
root=$PWD
work=$(mktemp -d)
app_pid=
x_pid=
cleanup() {
    if [[ -n $app_pid ]]; then kill "$app_pid" 2>/dev/null || true; fi
    if [[ -n $x_pid ]]; then kill "$x_pid" 2>/dev/null || true; fi
    rm -rf "$work"
}
trap cleanup EXIT

mkdir -p "$work/gcode" "$work/config" "$work/data"
cp scripts/screenshot.nc "$work/gcode/pocket.nc"
Xvfb -displayfd 3 -screen 0 480x272x24 -nolisten tcp 3>"$work/display" >"$work/x.log" 2>&1 &
x_pid=$!
for ((i = 0; i < 100; i++)); do
    [[ -s $work/display ]] && break
    kill -0 "$x_pid" 2>/dev/null || { tail -20 "$work/x.log"; exit 1; }
    sleep 0.1
done
[[ -s $work/display ]] || { tail -20 "$work/x.log"; exit 1; }
DISPLAY=":$(cat "$work/display")"
export DISPLAY
export LIBGL_ALWAYS_SOFTWARE=1
export XDG_CONFIG_HOME="$work/config"
export XDG_DATA_HOME="$work/data"
export HOME="$work"
"$root/target/debug/ttycnc" --port Simulator --dir "$work/gcode" \
    --config "$work/config/ttycnc.conf" >"$work/app.log" 2>&1 &
app_pid=$!
window=$(timeout 15s xdotool search --sync --onlyvisible --pid "$app_pid" --name '^ttycnc$')
xdotool windowfocus --sync "$window"
xdotool mousemove 479 271
sleep 2

capture() {
    sleep 0.4
    kill -0 "$app_pid" 2>/dev/null || { cat "$work/app.log"; exit 1; }
    import -window "$window" -strip "$root/doc/screenshots/$1.png"
}
key() { xdotool key --clearmodifiers "$@"; sleep 0.2; }

capture jog
key Tab
key Down Return
capture files
key Tab
capture macros
key Tab
key Return
sleep 2
key space
capture run
key Tab
key i
capture view
key Tab
capture device
