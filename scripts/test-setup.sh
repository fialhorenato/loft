#!/usr/bin/env bash
# End-to-end test of setup.sh and start.sh on a fresh checkout, as the CI runs it on Linux and on Windows (in Git Bash):
# setup answered through stdin must save a projects folder Loft can open, build, and start.sh must serve Loft. On
# Windows, setup must read back a C:\\… folder, and on a machine with nothing installed give a winget command for each
# requirement and check long paths; saying no leaves no logon task, and accepting it must create one task whose Loft
# serves with Windows' own PATH cut down to what Git for Windows adds (its cmd folder) and comes back after a restart
# and a crash; when schtasks can't create the task, the task's environment stays as it was; a second checkout that
# takes the task over must stop the first one's Loft and serve its own. start.sh's Loft must come back after a restart.
# `scripts/test-setup.sh` from a checkout that was never set up (no .loft/settings.json). Uses $LOFT_PORT, 7450 by
# default: not Loft's own 7420 or 7421, so it can run beside the Loft that is already running. It refuses a port that
# answers, and only ever restarts or kills a Loft it started. On Windows it changes the machine's PATH in the registry
# while the task runs, so it needs an administrator (the CI's), and refuses a machine that has a logon task named Loft.
set -uo pipefail
cd "$(dirname "$0")/.."
ROOT=$(pwd)
PORT=${LOFT_PORT:-7450}
export LOFT_PORT=$PORT
[ -e .loft/settings.json ] && { echo "This checkout is already set up (.loft/settings.json); run the test on a fresh one." >&2; exit 2; }
case "$(uname -s)" in MINGW*|MSYS*) WINDOWS=1 ;; *) WINDOWS=0 ;; esac
# curl's 7 is "couldn't connect": anything else (an answer, or a listener that hangs) is something already there.
curl -s -m 2 -o /dev/null "http://127.0.0.1:$PORT/"
[ $? = 7 ] || { echo "Something already answers on port $PORT (a running Loft?); run the test with LOFT_PORT set to a free port." >&2; exit 2; }
# The test installs, stops and deletes the logon task named Loft: one already there is someone's Loft.
[ "$WINDOWS" = 1 ] && MSYS_NO_PATHCONV=1 schtasks /Query /TN Loft >/dev/null 2>&1 \
  && { echo "There is already a logon task named Loft, which this test would replace; run the test on a machine without one (the CI)." >&2; exit 2; }
