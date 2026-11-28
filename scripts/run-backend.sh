#!/usr/bin/env bash
# Builds the backend with `cargo build <args>`, runs the build, and runs it again whenever it exits with Loft's restart
# code: after an update, which builds before it restarts, or a restart from the web app. A restart runs the build on
# disk as it is, without cargo: a checkout pulled or edited since doesn't hold Loft down while it builds, or keep it
# down if it doesn't build. Any other exit ends this script with that code. SIGTERM, SIGINT or SIGHUP stop Loft (or
# the build) and end the script. Used by start.sh and dev.sh.
# Keep RESTART_CODE in step with backend/src/updater.rs.
set -uo pipefail
RESTART_CODE=75
# Tells Loft to restart by exiting with that code, rather than replacing itself (exec), which leaves this loop.
export LOFT_RESTART_BY_EXIT=1
cd "$(dirname "$0")/../backend"

# Each step runs in the background so a signal reaches this script while it waits, rather than after the step ends.
pid=
stop() {
  [ -z "$pid" ] || { kill "$pid" 2>/dev/null; wait "$pid"; }
  exit "$1"
}
trap 'stop 129' HUP
trap 'stop 130' INT
trap 'stop 143' TERM

cargo build "$@" &
pid=$!
wait "$pid" || exit
profile=debug
for arg in "$@"; do [ "$arg" != --release ] || profile=release; done
bin="${CARGO_TARGET_DIR:-target}/$profile/loft"
[ ! -f "$bin.exe" ] || bin="$bin.exe"

while :; do
  "$bin" &
  pid=$!
  wait "$pid"
  code=$?
  [ "$code" -eq "$RESTART_CODE" ] || exit "$code"
  echo "loft: restarting" >&2
done
