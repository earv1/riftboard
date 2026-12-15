#!/usr/bin/env bash
# Card links e2e: a link finds its board by fingerprint (fp=), whatever slug each device gave it (link-fingerprint.mjs)
set -uo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"; cd "$ROOT"
. "$ROOT/deploy/riftpipe-bin.sh"
PORT=8191
export CC_wasm32_unknown_unknown="${CC_wasm32_unknown_unknown:-$(brew --prefix llvm)/bin/clang}"
export AR_wasm32_unknown_unknown="${AR_wasm32_unknown_unknown:-$(brew --prefix llvm)/bin/llvm-ar}"
[ -n "${E2E_PREBUILT:-}" ] || ( cd wasm && wasm-pack build --target web --out-dir pkg ) >/tmp/lf-wasm.log 2>&1 || { echo "wasm build failed"; tail -8 /tmp/lf-wasm.log; exit 1; }
[ -n "${E2E_PREBUILT:-}" ] || ( cd . && deno task build ) >/tmp/lf-build.log 2>&1 || { echo "bundle build failed"; tail -10 /tmp/lf-build.log; exit 1; }
[ -n "${E2E_PREBUILT:-}" ] || . "$ROOT/e2e/ensure-deps.sh"
( cd . && deno run -A npm:vite preview --port $PORT --strictPort ) >/tmp/lf-preview.log 2>&1 &
PREVIEW=$!; trap 'kill $PREVIEW 2>/dev/null' EXIT
for _ in $(seq 1 50); do curl -fsS "http://127.0.0.1:$PORT/" >/dev/null 2>&1 && break; sleep 0.2; done
fail=0
( cd e2e && PORT=$PORT node link-fingerprint.mjs ) || fail=1
echo "== exit: $fail =="; exit $fail
