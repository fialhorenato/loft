#!/usr/bin/env bash
# Run the Rust backend (:7420) and the Vite dev server (:7421) together.
set -euo pipefail
cd "$(dirname "$0")"
. scripts/frontend-pm.sh
. scripts/voice-feature.sh
[ -d frontend/node_modules ] || (cd frontend && fe_install)
trap 'kill 0' EXIT
(cd backend && cargo run $(voice_args)) &
(cd frontend && fe run dev) &
wait
