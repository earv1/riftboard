#!/usr/bin/env bash
# deploy/hal-check.sh [--] <command...> — run <command> for this checkout on hal (or nas-worker), in the
# riftpipe-dev container, through riftpipe's deploy/hal-check.sh: same build queue, caches and image
# (riftpipe docs/ci.md → hal-check). RIFTPIPE_DIR (~/.config/riftpipe/maintainer.env) is that riftpipe checkout.
# HAL_SLOT defaults to riftboard: riftboard's own source/target volumes, apart from riftpipe's checkouts.
# The wasm crate's target dir (wasm/target) lives in the slot's source volume and persists between runs.
#   deploy/hal-check.sh -- deploy/ci/gate.sh
#   deploy/hal-check.sh -- 'bash e2e/run-board-cli-mesh.sh'
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
. "$ROOT/deploy/maintainer-env.sh"
: "${RIFTPIPE_DIR:?is not set: add RIFTPIPE_DIR=<riftpipe checkout> to ~/.config/riftpipe/maintainer.env}"
[ "${1:-}" = "--" ] && shift
HAL_SLOT="${HAL_SLOT:-riftboard}" exec "$RIFTPIPE_DIR/deploy/hal-check.sh" "$ROOT" -- "$@"
