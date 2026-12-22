#!/usr/bin/env bash
# deploy/ci/gate.sh [--artifacts] — riftboard's gate (deploy/README.md). Runs in the riftpipe-dev container from the
# checkout root:  deploy/hal-check.sh -- deploy/ci/gate.sh
# Four lanes, each logging to $GATE_LOGS/<lane>.log (default /tmp/gate), timings in $GATE_LOGS/timeline:
#   web    kanban-wasm against the pinned riftpipe (--no-opt + cached wasm-opt) → vite bundle → deno tests + check
#   bin    the pinned riftpipe release binary (deploy/riftpipe.sh bin), checked to run
#   tui    Rust workspace tests (riftboard-core + riftboard-boards + riftboard-tui + riftboard-sync), wasm32 check on riftboard-core, clippy -D warnings
#   smoke  the smoke e2e specs (e2e/run-suite.sh smoke) against the web lane's bundle, under deploy/ci/hermetic-net.sh
#          with that binary as the local relay
# web, bin, and tui run in parallel; smoke starts once web and bin passed. SMOKE_JOBS (run-suite.sh, default 6) sets spec
# parallelism. A spec that passes only on retry is printed: quarantine it (deploy/ci/quarantine.txt).
# --artifacts: after a pass, a tar on stdout for deploy/riftboard.Dockerfile: riftboard-sync (the native board sync daemon/CLI),
# riftpipe (the pinned release binary the smoke specs used), riftboard-layout.sh, web/ (the bundle they tested). Exit 0 = every lane passed.
set -uo pipefail
cd "$(dirname "$0")/../.."
ARTIFACTS=0; [ "${1:-}" = "--artifacts" ] && ARTIFACTS=1
exec 3>&1 1>&2
LOGS="${GATE_LOGS:-/tmp/gate}"; rm -rf "$LOGS"; mkdir -p "$LOGS"
find . -name '._*' -not -path './target/*' -delete 2>/dev/null

lane_web() {
  deploy/riftpipe.sh link-src
  ( cd wasm && wasm-pack build --no-opt --target web --out-dir pkg )
  deploy/ci/wasm-opt-cached.sh wasm/pkg/kanban_wasm_bg.wasm
  deno install -q
  deno task build
  deno test -q src/
  deno test -q --allow-read --allow-write --allow-env cli/
  deno check src/index.tsx cli/riftboard.ts
}
lane_bin() {
  deploy/riftpipe.sh bin >"$LOGS/riftpipe-bin"
  "$(cat "$LOGS/riftpipe-bin")" device-id /tmp/gate-device-id >/dev/null
  rm -rf /tmp/gate-device-id
}
lane_tui() {
  cargo test --workspace --locked
  cargo check --target wasm32-unknown-unknown -p riftboard-core --locked
  cargo clippy --workspace --all-targets --locked -- -D warnings
  if [ "$ARTIFACTS" = 1 ]; then
    cargo build --release -p riftboard-sync --bin riftboard-sync --locked
  fi
}
lane_smoke() {
  RIFTPIPE_BIN="$(cat "$LOGS/riftpipe-bin")"; export RIFTPIPE_BIN
  deploy/ci/hermetic-net.sh "$RIFTPIPE_BIN" e2e/run-suite.sh smoke "$LOGS/smoke"
}
T0=$SECONDS
export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-2}"
mark() { echo "$1 $((SECONDS - T0))" >>"$LOGS/timeline"; }
# first_try_report <smoke out dir> <spec>: why a flaky spec's first try failed: its exit code and seconds, and the
# first lines of its first-try log that aren't a passed step (✓).
first_try_report() {
  local rc secs
  read -r rc secs <"$1/$2.first"
  echo "[gate]   first try: exit $rc after ${secs}s$([ "$rc" = 124 ] && echo ' (killed by the spec timeout in run-suite.sh)')"
  grep -v -e '^✓' -e '^[[:space:]]*$' "$1/$2.log" | head -n 6 | sed 's/^/[gate]   | /'
}
# run_lane <name>: lane_<name> under set -e, output to its log; records "<rc> <seconds>".
run_lane() {
  local name=$1 t0=$SECONDS rc
  echo "[gate] $name: started"
  mark "$name-start"
  ( set -e; "lane_$name" ) >"$LOGS/$name.log" 2>&1; rc=$?
  echo "$rc $((SECONDS - t0))" >"$LOGS/$name.status"
  mark "$name-end"
  echo "[gate] $name: $([ "$rc" = 0 ] && echo ok || echo FAILED) in $((SECONDS - t0))s"
}
run_lane web & WEB_PID=$!
run_lane bin & BIN_PID=$!
run_lane tui & TUI_PID=$!
wait "$WEB_PID" "$BIN_PID" "$TUI_PID"
rc=1; [ -f "$LOGS/web.status" ] && read -r rc _ <"$LOGS/web.status"
brc=1; [ -f "$LOGS/bin.status" ] && read -r brc _ <"$LOGS/bin.status"
if [ "$rc" = 0 ] && [ "$brc" = 0 ]; then run_lane smoke
else echo "skip 0" >"$LOGS/smoke.status"; echo "[gate] smoke: skipped (web or bin failed)"; fi

FAIL=0
for name in web bin tui smoke; do
  rc=1; secs='?'; [ -f "$LOGS/$name.status" ] && read -r rc secs <"$LOGS/$name.status"
  if [ "$rc" = skip ]; then printf '[gate] %-8s skipped (web or bin failed)\n' "$name"; continue; fi
  printf '[gate] %-8s %-6s %ss\n' "$name" "$([ "$rc" = 0 ] && echo ok || echo FAILED)" "$secs"
  if [ "$rc" != 0 ]; then FAIL=1; echo "----- $name.log (last 60 lines) -----"; tail -n 60 "$LOGS/$name.log"; fi
done
if [ -f "$LOGS/smoke/results.tsv" ]; then
  while IFS=$'\t' read -r spec result _; do
    [ "$result" = flaky ] || continue
    echo "[gate] e2e passed only on retry, quarantine it (deploy/ci/quarantine.txt): $spec"
    first_try_report "$LOGS/smoke" "$spec"
  done <"$LOGS/smoke/results.tsv"
fi
echo "[gate] $([ "$FAIL" = 0 ] && echo PASSED || echo FAILED) in $((SECONDS - T0))s"
[ "$FAIL" = 0 ] || exit 1

if [ "$ARTIFACTS" = 1 ]; then
  A=/tmp/gate-artifacts; rm -rf "$A"; mkdir -p "$A"
  cp "$(cat "$LOGS/riftpipe-bin")" "$A/riftpipe"
  cp target/release/riftboard-sync "$A/riftboard-sync"
  cp deploy/riftboard-layout.sh "$A/riftboard-layout.sh"
  cp -R dist "$A/web"
  tar -C "$A" -c . >&3
fi
