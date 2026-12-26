#!/usr/bin/env bash
# Decisions e2e: dedicated Decisions view, Needs Decision auto-move & badge, card detail cross-links, answering & auto-return (decisions.mjs)
set -uo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"; cd "$ROOT"
. "$ROOT/deploy/riftpipe-bin.sh"
PORT=8182
export CC_wasm32_unknown_unknown="${CC_wasm32_unknown_unknown:-$(brew --prefix llvm)/bin/clang}"
export AR_wasm32_unknown_unknown="${AR_wasm32_unknown_unknown:-$(brew --prefix llvm)/bin/llvm-ar}"
[ -n "${E2E_PREBUILT:-}" ] || ( cd wasm && wasm-pack build --target web --out-dir pkg ) >/tmp/dc-wasm.log 2>&1 || { echo "wasm build failed"; tail -8 /tmp/dc-wasm.log; exit 1; }
[ -n "${E2E_PREBUILT:-}" ] || ( cd . && deno task build ) >/tmp/dc-build.log 2>&1 || { echo "bundle build failed"; tail -10 /tmp/dc-build.log; exit 1; }
[ -n "${E2E_PREBUILT:-}" ] || . "$ROOT/e2e/ensure-deps.sh"
( cd . && deno run -A npm:vite preview --port $PORT --strictPort ) >/tmp/dc-preview.log 2>&1 &
PREVIEW=$!; trap 'kill $PREVIEW 2>/dev/null' EXIT
for _ in $(seq 1 50); do curl -fsS "http://127.0.0.1:$PORT/" >/dev/null 2>&1 && break; sleep 0.2; done
fail=0
( cd e2e && PORT=$PORT node decisions.mjs ) || fail=1
echo "== exit: $fail =="; exit $fail