T=$(mktemp -d); START_PID=""; B=""; WIN_PATH=""; TASK_MADE=0
# The processes listening on $PORT (Windows pids on Windows).
listeners() {
  if [ "$WINDOWS" = 1 ]; then netstat -ano | tr -d '\r' | awk -v p=":$PORT" '$2 ~ p"$" && $4 == "LISTENING" {print $5}' | sort -u
  else lsof -t -iTCP:"$PORT" -sTCP:LISTEN 2>/dev/null; fi
}
parent() {
  if [ "$WINDOWS" = 1 ]; then powershell -NoProfile -NonInteractive -Command "(Get-CimInstance Win32_Process -Filter 'ProcessId=$1').ParentProcessId" 2>/dev/null | tr -d '\r'
  else ps -o ppid= -p "$1" 2>/dev/null | tr -d ' '; fi
}
# Whether process $1 is $2 or runs under it (both Windows pids on Windows), so the test never touches what it didn't start.
under() {
  local p=$1 _
  for _ in $(seq 1 12); do
    [ -n "$p" ] && [ "$p" != 0 ] && [ "$p" != 1 ] || return 1
    [ "$p" = "$2" ] && return 0
    p=$(parent "$p")
  done
  return 1
}
# The pids listening on $PORT that run under process $1, a pid of this shell's (its Windows pid on Windows).
ours() {
  local top=$1 pid
  [ -n "$top" ] || return 0
  [ "$WINDOWS" = 1 ] && { top=$(cat "/proc/$top/winpid" 2>/dev/null) || return 0; }
  for pid in $(listeners); do under "$pid" "$top" && echo "$pid"; done
}
# Kills the processes listening on $PORT that run under process $1, as a crash would.
kill_ours() {
  local pid
  for pid in $(ours "$1"); do
    if [ "$WINDOWS" = 1 ]; then taskkill //F //PID "$pid" >/dev/null 2>&1; else kill "$pid"; fi
  done
}
# Asks the Loft listening on $PORT to restart, if it runs under process $1; fails, sending nothing, if it doesn't.
restart_ours() {
  [ -n "$(ours "$1")" ] || { echo "    | port $PORT isn't served by the Loft this test started: no restart sent"; return 1; }
  local code
  code=$(curl -s -m 5 -o "$T/restart.out" -w '%{http_code}' -X POST -H 'Content-Type: application/json' -d '{}' "http://127.0.0.1:$PORT/api/restart")
  [ "$code" = 200 ] || { echo "    | the restart got $code: $(cat "$T/restart.out" 2>/dev/null)"; return 1; }
}
# Stops the Loft start.sh started: run-backend.sh (start.sh became it) stops Loft on SIGTERM and ends.
stop_loft() {
  [ -n "$START_PID" ] || return 0
  kill "$START_PID" 2>/dev/null
  for _ in $(seq 1 20); do kill -0 "$START_PID" 2>/dev/null || break; sleep 0.5; done
  # Windows: what didn't stop with it, from start.sh's own tree only.
  if [ "$WINDOWS" = 1 ] && kill -0 "$START_PID" 2>/dev/null; then taskkill //F //T //PID "$(cat "/proc/$START_PID/winpid")" >/dev/null 2>&1; fi
  wait "$START_PID" 2>/dev/null; START_PID=""
}
# Stops the logon task's Loft (run-service.sh with all it started, so it can't start Loft again) in this checkout and
# the second one, and deletes the task: only the one this test made.
remove_task() {
  [ "$TASK_MADE" = 1 ] && MSYS_NO_PATHCONV=1 schtasks /Query /TN Loft >/dev/null 2>&1 || return 0
  local r p
  for r in "$ROOT" ${B:+"$B"}; do
    p=$(cat "$r/.loft/service.pid" 2>/dev/null)
    [ -n "$p" ] && [ -e "/proc/$p/winpid" ] && MSYS_NO_PATHCONV=1 taskkill /F /T /PID "$(cat "/proc/$p/winpid")" >/dev/null 2>&1
    rm -f "$r/.loft/service.pid" "$r/.loft/service.env"
  done
  MSYS_NO_PATHCONV=1 schtasks /End /TN Loft >/dev/null 2>&1
  MSYS_NO_PATHCONV=1 schtasks /Delete /TN Loft /F >/dev/null 2>&1
}
remove_checkout() { [ -n "$B" ] && git worktree remove --force "$B" >/dev/null 2>&1; B=""; }
# Windows' own PATH (the machine's and this user's, in the registry) is what the logon task starts with, not this
# shell's. `win_path cut <path>` saves both and leaves only <path>, as the machine's; `win_path restore` puts them back.
win_path() {
  [ "$1" = cut ] || [ "$WIN_PATH" = cut ] || return 0
  # The values go through the environment: -Command reads extra arguments as more of its script.
  WP_OP=$1 WP_SAVED=$(cygpath -w "$T/win-path.json") WP_PATH=${2:-} powershell -NoProfile -NonInteractive -Command '
    $ErrorActionPreference = "Stop"
    $m = Get-Item "HKLM:\SYSTEM\CurrentControlSet\Control\Session Manager\Environment"; $u = Get-Item "HKCU:\Environment"
    if ($env:WP_OP -eq "cut") {
      @{ m = $m.GetValue("Path", $null, "DoNotExpandEnvironmentNames"); u = $u.GetValue("Path", $null, "DoNotExpandEnvironmentNames") } | ConvertTo-Json | Set-Content $env:WP_SAVED
      Set-ItemProperty $m.PSPath Path $env:WP_PATH -Type ExpandString
      Remove-ItemProperty $u.PSPath Path -ErrorAction SilentlyContinue
    } else {
      $o = Get-Content $env:WP_SAVED -Raw | ConvertFrom-Json
      Set-ItemProperty $m.PSPath Path $o.m -Type ExpandString
      if ($o.u) { Set-ItemProperty $u.PSPath Path $o.u -Type ExpandString } else { Remove-ItemProperty $u.PSPath Path -ErrorAction SilentlyContinue }
    }' || return 1
  if [ "$1" = cut ]; then WIN_PATH=cut; else WIN_PATH=""; fi
}
trap 'stop_loft; remove_task; remove_checkout; win_path restore; rm -rf "$T"' EXIT
fails=0
check() { if [ "$2" = "$3" ]; then echo "ok   $1"; else echo "FAIL $1: expected [$3], got [$2]"; fails=1; fi; }
# Windows: the ACEs icacls lists for $1, one `user:(rights)` per line, so an owner-only one is just `$USERNAME:(F)`.
aces() { MSYS_NO_PATHCONV=1 icacls "$(cygpath -w "$1")" 2>/dev/null | tr -d '\r' | grep -o '[^\\ ]*:([^ ]*$'; }
# Lines of file $1 that start with $2.
lines() { grep -c "^$2" "$1" 2>/dev/null; }
# Waits up to $3 seconds for file $1 to have more than $4 lines starting with $2. Loft comes back too fast to catch it
# down, so what logs its exit tells that it stopped.
grows() { for _ in $(seq 1 "$3"); do [ "$(lines "$1" "$2")" -gt "$4" ] && return 0; sleep 1; done; return 1; }

