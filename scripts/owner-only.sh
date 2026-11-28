# Files and folders only this user may read, as backend/src/owner_only.rs makes them: 0600 and 0700, and on Windows,
# where chmod doesn't keep other users out, an ACL with nothing inherited that gives this user full access and no one
# else any. A folder's ACE is inherited by what is made in it afterwards. Sourced by setup.sh and restore-backup.sh.

# `owner_only <path>...`: each an existing file or folder. Prints why on failure.
owner_only() {
  local p w grant
  for p in "$@"; do
    if [ -d "$p" ]; then chmod 700 "$p" && grant='(OI)(CI)F'; else chmod 600 "$p" && grant=F; fi || return 1
    case "$(uname -s)" in MINGW*|MSYS*|CYGWIN*) ;; *) continue ;; esac
    # Windows' whoami, not Git Bash's coreutils one, which comes first on its PATH.
    [ -n "${OWNER_SID:-}" ] || OWNER_SID=$(MSYS_NO_PATHCONV=1 "$(cygpath -u "${SYSTEMROOT:-C:\\Windows}")/System32/whoami.exe" \
      /user /fo csv /nh | tr -d '\r"' | cut -d, -f2)
    [[ $OWNER_SID == S-* ]] || { echo "couldn't tell this user's SID (whoami /user)"; return 1; }
    w=$(cygpath -w "$p")
    # Back to its folder's ACEs only (dropping any explicit ones, for other users), then those swapped for this user's.
    MSYS_NO_PATHCONV=1 icacls "$w" /reset >/dev/null &&
      MSYS_NO_PATHCONV=1 icacls "$w" /inheritance:r /grant:r "*$OWNER_SID:$grant" >/dev/null ||
      { echo "couldn't make $w owner-only (icacls)"; return 1; }
  done
}
