# shellcheck shell=bash
# Sourced by e2e/run-*.sh (guarded like their wasm/bundle build steps: `[ -n "${E2E_PREBUILT:-}" ] ||`) and
# by run-suite.sh's npm_deps, before anything uses e2e/node_modules: npm ci once (node_modules persists on
# hal; re-run only when package-lock.json changed since the last install), then make sure a chromium build
# matching the installed playwright is reachable. riftpipe-dev's Dockerfile bakes one into /ms-playwright
# read-only (chmod a+rX): `playwright install` writes there even when nothing is missing, so this only calls
# it when require("playwright-core").chromium.executablePath() doesn't already exist — and then into a
# private, writable path under node_modules if the baked location isn't writable. Doesn't change the caller's
# cwd (sourced, so a plain `cd` here would).
E2E="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ENSURE_DEPS_LOG=/tmp/e2e-ensure-deps.log
export npm_config_cache="${npm_config_cache:-$E2E/.npm-cache}"
{
  shasum -a 256 -c --status "$E2E/node_modules/.lock-sha256" 2>/dev/null \
    || ( cd "$E2E" && npm ci --no-audit --no-fund && shasum -a 256 package-lock.json >node_modules/.lock-sha256 )
} >"$ENSURE_DEPS_LOG" 2>&1 || { echo "e2e deps failed (npm ci): see $ENSURE_DEPS_LOG"; tail -8 "$ENSURE_DEPS_LOG"; exit 1; }
chromium="$(cd "$E2E" && node -e 'console.log(require("playwright-core").chromium.executablePath())' 2>/dev/null)"
if [ -z "$chromium" ] || [ ! -x "$chromium" ]; then
  if [ -n "${PLAYWRIGHT_BROWSERS_PATH:-}" ] && [ ! -w "$PLAYWRIGHT_BROWSERS_PATH" ]; then
    export PLAYWRIGHT_BROWSERS_PATH="$E2E/node_modules/.ms-playwright"
  fi
  ( cd "$E2E" && npx playwright install chromium ) >>"$ENSURE_DEPS_LOG" 2>&1 \
    || { echo "e2e deps failed (playwright install): see $ENSURE_DEPS_LOG"; tail -8 "$ENSURE_DEPS_LOG"; exit 1; }
fi