# A stand-in for Claude Code that is logged in, even on a machine that has it: the run Loft starts on its own (lofty's
# greeting) ends at once, so the test spends no real run and no run holds the restart up.
mkdir -p "$T/bin"; printf '#!/bin/sh\necho %s\n' "'{\"loggedIn\": true}'" > "$T/bin/claude"; chmod +x "$T/bin/claude"
export PATH="$T/bin:$PATH"

# The answers: Enter for no backup, then the projects folder, given as Windows writes it on Windows (C:\Users\…).
mkdir -p "$T/projects"
projects=$(cd "$T/projects" && pwd)
answer=$projects; form='/*'
[ "$WINDOWS" = 1 ] && answer=$(cygpath -w "$projects") form='[A-Za-z]:/*'
printf '\n%s\n' "$answer" | bash setup.sh > "$T/setup.log" 2>&1
rc=$?
check "setup.sh succeeds" "$rc" 0
[ "$rc" = 0 ] || sed 's/^/    | /' "$T/setup.log"
saved=$(sed -n 's/.*"projects_dir": *"\([^"]*\)".*/\1/p' .loft/settings.json 2>/dev/null)
# Windows can name one folder several ways (C:\Users\RUNNER~1\…), so it's compared as a file, not as text.
check "settings.json has the projects folder" "$([ -n "$saved" ] && [ "$saved" -ef "$projects" ] && echo same)" same
check "in the form Loft opens ($form)" "$([[ $saved == $form && $saved != *\\* ]] && echo yes || echo "$saved")" yes
again=$(bash setup.sh </dev/null 2>&1 | grep -A2 '^Projects folder$')
check "a second run reads it back" "$(echo "$again" | sed -n 2p)" "  ✓ $saved (change it under Settings)"
check "and finds the folder" "$(echo "$again" | grep -c '^  !')" 0

