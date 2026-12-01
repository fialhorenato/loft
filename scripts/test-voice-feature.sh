#!/usr/bin/env bash
# Tests for scripts/voice-feature.sh: the build includes voice only when the setting is on and the tools are there; a
# Mac never. `scripts/test-voice-feature.sh`
set -uo pipefail
cd "$(dirname "$0")"
T=$(mktemp -d); trap 'rm -rf "$T"' EXIT
fails=0
check() { if [ "$2" = "$3" ]; then echo "ok   $1"; else echo "FAIL $1: expected [$3], got [$2]"; fails=1; fi; }

if [ "$(uname -s)" != Darwin ]; then
  mkdir -p "$T/v/scripts" "$T/v/.loft" "$T/fakebin"; cp voice-feature.sh "$T/v/scripts/"
  vf() { PATH="$T/fakebin:/usr/bin:/bin" bash "$T/v/scripts/voice-feature.sh" "$@" 2>&1; }
  check "voice: never asked is off" "$(vf)" ""
  echo '{ "voice": false }' > "$T/v/.loft/settings.json"
  printf '#!/bin/sh\n' > "$T/fakebin/cmake"; printf '#!/bin/sh\n' > "$T/fakebin/llvm-config"; chmod +x "$T/fakebin/cmake" "$T/fakebin/llvm-config"
  check "voice: off builds without it even with the tools" "$(vf)" ""
  echo '{ "voice": true }' > "$T/v/.loft/settings.json"
  check "voice: on with the tools builds with it" "$(vf)" "--features whisper"
  check "voice: the tools are reported" "$(vf tools | tr '\n' ' ')" "cmake=1 libclang=1 "
  rm "$T/fakebin/cmake"
  # The script also looks in Windows' install folders, which a runner with CMake and LLVM has: nothing to hide from PATH.
  if [ -f "/c/Program Files/CMake/bin/cmake.exe" ] || [ -f "/c/Program Files/LLVM/bin/libclang.dll" ]; then echo "skip voice: on without the tools (this machine has them in Windows' install folders)"; else
  case "$(vf)" in *"needs CMake and LLVM"*) echo "ok   voice: on without the tools says so" ;; *) echo "FAIL voice: on without the tools: $(vf)"; fails=1 ;; esac
  fi
fi
exit $fails
