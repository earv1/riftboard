# shellcheck shell=bash
# Sourced by e2e/run-*.sh after they set ROOT: exports RIFTPIPE_BIN, the riftpipe binary the specs run
# (deploy/riftpipe.sh bin: $RIFTPIPE_BIN, else $RIFTPIPE_SRC's debug build, else the pinned release).
RIFTPIPE_BIN="$("$ROOT/deploy/riftpipe.sh" bin)" || { echo "no riftpipe binary (deploy/riftpipe.sh bin)"; exit 1; }
export RIFTPIPE_BIN