if [ "$WINDOWS" = 1 ] && [ "$rc" = 0 ]; then
  # chmod can't keep other users out on Windows: what setup writes in .loft gets an ACL for this user only.
  check ".loft is owner-only" "$(aces .loft)" "$USERNAME:(OI)(CI)(F)"
  # A restored backup too (with a stand-in sqlite3 when there's none: only the ACLs are checked here).
  mkdir -p "$T/backups/2026-11-08_031500" "$T/sq"
  echo db > "$T/backups/2026-11-08_031500/loft.db"; echo '{}' > "$T/backups/2026-11-08_031500/settings.json"
  command -v sqlite3 >/dev/null || { printf '#!/bin/sh\necho ok\n' > "$T/sq/sqlite3"; chmod +x "$T/sq/sqlite3"; }
  why=$(PATH="$T/sq:$PATH" bash -c '. scripts/restore-backup.sh; restore_backup "$1" "$2"' _ "$T/backups/2026-11-08_031500" "$T/restored/.loft")
  check "a backup restores" "$?:$why" "0:"
  check "into an owner-only folder" "$(aces "$T/restored/.loft")" "$USERNAME:(OI)(CI)(F)"
  for f in loft.db settings.json; do check "the restored $f is owner-only" "$(aces "$T/restored/.loft/$f")" "$USERNAME:(F)"; done

  # The backend writes the folder in Windows' form, JSON-escaped (C:\\Users\\…): setup reads it back as C:\Users\….
  cp .loft/settings.json "$T/settings.json"
  win_dir=$(cygpath -w "$projects")
  printf '{\n  "projects_dir": "%s"\n}\n' "$(printf '%s' "$win_dir" | sed 's/\\/\\\\/g')" > .loft/settings.json
  again=$(bash setup.sh </dev/null 2>&1 | grep -A2 '^Projects folder$')
  check "a C:\\ folder from Settings reads back" "$(echo "$again" | sed -n 2p)" "  ✓ $win_dir (change it under Settings)"
  check "and is found" "$(echo "$again" | grep -c '^  !')" 0
  cp "$T/settings.json" .loft/settings.json

  # A machine with nothing installed but Git for Windows (no cargo, node, claude or gh on the PATH, and a home with no
  # ~/.cargo): setup stops with a winget command for each. Run twice, with git's long paths forced off then on (the
  # command line's config beats every file's), to see the long paths checks too.
  mkdir -p "$T/home"
  git_dir=$(dirname "$(command -v git)")
  bare() {
    HOME=$T/home PATH="/usr/bin:$git_dir:$(cygpath -u "${SYSTEMROOT:-C:\\Windows}")/System32" \
      GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=core.longpaths GIT_CONFIG_VALUE_0=$1 bash setup.sh </dev/null > "$T/bare.log" 2>&1
  }
  has() { grep -cF -- "$1" "$T/bare.log"; }
  bare false
  check "with nothing installed, setup stops" "$?" 1
  check "but finds git" "$(has '✓ git')" 1
  for id in Rustlang.Rustup OpenJS.NodeJS.LTS Anthropic.ClaudeCode GitHub.cli Kitware.CMake; do
    check "and tells how to install $id" "$(has "Run: winget install -e --id $id")" 1
  done
  # The runner's LLVM is in its default folder, off this PATH, as right after winget installs it.
  check "and finds libclang in LLVM's own folder" "$(has '✓ libclang')" 1
  check "git's long paths off: it warns" "$(has '! long paths are off in git')" 1
  check "and tells how to turn them on" "$(has 'Run: git config --global core.longpaths true')" 1
  # Windows' own switch can't be flipped here (it's the machine's): the check must say what the registry says.
  if MSYS_NO_PATHCONV=1 reg query 'HKLM\SYSTEM\CurrentControlSet\Control\FileSystem' /v LongPathsEnabled 2>/dev/null | tr -d '\r' | grep 'REG_DWORD *0x1$' >/dev/null; then
    check "Windows' long paths on: it says so" "$(has '✓ long paths on in Windows')" 1
  else
    check "Windows' long paths off: it warns" "$(has '! long paths are off in Windows')" 1
    check "and tells how to turn them on" "$(has 'LongPathsEnabled -Value 1')" 1
  fi
  bare true
  check "git's long paths on: it says so" "$(has '✓ long paths on in git')" 1
  check "and doesn't warn" "$(has 'long paths are off in git')" 0
  [ "$(has '✓ long paths on in git')" = 1 ] || sed 's/^/    | /' "$T/bare.log"

  # No answer means no to the logon task: Loft runs only through start.sh.
  check "no to the logon task skips it" "$(grep -A1 '^Background task$' "$T/setup.log" | grep -c '✓ skipped')" 1
  check "and leaves no task" "$(MSYS_NO_PATHCONV=1 schtasks /Query /TN Loft >/dev/null 2>&1 && echo found || echo "not found")" "not found"
fi

