#!/usr/bin/env bash
# Builds the backend with `cargo build <args>`, runs the build, and runs it again whenever it exits with Loft's restart
# code: after an update, which builds before it restarts, or a restart from the web app. A restart runs the build on
# disk as it is, without cargo: a checkout pulled or edited since doesn't hold Loft down while it builds, or keep it
# down if it doesn't build. A release build that fails runs the build on disk, if there is one. Any other exit ends
# this script with that code. SIGTERM, SIGINT or SIGHUP stop Loft (or
# the build) and end the script. Used by start.sh and dev.sh.
# Keep RESTART_CODE in step with backend/src/updater.rs.
set -uo pipefail
RESTART_CODE=75
# Tells Loft to restart by exiting with that code, rather than replacing itself (exec), which leaves this loop.
export LOFT_RESTART_BY_EXIT=1
# Voice (whisper.cpp) is built in when the voice setting is on and CMake and libclang are there.
. "$(dirname "$0")/voice-feature.sh"
cd "$(dirname "$0")/../backend"

# Each step runs in the background so a signal reaches this script while it waits, rather than after the step ends.
# Its pid is `$!`, set as it starts: a signal right after that still stops it. Unset before the first step, which
# `set -u` would end the script on in macOS's bash 3.2, however it's spelled.
stop() {
  set +u
  [ -z "$!" ] || { kill "$!" 2>/dev/null; wait "$!"; }
  exit "$1"
}
trap 'stop 129' HUP
trap 'stop 130' INT
trap 'stop 143' TERM

# cargo's output also goes to a file, in a folder that lives no longer than the build: a release build that fails hands
# its text to Loft (below), which shows its errors. `done` says tee wrote it all: macOS's bash 3.2 doesn't wait for tee.
# On a terminal cargo still colors it and shows its progress bar, as it does writing to the terminal itself (Loft
# takes those out); "always" progress needs a width.
out=$(mktemp -d "${TMPDIR:-/tmp}/loft-build.XXXXXX")
trap 'rm -rf "$out"' EXIT
color=auto progress=auto width=80
if [ -t 2 ]; then color=always progress=always width=$(tput cols 2>/dev/null || echo 80); fi
CARGO_TERM_COLOR="${CARGO_TERM_COLOR:-$color}" CARGO_TERM_PROGRESS_WHEN="${CARGO_TERM_PROGRESS_WHEN:-$progress}" \
  CARGO_TERM_PROGRESS_WIDTH="${CARGO_TERM_PROGRESS_WIDTH:-$width}" cargo build "$@" $(voice_args) 2> >(tee "$out/log" >&2; : 2>/dev/null >"$out/done") &
wait "$!"
code=$?
profile=debug
for arg in "$@"; do [ "$arg" != --release ] || profile=release; done
bin="${CARGO_TARGET_DIR:-target}/$profile/loft"
[ ! -f "$bin.exe" ] || bin="$bin.exe"
# start.sh's release build that fails, with a build on disk, runs that build: an update may have pulled code this
# machine can't build (voice on Linux and Windows needs CMake and LLVM), and Loft stays up as the update left it.
# dev.sh's debug build that fails ends it.
if [ "$code" -ne 0 ]; then
  [ "$profile" = release ] && [ -f "$bin" ] || exit "$code"
  echo "loft: the build failed (see above), so this runs the build already on disk. If the error names whisper-rs-sys, voice needs CMake and LLVM: run ./setup.sh to check." >&2
  # Up to 2 s for tee to write cargo's last lines.
  for _ in 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20; do [ -e "$out/done" ] && break; sleep 0.1; done
  # Loft says so in Settings and Needs you while the build it runs is older than the checkout (updater.rs). The text,
  # not the file: nothing can rewrite it while Loft runs, and the file goes now.
  export LOFT_BUILD_FAILED="$(tail -c 65536 "$out/log")"
fi
rm -rf "$out"

while :; do
  "$bin" &
  wait "$!"
  code=$?
  [ "$code" -eq "$RESTART_CODE" ] || exit "$code"
  echo "loft: restarting" >&2
done
