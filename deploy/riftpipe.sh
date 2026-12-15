#!/usr/bin/env bash
# deploy/riftpipe.sh version|bin|link-src — the riftpipe this checkout builds and tests against (docs/riftpipe.md).
#   version   the pinned tag, read from wasm/Cargo.toml's riftpipe-web dependency (e.g. v0.1.0)
#   bin       prints the path of a riftpipe binary: $RIFTPIPE_BIN if set; else, with RIFTPIPE_SRC=<riftpipe checkout>,
#             that checkout's target/debug/riftpipe (cargo-built first); else the pinned release for this machine,
#             downloaded once into target/riftpipe/<tag>/ and checked against its .sha256
#   link-src  with RIFTPIPE_SRC set: writes wasm/.cargo/config.toml, which patches the git dependency to
#             $RIFTPIPE_SRC/web (riftpipe's periodic run tests its trunk this way); without it: removes that file
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
REPO=https://github.com/earv1/riftpipe
version() { sed -n 's/^riftpipe-web = .*tag = "\([^"]*\)".*/\1/p' "$ROOT/wasm/Cargo.toml"; }
triple() {
  case "$(uname -s)-$(uname -m)" in
    Linux-x86_64) echo x86_64-unknown-linux-gnu ;;
    Linux-aarch64|Linux-arm64) echo aarch64-unknown-linux-gnu ;;
    Darwin-arm64) echo aarch64-apple-darwin ;;
    Darwin-x86_64) echo x86_64-apple-darwin ;;
    *) echo "riftpipe.sh: no riftpipe release for $(uname -s)-$(uname -m): set RIFTPIPE_BIN" >&2; exit 1 ;;
  esac
}
case "${1:-}" in
  version) version ;;
  bin)
    if [ -n "${RIFTPIPE_BIN:-}" ]; then echo "$RIFTPIPE_BIN"; exit 0; fi
    if [ -n "${RIFTPIPE_SRC:-}" ]; then
      ( cd "$RIFTPIPE_SRC" && cargo build --quiet --bin riftpipe ) >&2
      echo "$(cd "$RIFTPIPE_SRC" && pwd)/target/debug/riftpipe"; exit 0
    fi
    v="$(version)"; t="$(triple)"; d="$ROOT/target/riftpipe/$v"; name="riftpipe-$t"
    if [ ! -x "$d/$name/riftpipe" ]; then
      mkdir -p "$d"
      curl -fsSL -o "$d/$name.tar.gz" "$REPO/releases/download/$v/$name.tar.gz"
      curl -fsSL -o "$d/$name.tar.gz.sha256" "$REPO/releases/download/$v/$name.tar.gz.sha256"
      want="$(cut -d' ' -f1 "$d/$name.tar.gz.sha256")"
      got="$( { sha256sum "$d/$name.tar.gz" 2>/dev/null || shasum -a 256 "$d/$name.tar.gz"; } | cut -d' ' -f1)"
      [ "$want" = "$got" ] || { rm -f "$d/$name.tar.gz"; echo "riftpipe.sh: $name.tar.gz checksum mismatch" >&2; exit 1; }
      tar -xzf "$d/$name.tar.gz" -C "$d"
    fi
    echo "$d/$name/riftpipe" ;;
  link-src)
    if [ -n "${RIFTPIPE_SRC:-}" ]; then
      mkdir -p "$ROOT/wasm/.cargo"
      printf '[patch."%s"]\nriftpipe-web = { path = "%s/web" }\n' "$REPO" "$(cd "$RIFTPIPE_SRC" && pwd)" >"$ROOT/wasm/.cargo/config.toml"
    else
      rm -f "$ROOT/wasm/.cargo/config.toml"
    fi ;;
  *) echo "usage: deploy/riftpipe.sh version|bin|link-src" >&2; exit 2 ;;
esac