# Windows: yes to the logon task creates it and starts its Loft hidden; a second run updates it without a second task.
if [ "$WINDOWS" = 1 ] && [ "$rc" = 0 ]; then
  answers() { curl -s -m 2 -o /dev/null "http://127.0.0.1:$PORT/api/info"; }
  # Waits up to $1 seconds for Loft to answer (1) or not (0), as $2 says.
  wait_for() { for _ in $(seq 1 "$1"); do if answers; then [ "$2" = 1 ] && return 0; else [ "$2" = 0 ] && return 0; fi; sleep 1; done; return 1; }
  # A standard Git for Windows install adds only its cmd folder (git, but no bash, dirname or mkdir) to Windows' PATH.
  win_path cut '%SystemRoot%\system32;%SystemRoot%;%SystemRoot%\System32\Wbem;%SystemRoot%\System32\WindowsPowerShell\v1.0\;'"$(cygpath -w /cmd)"
  check "Windows' PATH is cut down to Windows and Git's cmd folder" "$WIN_PATH" cut
  # Enter for no backup, then yes to the task. From here on, a task named Loft is this test's (none was there before).
  TASK_MADE=1
  printf '\ny\n' | bash setup.sh > "$T/task.log" 2>&1
  check "setup.sh with the logon task succeeds" "$?" 0
  check "it says the task is installed" "$(grep -c '✓ installed (task "Loft"' "$T/task.log")" 1
  xml=$(MSYS_NO_PATHCONV=1 schtasks /Query /XML /TN Loft 2>/dev/null | tr -d '\0\r' | sed 's/&quot;/"/g')
  hidden=$(echo "$xml" | grep -cF "<Arguments>-w hide /usr/bin/bash \"$(cygpath -m "$ROOT")/scripts/run-service.sh\"</Arguments>")
  check "the task runs this checkout's run-service.sh, hidden" "$hidden" 1
  [ "$hidden" = 1 ] || echo "$xml" | grep -A3 '<Exec>' | sed 's/^/    | /'
  check "at logon" "$(echo "$xml" | grep -c '<LogonTrigger>')" 1
  check "its Loft serves on port $PORT" "$(grep -c 'loft is running' "$T/task.log")" 1
  # The task really started with that PATH: the mintty it runs (run-service.sh's parent) has only Windows' folders
  # (/c/…) and Git's /cmd, none of Git's /usr/bin or /mingw64/bin.
  pp=$(cat "/proc/$(cat .loft/service.pid 2>/dev/null)/ppid" 2>/dev/null)
  extra=$(tr '\0' '\n' < "/proc/$pp/environ" 2>/dev/null | sed -n 's/^PATH=//p' | tr ':' '\n' | grep -v '^/[A-Za-z]/' | grep -vx '/cmd' | tr '\n' ' ')
  check "the task started with that PATH" "$([ -n "$pp" ] && [ -r "/proc/$pp/environ" ] && echo "${extra:-Windows and /cmd}")" "Windows and /cmd"
  check "the task's environment is owner-only" "$(aces .loft/service.env)" "$USERNAME:(F)"
  # Loft made its database in its owner-only .loft (an existing one is tightened when it starts).
  for f in loft.db loft.db-wal loft.db-shm; do
    [ -e ".loft/$f" ] && check "Loft's $f is owner-only" "$(aces ".loft/$f")" "$USERNAME:(F)"
  done
  [ "$(grep -c 'loft is running' "$T/task.log")" = 1 ] || { sed 's/^/    | /' "$T/task.log" | tail -n 20; cat "$LOCALAPPDATA/Loft/loft.log" 2>/dev/null | tail -n 20 | sed 's/^/    log | /'; }
  printf '\n\n' | bash setup.sh > "$T/task2.log" 2>&1
  check "a second run reinstalls it (the default)" "$(grep -c '✓ installed (task "Loft"' "$T/task2.log")" 1
  check "still one task" "$(MSYS_NO_PATHCONV=1 schtasks /Query /FO CSV /NH 2>/dev/null | tr -d '\r' | grep -c '^"\\Loft"')" 1
  # When schtasks can't create the task (a stand-in refuses /Create), the task's environment stays as it was, though
  # this run has another PATH, and the task's Loft comes back.
  cp .loft/service.env "$T/service.env"
  mkdir -p "$T/nosched"
  printf '#!/bin/sh\n[ "$1" = /Create ] && { echo "ERROR: refused by the test"; exit 1; }\nexec %q "$@"\n' \
    "$(cygpath -u "${SYSTEMROOT:-C:\\Windows}")/System32/schtasks.exe" > "$T/nosched/schtasks"
  chmod +x "$T/nosched/schtasks"
  printf '\n\n' | PATH="$T/nosched:$PATH" bash setup.sh > "$T/task3.log" 2>&1
  check "when schtasks can't create the task, setup says so" "$(grep -c "schtasks couldn't create the task" "$T/task3.log")" 1
  check "and leaves the task's environment as it was" "$(cmp -s .loft/service.env "$T/service.env" && echo same || echo changed)" same
  check "with nothing left over" "$([ -e .loft/service.env.new ] && echo left || echo none)" none
  check "and the task's Loft comes back" "$(wait_for 60 1 && echo 1 || echo 0)" 1
  [ "$(grep -c "schtasks couldn't create the task" "$T/task3.log")" = 1 ] || sed 's/^/    | /' "$T/task3.log" | tail -n 20
  # The task's run-service.sh, which runs this test's Loft.
  svc() { cat .loft/service.pid 2>/dev/null; }
  if answers; then
    log=$LOCALAPPDATA/Loft/loft.log
    # A restart from the web app exits with the restart code: the task starts Loft again right away.
    n=$(lines "$log" 'loft: restarting')
    restart_ours "$(svc)"
    check "a restart stops Loft with the restart code" "$(grows "$log" 'loft: restarting' 20 "$n" && echo 1 || echo 0)" 1
    check "after a restart, Loft is back" "$(wait_for 60 1 && echo 1 || echo 0)" 1
    # A crash (killed): back after run-service.sh's 10 seconds.
    n=$(lines "$log" 'loft: exited with code')
    kill_ours "$(svc)"
    check "a crash stops Loft, not as a restart" "$(grows "$log" 'loft: exited with code' 20 "$n" && echo 1 || echo 0)" 1
    check "after a crash, Loft is back" "$(wait_for 60 1 && echo 1 || echo 0)" 1
    grep '^loft: ' "$log" 2>/dev/null | sed 's/^/    log | /'

    # A second checkout (a worktree, with this one's release build so it doesn't start from scratch) takes the task
    # over: this checkout's Loft stops and the other one's serves the port.
    B=$T/loft-b
    if git worktree add -q --detach "$B" HEAD && mkdir -p "$B/backend/target" && cp -r backend/target/release "$B/backend/target/"; then
      old=$(cat .loft/service.pid 2>/dev/null)
      printf '\n%s\ny\n' "$answer" | (cd "$B" && bash setup.sh) > "$T/switch.log" 2>&1
      check "setup.sh in a second checkout succeeds" "$?" 0
      check "it sees the task runs this one" "$(grep -c 'the logon task runs another copy of loft' "$T/switch.log")" 1
      check "and switches it" "$(grep -c '✓ installed (task "Loft"' "$T/switch.log")" 1
      xml=$(MSYS_NO_PATHCONV=1 schtasks /Query /XML /TN Loft 2>/dev/null | tr -d '\0\r' | sed 's/&quot;/"/g')
      check "the task runs the second checkout's run-service.sh" "$(echo "$xml" | grep -cF "\"$(cygpath -m "$B")/scripts/run-service.sh\"")" 1
      check "this checkout's run-service.sh stopped" "$([ -n "$old" ] && [ ! -e "/proc/$old" ] && echo stopped || echo running)" stopped
      wait_for 60 1
      pid=$(listeners | head -1)
      exe=$([ -n "$pid" ] && powershell -NoProfile -Command "(Get-Process -Id $pid).Path" 2>/dev/null | tr -d '\r')
      check "the second checkout's Loft serves port $PORT" "$([ -n "$exe" ] && [ "$(cygpath -u "$exe")" -ef "$B/backend/target/release/loft.exe" ] && echo second || echo "${exe:-nothing}")" second
      [ "$(grep -c '✓ installed (task "Loft"' "$T/switch.log")" = 1 ] || sed 's/^/    | /' "$T/switch.log" | tail -n 30
    else
      check "a second checkout" "couldn't make it" made
    fi
  fi
  remove_task
  remove_checkout
  win_path restore
  wait_for 20 0
