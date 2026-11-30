#!/usr/bin/env bash
# Voice on Windows and Linux (whisper.cpp, the `whisper` Cargo feature) is the user's choice: the "voice" setting in
# .loft/settings.json (off until setup.sh asks, or Settings → Voice turns it on). Building it needs CMake and libclang.
#   voice-feature.sh          prints `--features whisper` when the setting is on and the tools are there; else nothing
#                             (a line on stderr says why, when voice is on but the tools aren't)
#   voice-feature.sh tools    prints `cmake=0|1` and `libclang=0|1`
# Used by setup.sh, dev.sh and the updater (backend/src/updater.rs). A Mac never builds whisper.
HERE_VF="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

voice_tools() {
  local clang=0 pattern cmake=0
  command -v cmake >/dev/null && cmake=1
  # winget changes PATH only for new processes, so Windows' usual install folder counts too.
  [ -f "/c/Program Files/CMake/bin/cmake.exe" ] && cmake=1
  if command -v llvm-config >/dev/null; then clang=1; fi
  # `compgen -G` is true when any file matches (ls fails if just one of its patterns doesn't).
  for pattern in "${LIBCLANG_PATH:-/nowhere}/libclang*" "${LIBCLANG_PATH:-/nowhere}/clang.dll" "/c/Program Files/LLVM/bin/libclang.dll" "/usr/lib/llvm-*/lib/libclang*.so*" "/usr/lib*/libclang*.so*" "/usr/lib/*/libclang*.so*"; do
    compgen -G "$pattern" >/dev/null && clang=1
  done
  echo "cmake=$cmake"
  echo "libclang=$clang"
}

# Whether the voice setting is on. Not there (setup.sh never asked): off.
voice_wanted() {
  [ "$(uname -s)" = Darwin ] && return 1
  grep -Eq '"voice"[[:space:]]*:[[:space:]]*true' "$HERE_VF/../.loft/settings.json" 2>/dev/null
}

voice_args() {
  voice_wanted || return 0
  if [ "$(voice_tools | grep -c '=1')" = 2 ]; then
    echo "--features whisper"
  else
    echo "Voice is on but it needs CMake and LLVM, which aren't here: building without it. Run ./setup.sh to add them." >&2
  fi
}

if [ "${BASH_SOURCE[0]}" = "$0" ]; then
  case "${1:-}" in
    tools) voice_tools ;;
    *) voice_args ;;
  esac
fi
