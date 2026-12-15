#!/usr/bin/env bash
# Picked up by run-suite.sh periodic. The offline-host case needs a reliable
# board-record relay so the second joiner can discover the first.
set -euo pipefail
cd "$(dirname "$0")/.."
runner=(bash e2e/run-iroh-mesh-n.sh --two-joiners)
if [[ -n "${RIFTPIPE_IROH_RELAY:-}" && -n "${RIFTPIPE_IROH_PKARR:-}" ]]; then
  exec "${runner[@]}"
fi
exec deploy/ci/hermetic-net.sh "$RIFTPIPE_BIN" "${runner[@]}"
