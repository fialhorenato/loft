#!/usr/bin/env bash
# Whether to build the backend with voice (the `whisper` feature, whisper.cpp): it needs CMake and libclang, which
# a Mac doesn't (Apple's model) and not every Windows or Linux machine has.
# Run it, or source it and call `voice_args`: it prints `--features whisper` when the tools are there, and nothing
# otherwise (with a line on stderr saying why). Used by setup.sh, dev.sh and the updater (backend/src/updater.rs).
voice_args() {
  [ "$(uname -s)" = Darwin ] && return 0
  local clang=0 pattern
  if command -v llvm-config >/dev/null; then clang=1; fi
  # `compgen -G` is true when any file matches (ls fails if just one of its patterns doesn't).
  for pattern in "${LIBCLANG_PATH:-/nowhere}/libclang*" "${LIBCLANG_PATH:-/nowhere}/clang.dll" "/usr/lib/llvm-*/lib/libclang*.so*" "/usr/lib*/libclang*.so*" "/usr/lib/*/libclang*.so*"; do
    compgen -G "$pattern" >/dev/null && clang=1
  done
  if command -v cmake >/dev/null && [ "$clang" = 1 ]; then
    echo "--features whisper"
  else
    echo "Voice is off: it needs CMake and LLVM. Run ./setup.sh to add them." >&2
  fi
}
if [ "${BASH_SOURCE[0]}" = "$0" ]; then voice_args; fi
