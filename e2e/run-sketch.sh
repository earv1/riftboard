#!/usr/bin/env bash
# Two browsers sketch on one card over the real iroh mesh (no signaling server):
# a live in-progress stroke, concurrent strokes, erase, undo and PNG export.
# See sketch-two-browser.mjs. SHOTS=<dir> saves screenshots.
set -uo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
. "$ROOT/deploy/riftpipe-bin.sh"
cd "$ROOT"
PORT="${PORT:-8162}"
# iroh/ring need a wasm-capable clang (Apple clang has no wasm backend).
export CC_wasm32_unknown_unknown="${CC_wasm32_unknown_unknown:-$(brew --prefix llvm)/bin/clang}"
export AR_wasm32_unknown_unknown="${AR_wasm32_unknown_unknown:-$(brew --prefix llvm)/bin/llvm-ar}"

echo "== build wasm + kanban bundle =="
[ -n "${E2E_PREBUILT:-}" ] || ( cd wasm && wasm-pack build --target web --out-dir pkg ) >/tmp/sketch-wasm.log 2>&1 || { echo "wasm build failed"; tail -8 /tmp/sketch-wasm.log; exit 1; }
[ -n "${E2E_PREBUILT:-}" ] || ( cd . && deno task build ) >/tmp/sketch-build.log 2>&1 || { echo "bundle build failed"; tail -10 /tmp/sketch-build.log; exit 1; }
[ -n "${E2E_PREBUILT:-}" ] || . "$ROOT/e2e/ensure-deps.sh"

echo "== serve dist on $PORT =="
# Another checkout's preview on this port would silently serve ITS bundle.
if curl -fsS "http://127.0.0.1:$PORT/" >/dev/null 2>&1; then echo "port $PORT is already serving — rerun with PORT=<free port>"; exit 1; fi
( cd . && deno run -A npm:vite preview --port $PORT --strictPort ) >/tmp/sketch-preview.log 2>&1 &
PREVIEW=$!
trap 'kill $PREVIEW 2>/dev/null' EXIT
for _ in $(seq 1 50); do curl -fsS "http://127.0.0.1:$PORT/" >/dev/null 2>&1 && break; sleep 0.2; done

echo "== two browsers sketch on one card =="
( cd e2e && PORT=$PORT SHOTS="${SHOTS:-}" node sketch-two-browser.mjs )
RESULT=$?
echo "== exit: $RESULT =="
exit $RESULT
