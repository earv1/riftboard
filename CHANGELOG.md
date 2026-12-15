# Changelog

All notable changes to riftboard are recorded here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## [Unreleased]

### Fixed
- Asking for access ("Ask to join" on a Restricted board, "Ask to edit" on a Viewer board) works when the owner
  isn't looking at the board at that moment: the request reaches the owner when it opens or reloads the board, and
  a joiner that reloads keeps waiting with the same safety code (riftpipe v0.1.1).

### Changed
- One access request: "Ask to edit", on Restricted and Viewer boards alike ("Ask to join" is gone). The owner
  approves it once and the person reads and edits; while waiting it shows "asked to edit" with its safety code.
- Depends on riftpipe v0.1.1.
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
