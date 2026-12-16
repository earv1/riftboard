#!/usr/bin/env bash
# deploy/ci/test-riftpipe-link-src.sh — checks that deploy/riftpipe.sh link-src builds the riftpipe it claims to
# (riftpipe tk_3b6274e9): a RIFTPIPE_SRC checkout whose version differs from wasm/Cargo.lock's pin still gets
# patched in, and a checkout cargo can't patch in fails instead of quietly building the pin. Works on a copy of
# deploy/riftpipe.sh and wasm/ in a temp dir, with the pinned tag's own source (from cargo's git checkout) as the
# riftpipe checkout. Needs cargo and deno; nothing is compiled. On hal:
#   deploy/hal-check.sh -- deploy/ci/test-riftpipe-link-src.sh
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
T="$(mktemp -d)"; trap 'rm -rf "$T"' EXIT
RB="$T/riftboard"; mkdir -p "$RB/deploy"
cp "$ROOT/deploy/riftpipe.sh" "$RB/deploy/"
mkdir -p "$RB/wasm"; cp -R "$ROOT/wasm/Cargo.toml" "$ROOT/wasm/Cargo.lock" "$ROOT/wasm/src" "$RB/wasm/"
LOCK="$RB/wasm/Cargo.lock"; cp "$LOCK" "$T/Cargo.lock.pinned"
PIN="$("$RB/deploy/riftpipe.sh" version)"
fail() { echo "FAIL: $*" >&2; exit 1; }
# link <name>: deploy/riftpipe.sh link-src in the copy, output to $T/<name>.log; returns its status.
link() { "$RB/deploy/riftpipe.sh" link-src >"$T/$1.log" 2>&1; }
# locked_web: wasm/Cargo.lock's riftpipe-web entry, "<version> <source>" (source empty for a path dependency).
locked_web() {
  tr -d '"' <"$LOCK" | awk '/^\[\[package\]\]/ { if (n == "riftpipe-web") print v, s; n = v = s = "" }
       /^name = / { n = $3 } /^version = / { v = $3 } /^source = / { s = $3 }
       END { if (n == "riftpipe-web") print v, s }'
}

# 1. No RIFTPIPE_SRC: the pinned tag, and link-src says so.
unset RIFTPIPE_SRC
link pinned || { cat "$T/pinned.log"; fail "link-src without RIFTPIPE_SRC failed"; }
grep -qF "builds riftpipe-web git+https://github.com/earv1/riftpipe?tag=$PIN#riftpipe-web@" "$T/pinned.log" \
  || { cat "$T/pinned.log"; fail "link-src without RIFTPIPE_SRC didn't report the pinned $PIN"; }
echo "ok   pinned: $(tail -n 1 "$T/pinned.log")"

# A riftpipe checkout one version ahead of the pin: the pinned tag's source with web/'s version bumped.
WEB_MANIFEST="$(cargo metadata --quiet --format-version 1 --manifest-path "$RB/wasm/Cargo.toml" \
  | deno eval 'const m = JSON.parse(await new Response(Deno.stdin.readable).text());
               console.log(m.packages.find((p) => p.name === "riftpipe-web").manifest_path)')"
SRC="$T/riftpipe"; cp -R "$(dirname "$(dirname "$WEB_MANIFEST")")" "$SRC"; rm -rf "$SRC/.git" "$SRC/target"
sed -i.bak '0,/^version = .*/s//version = "0.1.99"/' "$SRC/web/Cargo.toml"; rm -f "$SRC/web/Cargo.toml.bak"
grep -q '^version = "0.1.99"$' "$SRC/web/Cargo.toml" || fail "couldn't bump $SRC/web's version"
SRC="$(cd "$SRC" && pwd -P)"

