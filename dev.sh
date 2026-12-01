#!/usr/bin/env bash
# Run the Rust backend (:7420) and the Vite dev server (:7421) together.
set -euo pipefail
cd "$(dirname "$0")"
. scripts/frontend-pm.sh
[ -d frontend/node_modules ] || (cd frontend && fe_install)
# Ctrl-C, SIGTERM or SIGHUP end this script, and its end stops everything it started (its whole process group).
trap 'trap "" HUP INT TERM; kill 0' EXIT
trap 'exit 129' HUP
trap 'exit 130' INT
trap 'exit 143' TERM
bash scripts/run-backend.sh &
(cd frontend && fe run dev) &
wait
