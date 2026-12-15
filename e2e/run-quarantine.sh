#!/usr/bin/env bash
# Quarantine e2e: the "Recovered files" panel lists the .legacy-root/
# quarantine and restores files into the current board (quarantine.mjs).
set -uo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"; cd "$ROOT"
. "$ROOT/deploy/riftpipe-bin.sh"
PORT=8160
export CC_wasm32_unknown_unknown="${CC_wasm32_unknown_unknown:-$(brew --prefix llvm)/bin/clang}"
export AR_wasm32_unknown_unknown="${AR_wasm32_unknown_unknown:-$(brew --prefix llvm)/bin/llvm-ar}"
[ -n "${E2E_PREBUILT:-}" ] || ( cd wasm && wasm-pack build --target web --out-dir pkg ) >/tmp/rq-wasm.log 2>&1 || { echo "wasm build failed"; tail -8 /tmp/rq-wasm.log; exit 1; }
[ -n "${E2E_PREBUILT:-}" ] || ( cd . && deno task build ) >/tmp/rq-build.log 2>&1 || { echo "bundle build failed"; tail -10 /tmp/rq-build.log; exit 1; }
[ -n "${E2E_PREBUILT:-}" ] || . "$ROOT/e2e/ensure-deps.sh"
( cd . && deno run -A npm:vite preview --port $PORT --strictPort ) >/tmp/rq-preview.log 2>&1 &
PREVIEW=$!; trap 'kill $PREVIEW 2>/dev/null' EXIT
for _ in $(seq 1 50); do curl -fsS "http://127.0.0.1:$PORT/" >/dev/null 2>&1 && break; sleep 0.2; done
fail=0
( cd e2e && PORT=$PORT node quarantine.mjs ) || fail=1
echo "== exit: $fail =="; exit $fail
