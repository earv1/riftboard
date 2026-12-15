#!/usr/bin/env bash
# e2e-harness: a screenshot tool, not a test (run-suite.sh periodic skips it)
# Card pop-up shots + axe for the UX loops (shot-card-modal.mjs); OUT, THEME and SCENES pass through
set -uo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"; cd "$ROOT"
. "$ROOT/deploy/riftpipe-bin.sh"
PORT=8172
export CC_wasm32_unknown_unknown="${CC_wasm32_unknown_unknown:-$(brew --prefix llvm)/bin/clang}"
export AR_wasm32_unknown_unknown="${AR_wasm32_unknown_unknown:-$(brew --prefix llvm)/bin/llvm-ar}"
[ -n "${E2E_PREBUILT:-}" ] || ( cd wasm && wasm-pack build --target web --out-dir pkg ) >/tmp/rc-wasm.log 2>&1 || { echo "wasm build failed"; tail -8 /tmp/rc-wasm.log; exit 1; }
[ -n "${E2E_PREBUILT:-}" ] || ( cd . && deno task build ) >/tmp/rc-build.log 2>&1 || { echo "bundle build failed"; tail -10 /tmp/rc-build.log; exit 1; }
[ -n "${E2E_PREBUILT:-}" ] || . "$ROOT/e2e/ensure-deps.sh"
( cd . && deno run -A npm:vite preview --port $PORT --strictPort ) >/tmp/rc-preview.log 2>&1 &
PREVIEW=$!; trap 'kill $PREVIEW 2>/dev/null' EXIT
for _ in $(seq 1 50); do curl -fsS "http://127.0.0.1:$PORT/" >/dev/null 2>&1 && break; sleep 0.2; done
fail=0
( cd e2e && PORT=$PORT OUT=${OUT:-/tmp/riftpipe-ux/card-modal/baseline} node shot-card-modal.mjs ) || fail=1
echo "== exit: $fail =="; exit $fail
