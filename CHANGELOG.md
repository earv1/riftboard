# Changelog

All notable changes to riftboard are recorded here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## [Unreleased]

## [0.1.1] - 2026-12-15

- The CLI binary is under a third of its size (macOS arm64: 243 MB → 68 MB): it no longer embeds the web
  app's npm toolchain (vite and the rest of deno.lock), only the CLI's own code and markdown-it.

## [0.1.0] - 2026-12-15

First release as its own project.

- Public web app on GitHub Pages.
- Prebuilt CLI releases.
- Depends on riftpipe v0.1.0.
