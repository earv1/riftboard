# AGENTS.md — durable working rules for AI agents in this repo

- **riftboard is a thin layer on riftpipe**, meant to show off riftpipe's power (owner,
  2026-12-18). Don't add sync, membership, invite/event or timing logic here — that belongs in
  riftpipe (its `web/` crate or core); riftboard should call the API riftpipe exposes for it.
- **Cards live on the `riftpipe` board.** riftboard has no board of its own; use the `riftboard` CLI
  against the `riftpipe` board (`riftboard <command> riftpipe <id> …`) for anything that needs a card.
- **Never compile on the laptop.** Build and test through `deploy/hal-check.sh -- '<cmd>'`, which runs on
  hal (or nas-worker) in the riftpipe-dev container.
- **The gate is `deploy/hal-check.sh -- deploy/ci/gate.sh`.** It's the acceptance check for any change:
  three lanes, `web`, `bin`, `smoke` (deploy/README.md → The gate).
- **Shipping is `deploy/fastloop.sh`, from a clean trunk checkout** — it builds the gate's artifacts into
  an image and deploys it to the live board. Merged, gate-green work ships without asking the owner (standing
  rule, 2026-12-04/06): run it once your PR is merged, after `pgrep -fl fastloop` shows no other deploy, then
  live-check. Don't run it from a branch, a dirty tree, or for unmerged work.
- **Never write private hostnames.** The deploy scripts get the tailnet from `RIFTPIPE_TAILNET` in
  `~/.config/riftpipe/maintainer.env` (deploy/README.md); docs write it as `<tailnet>`.
- **riftpipe is a pinned dependency**, not a submodule or a registry package — see docs/riftpipe.md for
  which tag, what riftboard uses from it, and how to bump it.
- **License: AGPL-3.0-only** (LICENSE). The vendored `vendor/riftpipe/rows.ts` is MIT OR Apache-2.0,
  riftpipe's own license — don't relicense it when you touch it.
