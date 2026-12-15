# Changelog

All notable changes to riftboard are recorded here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## [Unreleased]

### Fixed
- Asking for access ("Ask to edit") works when the owner
  isn't looking at the board at that moment: the request reaches the owner when it opens or reloads the board, and
  a joiner that reloads keeps waiting with the same safety code (riftpipe v0.1.1).
- A board or card link (`?b=<slug>`, no invite in it) opened on a device without the board is no longer a dead end:
  the notice says the link only names the board, tells you to ask the owner for the invite link (Share → Copy
  invite link) and has a box to paste it into, which opens the board.
- Two quick edits of one card (assign then reassign, tag then untag, or a local edit overlapping a peer's write)
  could wipe the card's row: it lost its column, done and position and dropped off the board. Row edits of one
  card now run one at a time, and riftpipe v0.1.2 never reads a file that is being written as missing, nor
  writes a row built from a failed read.

### Changed
- One access request: "Ask to edit", on Restricted and Viewer boards alike ("Ask to join" is gone). The owner
  approves it once and the person reads and edits; while waiting it shows "asked to edit" with its safety code.
- Share's button is "Copy invite link", and the dialog says the address bar's link opens the board only on your
  own devices.
- Depends on riftpipe v0.1.2.
- `deploy/fastloop.sh` dispatches the GitHub Pages workflow for the commit it deployed to hal, so Pages no longer
  lags behind hal until the next `v*` tag.
- The gate's smoke tier covers browser-to-browser ask to edit and approve on both board types
  (`e2e/ask-to-edit.mjs`).

## [0.1.1] - 2026-12-15

- The CLI binary is under a third of its size (macOS arm64: 243 MB → 68 MB): it no longer embeds the web
  app's npm toolchain (vite and the rest of deno.lock), only the CLI's own code and markdown-it.

## [0.1.0] - 2026-12-15

First release as its own project.

- Public web app on GitHub Pages.
- Prebuilt CLI releases.
- Depends on riftpipe v0.1.0.
