# shellcheck shell=bash
# Sourced by e2e/run-*.sh after they set ROOT: exports RIFTPIPE_BIN, the riftpipe binary the specs run
# (deploy/riftpipe.sh bin: $RIFTPIPE_BIN, else $RIFTPIPE_CLI_SRC's debug build, else the pinned earv1/riftpipe-cli release).
RIFTPIPE_BIN="$("$ROOT/deploy/riftpipe.sh" bin)" || { echo "no riftpipe binary (deploy/riftpipe.sh bin)"; exit 1; }
export RIFTPIPE_BIN
