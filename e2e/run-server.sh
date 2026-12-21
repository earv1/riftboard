#!/usr/bin/env bash
# Standalone hermetic browser E2E for Share -> Add server, epoch-keyed head status,
# offline-host join via ServerHint, and Remove server (epoch rotation + unenroll).
# Kept as a standalone periodic run-*.sh (not in e2e/smoke.txt) because it starts a
# dedicated local `riftpipe server` process and static `heads/` server outside the
# shared `vite preview` used by `e2e/run-suite.sh smoke`.
set -uo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"; cd "$ROOT"

RIFTPIPE_BIN="$("$ROOT/deploy/riftpipe.sh" bin)"
export RIFTPIPE_BIN

# Ensure hermetic local iroh + pkarr relays are running (zero external n0 traffic).
if [ -z "${RIFTPIPE_IROH_RELAY:-}" ]; then
  exec "$ROOT/deploy/ci/hermetic-net.sh" "$RIFTPIPE_BIN" bash "$0" "$@"
fi

if [ -z "${E2E_PREBUILT:-}" ]; then
  "$ROOT/deploy/riftpipe.sh" link-src >/tmp/rbs-link.log 2>&1 || { echo "riftpipe link-src failed"; tail -20 /tmp/rbs-link.log; exit 1; }
  if command -v brew >/dev/null 2>&1; then
    export CC_wasm32_unknown_unknown="${CC_wasm32_unknown_unknown:-$(brew --prefix llvm)/bin/clang}"
    export AR_wasm32_unknown_unknown="${AR_wasm32_unknown_unknown:-$(brew --prefix llvm)/bin/llvm-ar}"
  fi
  ( cd wasm && wasm-pack build --no-opt --target web --out-dir pkg ) >/tmp/rbs-wasm.log 2>&1 || { echo "wasm build failed"; tail -20 /tmp/rbs-wasm.log; exit 1; }
  "$ROOT/deploy/ci/wasm-opt-cached.sh" wasm/pkg/kanban_wasm_bg.wasm >/tmp/rbs-opt.log 2>&1 || { echo "wasm-opt failed"; tail -20 /tmp/rbs-opt.log; exit 1; }
  deno task build >/tmp/rbs-build.log 2>&1 || { echo "bundle build failed"; tail -20 /tmp/rbs-build.log; exit 1; }
  . "$ROOT/e2e/ensure-deps.sh"
fi

TMP="$(mktemp -d /tmp/riftboard-server-e2e.XXXXXX)"
DATA_DIR="$TMP/data"
mkdir -p "$DATA_DIR/heads"

free_port() {
  node -e 'const net = require("node:net"); const s = net.createServer(); s.listen(0, "127.0.0.1", () => { console.log(s.address().port); s.close(); });'
}

HEAD_PORT="$(free_port)"
SERVER_PORT="$(free_port)"
PREVIEW_PORT="${PORT:-$(free_port)}"
SERVER_STORAGE_KEY="$(node -e 'console.log(require("node:crypto").randomBytes(32).toString("hex"))')"
ADMIN_TOKEN="$(node -e 'console.log(require("node:crypto").randomBytes(32).toString("hex"))')"

# Static public-read server for $DATA_DIR/heads/<head_id> with wildcard CORS + no-store.
node -e '
const http = require("node:http");
const fs = require("node:fs");
const path = require("node:path");
const root = process.argv[1];
const port = Number(process.argv[2]);
const srv = http.createServer((req, res) => {
  res.setHeader("Access-Control-Allow-Origin", "*");
  res.setHeader("Access-Control-Allow-Methods", "GET, HEAD, OPTIONS");
  res.setHeader("Cache-Control", "no-store");
  if (req.method === "OPTIONS") { res.writeHead(204); res.end(); return; }
  const url = (req.url || "/").split("?")[0];
  if (url === "/healthz") { res.writeHead(200); res.end("ok\n"); return; }
  const m = /^\/heads\/([0-9a-f]{64})$/.exec(url);
  if (!m) { res.writeHead(404); res.end("not found"); return; }
  const file = path.join(root, "heads", m[1]);
  fs.readFile(file, (err, data) => {
    if (err) { res.writeHead(404); res.end("not found"); return; }
    res.setHeader("Content-Type", "application/octet-stream");
    res.writeHead(200);
    res.end(req.method === "HEAD" ? undefined : data);
  });
});
srv.listen(port, "127.0.0.1");
' "$DATA_DIR" "$HEAD_PORT" >"$TMP/heads.log" 2>&1 &
HEAD_PID=$!

DATA_DIR="$DATA_DIR" \
PORT="$SERVER_PORT" \
ALLOW_DEV_URLS=1 \
ALLOWED_RELAYS="$RIFTPIPE_IROH_RELAY" \
SERVER_STORAGE_KEY="$SERVER_STORAGE_KEY" \
ADMIN_TOKEN="$ADMIN_TOKEN" \
HEAD_BASE_URL="http://127.0.0.1:$HEAD_PORT/heads" \
WAKE_GRACE_SECS=2 \
WAKE_NO_PEER_SECS=10 \
COOLDOWN_MEMBER_SECS=1 \
COOLDOWN_RESTRICTED_SECS=1 \
"$RIFTPIPE_BIN" server >"$TMP/server.log" 2>&1 &
SERVER_PID=$!

( cd "$ROOT" && exec deno run -A npm:vite preview --port "$PREVIEW_PORT" --strictPort ) >"$TMP/preview.log" 2>&1 &
PREVIEW_PID=$!

cleanup() {
  kill "$PREVIEW_PID" "$SERVER_PID" "$HEAD_PID" 2>/dev/null || true
  wait "$PREVIEW_PID" "$SERVER_PID" "$HEAD_PID" 2>/dev/null || true
  rm -rf "$TMP"
}
trap cleanup EXIT

for _ in $(seq 1 60); do
  curl -fsS "http://127.0.0.1:$HEAD_PORT/healthz" >/dev/null 2>&1 \
    && curl -fsS "http://127.0.0.1:$SERVER_PORT/healthz" >/dev/null 2>&1 \
    && curl -fsS "http://127.0.0.1:$PREVIEW_PORT/" >/dev/null 2>&1 \
    && break
  sleep 0.2
done

if ! curl -fsS "http://127.0.0.1:$SERVER_PORT/healthz" >/dev/null 2>&1; then
  echo "riftpipe server failed to start:"
  cat "$TMP/server.log"
  exit 1
fi

fail=0
(
  cd "$ROOT/e2e" && \
  PORT="$PREVIEW_PORT" \
  SERVER_WAKE_URL="http://127.0.0.1:$SERVER_PORT/wake" \
  SERVER_ADMIN_TOKEN="$ADMIN_TOKEN" \
  HEAD_BASE_URL="http://127.0.0.1:$HEAD_PORT/heads" \
  timeout 180 node server.mjs
) || fail=1

if [ "$fail" != 0 ]; then
  echo "----- riftpipe server.log -----"
  tail -n 40 "$TMP/server.log"
fi
echo "== exit: $fail =="
exit "$fail"
