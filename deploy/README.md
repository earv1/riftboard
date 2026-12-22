# deploy/

Maintainer-only tooling for the owner's own private home server (hal, nas-worker). Nothing here is
needed to build, test or use riftboard — see [CONTRIBUTING.md](../CONTRIBUTING.md).

Useful to anyone:
- `ci/hermetic-net.sh`: runs a command with a local iroh relay and a local pkarr relay, so tests never
  touch public relays.
- `ci/quarantine.sh`, `ci/quarantine.txt`: the e2e specs skipped as flaky.

Maintainer-only: `fastloop.sh`, `hal-check.sh`, `image-node.sh`, `maintainer-env.sh`, `riftboard-*`,
`riftboard.Dockerfile`, `riftpipe.sh`, `riftpipe-bin.sh`, `ci/gate.sh`, `ci/test-image-routing.sh`,
`ci/test-riftpipe-link-src.sh`, `ci/wasm-opt-cached.sh`.

## Private settings

The maintainer scripts never read hostnames from the repo. `maintainer-env.sh` loads
`~/.config/riftpipe/maintainer.env` (or the file named by `RIFTPIPE_MAINTAINER_ENV`) unless
`RIFTPIPE_TAILNET` and `RIFTPIPE_DIR` are already set:

    RIFTPIPE_TAILNET=<tailnet>        # the tailnet's DNS suffix, like example.ts.net
    RIFTPIPE_DIR=<riftpipe checkout>  # a riftpipe checkout: deploy/hal-check.sh runs its hal-check through it
    # RIFTPIPE_REGISTRY=<host>        # optional; default docker-registry.$RIFTPIPE_TAILNET

The docs write the suffix as `<tailnet>`.

## hal-check

`deploy/hal-check.sh [--] <command...>` runs `<command>` for this checkout on hal (or nas-worker), in
the riftpipe-dev container, through riftpipe's own `deploy/hal-check.sh`: same build queue, caches and
image as riftpipe itself. It never compiles anything on the laptop, which only sends a tar of the
checkout over Docker's remote context and waits. `HAL_SLOT` defaults to `riftboard`, so this repo's
checkouts get their own source/target volumes, apart from any riftpipe checkout.

## The gate

`deploy/ci/gate.sh` (through `deploy/hal-check.sh`) is three lanes, each logging to
`$GATE_LOGS/<lane>.log` (default `/tmp/gate`):
- `web` — `kanban-wasm` against the pinned riftpipe (`--no-opt` + cached `wasm-opt`) → vite bundle →
  deno tests + check.
- `bin` — the pinned riftpipe release binary (`deploy/riftpipe.sh bin`), checked to run.
- `smoke` — the smoke e2e specs (`e2e/run-suite.sh smoke`) against the `web` lane's bundle, under
  `deploy/ci/hermetic-net.sh` with that binary as the local relay.

`web` and `bin` run in parallel; `smoke` starts once both have passed. A spec that passes only on retry
is printed — quarantine it (`deploy/ci/quarantine.txt`).

## The fast loop

`deploy/fastloop.sh` is the one command that takes a committed change to the live riftboard:

```
deploy/fastloop.sh [<tag>] [--staging] [--no-deploy] [--no-image]
deploy/fastloop.sh --next-tag            # print the default tag and exit
```

Stages, in order, each printed with its own elapsed time:

1. **Clean-tree check.** A dirty working tree is refused (`ALLOW_DIRTY=1` builds anyway, tagged
   `<commit>-dirty`); a dirty build can never go live — only `--staging` or `--no-deploy` accept it.
2. **Gate** — `deploy/ci/gate.sh` through hal-check (normal tier: on nas-worker when its slot is free,
   else hal), under `HAL_SLOT=riftboard-fastloop` so it gets its own source and target volumes on each daemon and
   never queues behind another worktree's `hal-check` runs. A passing gate hands back the pinned
   riftpipe release binary and the bundle it just tested (`--artifacts`).
3. **Image** — `deploy/riftboard.Dockerfile` built `FROM` those artifacts (no second compile, no
   cache-mount staleness) and pushed as `riftboard:<tag>`. The default tag is the highest all-digit
   tag already in the registry, plus one; pushing over an existing tag needs `FORCE=1`.
4. **Deploy** — `deploy/riftboard-deploy.sh`: a homeserver image-bump PR, merged, a Flux reconcile, a
   rollout, and a wait until `/version.txt` on the running instance matches the commit. `--staging`
   points this at the throwaway `riftboard-staging` instance instead of the live board.

5. **Pages** (live deploys only, not `--staging`) — dispatches `.github/workflows/pages.yml` for the
   deployed commit (`gh workflow run pages.yml --ref main -f ref=<commit>`), so
   `https://earv1.github.io/riftboard/` serves what hal serves instead of the last `v*` tag. It doesn't wait
   for that run (`gh run list --workflow pages.yml`); a failed dispatch is printed with the command to rerun.

`--no-image` stops after the gate (and implies `--no-deploy`); `--no-deploy` stops after the image is
pushed. `deploy/riftboard-build.sh <tag>` is `fastloop.sh <tag> --no-deploy`.

**Budget:** ≤ 5 min warm, end to end, for a one-file change.

### Measured

- **Gate** (`deploy/hal-check.sh -- deploy/ci/gate.sh`, on a warm `riftboard` slot): web 108–201 s, bin
  0–3 s, smoke 60–64 s — 172–261 s total, depending on how much the `web` lane had to recompile.
- **`fastloop.sh --no-image`** (gate only, on the `fastloop` slot): 270 s total on a cold slot.

## Rollback

`deploy/riftboard-deploy.sh [--staging] <previous tag> <its commit>` puts an earlier image back live —
the same deploy stage `fastloop.sh` runs, pointed at a tag already in the registry.

## The image

`deploy/riftboard.Dockerfile` never compiles anything: it's built `FROM` the artifacts a passing gate
handed back (`riftboard-sync`, `riftpipe`, `riftboard-layout.sh`, the `web` bundle), so the image holds exactly what the
gate tested. `/version.txt` in the image is the riftboard commit it was built from (`curl
https://riftboard.<tailnet>/version.txt`), not a riftpipe commit.