fi

# start.sh builds the web app, runs the release build and serves Loft, and runs it again after a restart from the web
# app (on Windows cargo waits on loft rather than becoming it, so the restart code has to come back through cargo).
if [ "$rc" = 0 ]; then
  bash start.sh > "$T/start.log" 2>&1 &
  START_PID=$!
  # Waits up to $1 seconds for Loft to answer (1) or not (0), as $2 says, while start.sh runs.
  serves() {
    local _ up
    for _ in $(seq 1 "$1"); do
      curl -s -m 2 -o /dev/null "http://127.0.0.1:$PORT/api/info" && up=1 || up=0
      [ "$up" = "$2" ] && return 0
      kill -0 "$START_PID" 2>/dev/null || return 1
      sleep 1
    done
    return 1
  }
  up=$(serves 300 1 && echo 1 || echo 0)
  check "start.sh serves Loft on port $PORT" "$up" 1
  [ "$up" = 1 ] || sed 's/^/    | /' "$T/start.log" | tail -n 30
  if [ "$up" = 1 ]; then
    restart_ours "$START_PID"
    stopped=$(grows "$T/start.log" 'loft: restarting' 20 0 && echo 1 || echo 0)
    check "a restart stops start.sh's Loft with the restart code" "$stopped" 1
    check "and start.sh runs it again" "$(serves 120 1 && echo 1 || echo 0)" 1
    [ "$stopped" = 1 ] || sed 's/^/    | /' "$T/start.log" | tail -n 30
  fi
  stop_loft
fi
exit $fails
