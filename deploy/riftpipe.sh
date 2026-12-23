#!/usr/bin/env bash
# deploy/riftpipe.sh version|bin|link-src — the riftpipe this checkout builds and tests against (docs/riftpipe.md).
#   version   the pinned tag, read from wasm/Cargo.toml's riftpipe-web dependency (e.g. v0.1.0)
#   bin       prints the path of a generic riftpipe CLI binary (for e2e tests): $RIFTPIPE_BIN if set; else, with
#             RIFTPIPE_CLI_SRC=<riftpipe-cli checkout>, that checkout's target/debug/riftpipe (cargo-built first);
#             else, with RIFTPIPE_SRC=<riftpipe checkout> containing cli/Cargo.toml, its debug build; else the pinned
#             earv1/riftpipe-cli release for this machine (override tag with RIFTPIPE_CLI_VERSION), downloaded once
#             into target/riftpipe-cli/<tag>/ and checked against its .sha256
#   link-src  with RIFTPIPE_SRC set: writes wasm/.cargo/config.toml, which patches the git dependency to
#             $RIFTPIPE_SRC/web (riftpipe's periodic run tests its trunk this way), and re-locks riftpipe-web in
#             wasm/Cargo.lock when the checkout's version differs from the pin's; without it: removes that file.
#             Either way it then resolves the riftpipe-web cargo will build (pkgid below), prints it, and fails
#             unless it is $RIFTPIPE_SRC/web, or the pinned tag.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
REPO=https://github.com/earv1/riftpipe
CLI_REPO=https://github.com/earv1/riftpipe-cli
version() { sed -n 's/^riftpipe-web = .*tag = "\([^"]*\)".*/\1/p' "$ROOT/wasm/Cargo.toml"; }
# pkgid: the riftpipe-web package cargo resolves for kanban-wasm, like
# git+https://github.com/earv1/riftpipe?tag=v0.1.7#riftpipe-web@0.1.7 or path+file:///…/web#riftpipe-web@0.1.8.
# `cargo metadata` resolves the dependencies as a build does (and updates wasm/Cargo.lock); `cargo pkgid` reads the
# lock. Both run in wasm/, like the wasm-pack build: cargo reads .cargo/config.toml (the patch) from the directory
# it runs in, not from --manifest-path's.
pkgid() { (cd "$ROOT/wasm" && cargo metadata --quiet --format-version 1 >/dev/null && cargo pkgid --quiet riftpipe-web); }
# fetch <tag> <asset> <dir>: downloads a release asset into <dir>. A 404 names the likely cause: the tag's release isn't
# published yet (its Release workflow is still running or failed, or someone left it a draft: drafts serve nothing).
fetch() {
  local url="$CLI_REPO/releases/download/$1/$2" code
  code="$(curl -sSL -o "$3/$2" -w '%{http_code}' "$url")" || { echo "riftpipe.sh: downloading $url failed" >&2; exit 1; }
  case "$code" in
    200) ;;
    404) rm -f "$3/$2"
         echo "riftpipe.sh: $url is 404: riftpipe-cli $1 has no published release with $2. Its Release workflow may" \
           "still be running or have failed, or the release is still a draft: gh release view $1 -R ${CLI_REPO#https://github.com/}" >&2
         exit 1 ;;
    *) rm -f "$3/$2"; echo "riftpipe.sh: downloading $url: HTTP $code" >&2; exit 1 ;;
  esac
}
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
    if [ -n "${RIFTPIPE_CLI_SRC:-}" ]; then
      ( cd "$RIFTPIPE_CLI_SRC" && cargo build --quiet --bin riftpipe ) >&2
      echo "$(cd "$RIFTPIPE_CLI_SRC" && pwd)/target/debug/riftpipe"; exit 0
    fi
    if [ -n "${RIFTPIPE_SRC:-}" ] && [ -f "$RIFTPIPE_SRC/cli/Cargo.toml" ]; then
      ( cd "$RIFTPIPE_SRC" && cargo build --quiet --bin riftpipe ) >&2
      echo "$(cd "$RIFTPIPE_SRC" && pwd)/target/debug/riftpipe"; exit 0
    fi
    v="${RIFTPIPE_CLI_VERSION:-$(version)}"; t="$(triple)"; d="$ROOT/target/riftpipe-cli/$v"; name="riftpipe-$t"
    if [ ! -x "$d/$name/riftpipe" ]; then
      mkdir -p "$d"
      fetch "$v" "$name.tar.gz" "$d"; fetch "$v" "$name.tar.gz.sha256" "$d"
      want="$(cut -d' ' -f1 "$d/$name.tar.gz.sha256")"
      got="$( { sha256sum "$d/$name.tar.gz" 2>/dev/null || shasum -a 256 "$d/$name.tar.gz"; } | cut -d' ' -f1)"
      [ "$want" = "$got" ] || { rm -f "$d/$name.tar.gz"; echo "riftpipe.sh: $name.tar.gz checksum mismatch" >&2; exit 1; }
      tar -xzf "$d/$name.tar.gz" -C "$d"
    fi
    echo "$d/$name/riftpipe" ;;
  link-src)
    if [ -n "${RIFTPIPE_SRC:-}" ]; then
      src="$(cd "$RIFTPIPE_SRC" && pwd -P)"; want="path+file://$src/web#"
      mkdir -p "$ROOT/wasm/.cargo"
      printf '[patch."%s"]\nriftpipe-web = { path = "%s/web" }\n' "$REPO" "$src" >"$ROOT/wasm/.cargo/config.toml"
      # Cargo applies the patch only when $src/web's version is the one wasm/Cargo.lock holds. Otherwise it warns
      # "Patch `riftpipe-web …` was not used in the crate graph" and builds the pinned tag: re-lock riftpipe-web so
      # the patch takes (this rewrites wasm/Cargo.lock; link-src without RIFTPIPE_SRC puts the pinned entry back).
      case "$(pkgid 2>/dev/null)" in
        "$want"*) ;;
        *) (cd "$ROOT/wasm" && cargo update --quiet -p riftpipe-web) >&2 ;;
      esac
    else
      rm -f "$ROOT/wasm/.cargo/config.toml"; want="git+$REPO?tag=$(version)#"
    fi
    got="$(pkgid)"
    case "$got" in
      "$want"*) echo "riftpipe.sh: kanban-wasm builds riftpipe-web $got" >&2 ;;
      *) echo "riftpipe.sh: kanban-wasm would build riftpipe-web $got, not $want…: refusing" >&2; exit 1 ;;
    esac ;;
  *) echo "usage: deploy/riftpipe.sh version|bin|link-src" >&2; exit 2 ;;
esac
