# riftboard and riftpipe

riftboard is a kanban board built on top of [riftpipe](https://github.com/earv1/riftpipe), the
peer-to-peer, end-to-end encrypted sync engine. riftpipe is a pinned dependency, not a submodule or a
registry package: riftboard vendors the pieces it needs and tracks one tagged riftpipe release at a time.

## 1. Which riftpipe

The tag in [`wasm/Cargo.toml`](../wasm/Cargo.toml) (`deploy/riftpipe.sh version`) decides which riftpipe:
the `kanban-wasm` crate's `riftpipe-web` dependency, the vendored
[`vendor/riftpipe/rows.ts`](../vendor/riftpipe/rows.ts), and the generic `riftpipe` CLI binary the gate
and e2e specs use (`deploy/riftpipe.sh bin`, downloaded from [earv1/riftpipe-cli](https://github.com/earv1/riftpipe-cli))
are all pinned to the same tag (override CLI tag with `RIFTPIPE_CLI_VERSION`).

## 2. What riftboard uses

- `riftpipe-web`'s `#[wasm_bindgen]` exports — the file API, sync/transport, auth — surfaced through
  [`wasm/src/lib.rs`](../wasm/src/lib.rs); and `rows.ts`.
- The native board sync daemon & admin CLI (`riftboard-sync`, built in this workspace from
  `crates/riftboard-sync` on top of the `riftpipe` library): `riftboard-sync boards join|run|host|list`,
  `requests`, `approve`, `members`, `access`, `device-id`; in e2e tests `riftpipe` also provides
  `pkarr-relay`, `signal`, `webrtc-echo`.
- The env riftpipe reads: `RIFTPIPE_CONFIG_DIR`, `RIFTPIPE_BOARDS_DIR`, `RIFTPIPE_KEYSTORE`.

## 3. Compatibility

Browser and native peers must run the same riftpipe protocol version to sync with each other. Bump the
tag in riftboard whenever riftpipe changes its wire format (`PROTOCOL_VERSION`), not on every riftpipe
release.

## 4. Bumping riftpipe

1. Change the tag in `wasm/Cargo.toml`.
2. `cargo metadata --format-version 1 --manifest-path wasm/Cargo.toml >/dev/null` (confirms the
   dependency resolves at the new tag).
3. Re-copy `vendor/riftpipe/rows.ts` from the new tag.
4. `deploy/hal-check.sh -- deploy/ci/gate.sh` — the gate is the acceptance check for a riftpipe bump.

## 5. Against a riftpipe trunk checkout

`RIFTPIPE_SRC=<riftpipe checkout>` makes `deploy/riftpipe.sh link-src` patch the wasm build to that
checkout's `web/` instead of the pinned release — riftpipe's own periodic run against this repo uses this
to catch a breaking change before it reaches a tag. Set `RIFTPIPE_CLI_SRC=<riftpipe-cli checkout>` to also
build the e2e `riftpipe` binary from a local `earv1/riftpipe-cli` checkout.

Cargo uses that patch only when the checkout's `riftpipe-web` version is the one `wasm/Cargo.lock` holds; otherwise
it warns "Patch … was not used in the crate graph" and builds the pinned tag. So when the versions differ (riftpipe's
trunk right after a version bump), `link-src` re-locks `riftpipe-web` to the checkout, which rewrites
`wasm/Cargo.lock` (`link-src` without `RIFTPIPE_SRC` puts the pinned entry back). Either way, linked or not, it then
resolves the dependencies in `wasm/` as the build will (`cargo metadata`, then `cargo pkgid riftpipe-web`), prints the
`riftpipe-web` it got (`riftpipe.sh: kanban-wasm builds riftpipe-web …`), and fails unless that is the checkout's
`web/` (or, without `RIFTPIPE_SRC`, the pinned tag). The gate's `web` lane and `e2e/run-suite.sh periodic` run it
before every wasm build. `deploy/ci/test-riftpipe-link-src.sh` tests it with a checkout one version ahead of the pin.

The pinned tag's e2e `riftpipe` binary comes from `earv1/riftpipe-cli`'s GitHub release. Its release workflow
publishes the release once both Linux archives are attached (and attaches macOS archives after); until then
(or if it was left a draft) `bin` fails with a 404 that names the tag.