# 2. The trap this guards against: the patch alone, on the pinned lock, isn't used, and cargo resolves the pin.
mkdir -p "$RB/wasm/.cargo"
printf '[patch."https://github.com/earv1/riftpipe"]\nriftpipe-web = { path = "%s/web" }\n' "$SRC" >"$RB/wasm/.cargo/config.toml"
# metadata: cargo resolves kanban-wasm's dependencies (what a build does first), stderr to $T/<name>.log.
# (Cargo reads wasm/.cargo/config.toml only when it runs in wasm/.)
metadata() { (cd "$RB/wasm" && cargo metadata --format-version 1 >/dev/null 2>"$T/$1.log"); }
metadata unpatched
(cd "$RB/wasm" && cargo pkgid riftpipe-web) >"$T/unpatched.id"
grep -q 'was not used in the crate graph' "$T/unpatched.log" \
  && grep -q "^git+https://github.com/earv1/riftpipe?tag=$PIN#" "$T/unpatched.id" \
  || { cat "$T/unpatched.id" "$T/unpatched.log"; fail "expected cargo to ignore a version-mismatched patch"; }
echo "ok   a bare patch to a 0.1.99 checkout is unused: cargo resolves $(cat "$T/unpatched.id")"
cp "$T/Cargo.lock.pinned" "$LOCK"; rm -rf "$RB/wasm/.cargo"

# 3. RIFTPIPE_SRC on that checkout: link-src re-locks riftpipe-web to it and reports it.
RIFTPIPE_SRC="$SRC" link ahead || { cat "$T/ahead.log"; fail "link-src with a 0.1.99 RIFTPIPE_SRC failed"; }
grep -qF "builds riftpipe-web path+file://$SRC/web#riftpipe-web@0.1.99" "$T/ahead.log" \
  || { cat "$T/ahead.log"; fail "link-src didn't report $SRC/web"; }
[ "$(locked_web)" = "0.1.99 " ] || fail "wasm/Cargo.lock's riftpipe-web is '$(locked_web)', not the 0.1.99 path dependency"
metadata ahead-metadata
if grep -q 'was not used' "$T/ahead-metadata.log"; then cat "$T/ahead-metadata.log"; fail "link-src left the patch unused"; fi
echo "ok   0.1.99 checkout: $(tail -n 1 "$T/ahead.log")"

# 4. A checkout cargo can't patch in (its web/ isn't riftpipe-web): link-src fails, it doesn't build the pin.
cp "$T/Cargo.lock.pinned" "$LOCK"
sed -i.bak 's/^name = "riftpipe-web"$/name = "not-riftpipe-web"/' "$SRC/web/Cargo.toml"; rm -f "$SRC/web/Cargo.toml.bak"
if RIFTPIPE_SRC="$SRC" link unpatchable; then cat "$T/unpatchable.log"; fail "link-src passed with a checkout it can't patch in"; fi
echo "ok   unpatchable checkout: link-src failed: $(tail -n 1 "$T/unpatchable.log")"

# 5. Back to no RIFTPIPE_SRC after a linked run (wasm/Cargo.lock still re-locked): the pin again, same lock as before.
sed -i.bak 's/^name = "not-riftpipe-web"$/name = "riftpipe-web"/' "$SRC/web/Cargo.toml"; rm -f "$SRC/web/Cargo.toml.bak"
RIFTPIPE_SRC="$SRC" link relink || { cat "$T/relink.log"; fail "link-src with the 0.1.99 RIFTPIPE_SRC failed"; }
link unlinked || { cat "$T/unlinked.log"; fail "link-src without RIFTPIPE_SRC after a linked run failed"; }
grep -qF "builds riftpipe-web git+https://github.com/earv1/riftpipe?tag=$PIN#" "$T/unlinked.log" \
  || { cat "$T/unlinked.log"; fail "link-src after a linked run didn't go back to $PIN"; }
[ ! -e "$RB/wasm/.cargo/config.toml" ] || fail "link-src without RIFTPIPE_SRC left wasm/.cargo/config.toml"
diff -u "$T/Cargo.lock.pinned" "$LOCK" || fail "wasm/Cargo.lock after unlinking isn't the pinned one (diff above)"
echo "ok   unlinked again, wasm/Cargo.lock back to the pinned one: $(tail -n 1 "$T/unlinked.log")"
echo "PASS deploy/ci/test-riftpipe-link-src.sh"
