#!/usr/bin/env bash
# Voice on Windows and Linux (whisper.cpp, the `whisper` Cargo feature) is the user's choice: the "voice" setting in
# .loft/settings.json (off until setup.sh asks, or Settings → Voice turns it on). Building it needs CMake and libclang.
#   voice-feature.sh          prints `--features whisper` when the setting is on and the tools are there; else nothing
#                             (a line on stderr says why, when voice is on but the tools aren't)
#   voice-feature.sh tools    prints `cmake=0|1` and `libclang=0|1`
#   voice-feature.sh install  prints the command that installs CMake, a C++ compiler and libclang on this machine
#   voice-feature.sh size     prints what those weigh here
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

# The one table of voice's packages, per OS and package manager: setup.sh runs the command, the web shows it to copy.
voice_install() {
  case "$(uname -s)" in MINGW*|MSYS*) echo "winget install -e --id Kitware.CMake; winget install -e --id LLVM.LLVM"; return ;; esac
  if command -v apt-get >/dev/null; then echo "sudo apt-get install -y cmake build-essential libclang-dev"
  elif command -v dnf >/dev/null; then echo "sudo dnf install -y cmake gcc-c++ clang-devel"
  elif command -v pacman >/dev/null; then echo "sudo pacman -S --needed cmake base-devel clang"
  else echo "install CMake, a C++ compiler and libclang with your package manager"; fi
}
# What they weigh, measured: Debian's cmake + build-essential + libclang-dev is about 850 MB installed; Fedora's
# cmake + gcc-c++ + clang-devel a 287 MB download; on Windows CMake's installer is 38 MB and LLVM's official x64 package 860 MB.
voice_size() {
  case "$(uname -s)" in MINGW*|MSYS*) echo "about 900 MB to download"; return ;; esac
  if command -v apt-get >/dev/null; then echo "about 850 MB"
  elif command -v dnf >/dev/null; then echo "about 290 MB to download"
  else echo "a few hundred MB"; fi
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
    install) voice_install ;;
    size) voice_size ;;
    *) voice_args ;;
  esac
fi
