set shell := ["bash", "-cu"]
set lazy := true

import? ".env.just"

root := env_var_or_default("ROOT", invocation_directory())

default:
  just build

build:
  cargo build --release

build-armv7l:
  nix build .#ttycnc-armv7l

run *args:
  cargo run -- {{args}}

# Refresh the README images using an isolated simulator and X server.
screenshots:
  #!/usr/bin/env bash
  set -euo pipefail
  cd {{quote(justfile_directory())}}
  cargo build
  root=$PWD
  log="$root/screenshots.log"
  : >"$log"
  work=$(mktemp -d)
  app_pid=
  x_pid=
  cleanup() {
      if [[ -n $app_pid ]]; then kill "$app_pid" 2>/dev/null || true; fi
      if [[ -n $x_pid ]]; then kill "$x_pid" 2>/dev/null || true; fi
      rm -rf "$work"
  }
  trap cleanup EXIT
  fail() {
      echo "screenshots: $1, see $log" >&2
      tail -20 "$log" >&2
      exit 1
  }

  mkdir -p "$work/gcode" "$work/config" "$work/data"
  cp scripts/screenshot.nc "$work/gcode/pocket.nc"
  Xvfb -displayfd 3 -screen 0 480x272x24 -nolisten tcp 3>"$work/display" >>"$log" 2>&1 &
  x_pid=$!
  for ((i = 0; i < 100; i++)); do
      [[ -s $work/display ]] && break
      kill -0 "$x_pid" 2>/dev/null || fail "Xvfb exited"
      sleep 0.1
  done
  [[ -s $work/display ]] || fail "Xvfb did not start"
  DISPLAY=":$(cat "$work/display")"
  export DISPLAY
  export LIBGL_ALWAYS_SOFTWARE=1
  export XDG_CONFIG_HOME="$work/config"
  export XDG_DATA_HOME="$work/data"
  export HOME="$work"
  "$root/target/debug/ttycnc" --port Simulator --dir "$work/gcode" \
      --config "$work/config/ttycnc.conf" >>"$log" 2>&1 &
  app_pid=$!
  window=
  for ((i = 0; i < 150; i++)); do
      kill -0 "$app_pid" 2>/dev/null || fail "ttycnc exited"
      window=$(xdotool search --onlyvisible --pid "$app_pid" --name '^ttycnc$' 2>/dev/null | head -1) || true
      [[ -n $window ]] && break
      sleep 0.1
  done
  [[ -n $window ]] || fail "no ttycnc window after 15s"
  xdotool windowfocus --sync "$window"
  xdotool mousemove 479 271
  sleep 2

  capture() {
      sleep 0.4
      kill -0 "$app_pid" 2>/dev/null || fail "ttycnc exited"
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

lint: lint-rust lint-meta

lint-rust:
  cargo clippy --all-targets -- -D warnings

lint-meta:
  treefmt --fail-on-change

fmt:
  treefmt

test:
  cargo test

check: lint test
