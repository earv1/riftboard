# Changelog

All notable changes to riftboard are recorded here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## [Unreleased]

## [0.3.1] - 2026-12-26

### Added
- Web UI: first-class `decisions/<dc_id>/` support in `src/decisions.ts`, `src/boardCore.ts`, `src/board.ts`, and `src/api.ts` with live sync reactivity, auto-move to `Needs Decision` on linked create, and auto-return to `return_column` when the last open decision on a ticket is answered (`riftpipe/tk_2daa9c66`).
- Web UI: dedicated **Decisions** view (`?decisions=1` / `?decisions=<dc_id>`) with open count badge (`Decisions (N)`), status (`Open`/`Answered`) and kind (`All`/`Decisions`/`Questions`) filters, markdown-rendered body, numbered options with `**(Recommended)**` highlighted for one-click selection, free-text answer input, clickable linked ticket chip, and decision/question creation form (`riftpipe/tk_2daa9c66`).
- Web UI: clickable `Needs Decision` badge on Kanban board cards and linked **Decisions** (open + answered) section in the card detail modal (`riftpipe/tk_2daa9c66`).

## [0.3.0] - 2026-12-26

### Added
- First-class `decisions/<dc_id>/` artifacts (`meta.toml`, `decision.md`, `answers/<ts>__<author>.md`) separate from `tickets/`, supporting `decision` and `question` kinds, optional numbered options with `**(Recommended)**`, optional linked `ticket`, and optional `return_column` (`riftpipe/tk_78153503`).
- `riftboard decision create|list|show|answer|migrate` CLI subcommands with auto-move into `Needs Decision` on linked create, auto-return from `Needs Decision` to `return_column` when the last open decision on a ticket is answered, and one-shot migration of legacy `## Decision` blocks and `#owner-decision` tickets (`riftpipe/tk_78153503`).
- `riftboard-tui`: unified Decisions & Questions queue in `--decisions` with `Tab` kind filter (`All`/`Decisions`/`Questions`), `←`/`→` and `h`/`l` queue navigation, `o`/`w` narrow queue drawer toggle, `[v]` linked ticket context modal, 10-second `u` undo (restoring `Needs Decision` column on auto-return), and board-view open-decision badges (`riftpipe/tk_78153503`).

### Changed
- `riftboard-tui --decisions` and `riftboard-tui decisions` now read strictly from `decisions/` artifacts rather than scraping `## Decision` blocks or `#owner-decision` tags from `tickets/` (`riftpipe/tk_78153503`).
- `riftboard-tui`: `Needs Decision` cards are included in the `f` (**Needs me**) filter alongside `Review` (`riftpipe/tk_78153503`).

## [0.2.9] - 2026-12-25

### Fixed
- `riftboard-tui`: broaden the `f` (**Needs me**) filter to include open (`!done`, `!archived`) cards in the `Review` column (case-insensitive), any `#owner-*` tag (such as `#owner-grooms` and `#owner-decision`) in addition to `#for-owner`, and cards assigned to `earv1` or `owner`, alongside open `## Decision` blocks (`riftpipe/tk_0ac0db54`).

## [0.2.8] - 2026-12-25

### Changed
- `riftboard-tui`: drop `Dec`, `Me`, and `Rev` from built-in default views so only **Board** remains by default (`default_view = "board"`), and collapse the top view-tab bar when `views.len() <= 1` into a single-line header carrying board/column pills and the right-aligned sync badge (`riftpipe/tk_19673a02`).

### Added
- `riftboard-tui`: bottom-bar `f` shortcut to toggle a **Needs me** filter (`!done`, `!archived`, and `#for-owner` / `#owner-decision` or open `## Decision`), showing `f:me(N)` / `f:me ON` in the footer, `Needs me (N)` in the header, and column context suffixes while filtered (`Esc` clears search first, then exits the filter) (`riftpipe/tk_19673a02`).

## [0.2.7] - 2026-12-25

### Fixed
- `riftboard-tui`: default single-board lock mode (`--only-board <slug>` / `--board <slug> --only`) to the **Board** view when `--view` is omitted (`riftpipe/tk_9814c528`).

## [0.2.6] - 2026-12-25

### Added
- `riftboard-tui`: single-board lock mode (`--only-board <slug>`, or `--board <slug> --only` / `--lock-board`) for both board and `--decisions` panes — loads and watches only the locked board, defaults board TUI to the Board view, disables `b` board switching and cross-board chrome, hides `--decisions` board-filter pills, and shows `⚖ Decisions · <slug>` (`riftpipe/tk_9814c528`).
- Migrated `riftboard-boards` crate and `riftboard-sync` binary into `riftboard` (#68, `riftpipe/tk_88cacdb7`).

### Changed
- Switched Web, CLI, and TUI event recording to `riftpipe` auto-capture (#66, `riftpipe/tk_214fe44b`) and retired `src/editSettle.ts` (#67, `riftpipe/tk_56d31e5a`).
- Upgraded `riftpipe` / `riftpipe-core` dependencies to `v0.2.0` (#70), switched `deploy/riftpipe.sh` to download from `earv1/riftpipe-cli` (#69), and added static `musl` Linux archive preference with `gnu` fallback (#71).

## [0.2.5] - 2026-12-21

### Added
- Web app: **Share → Add server**, live server sync status indicator, and **Revoke** flow with epoch rotation (#62, `riftpipe/tk_9f276394`).

### Changed
- `riftboard-tui --decisions`: bound `↑`/`↓` and `j`/`k` (alongside `J`/`K`, `Home`/`End`, `PgUp`/`PgDn`, `Ctrl+u`/`Ctrl+d`, and mouse wheel) to line-by-line viewport scrolling so long structured and fallback `#owner-decision` cards scroll immediately (`riftpipe/tk_6a6156a8`).

## [0.2.4] - 2026-12-21

### Added
- Integrated `tui-markdown` (pure Rust, `default-features = false`) with `unicode-width`-aware styled line wrapping across `riftboard-tui`: `--decisions` questions, inline markdown inside option cards, `[v] Card context` overlay, board detail view (`render_detail`, preserving subtask focus highlighting), and inline Decisions split view (`render_decision_detail`) (`riftpipe/tk_63d6002d`).
- Loaded card attachment filenames (`tickets/<id>/attachments/`) onto `StoredCard` and surfaced them in fallback `#owner-decision` cards, `[v] Card context`, and card detail views (`riftpipe/tk_63d6002d`).

### Fixed
- Fixed fallback `#owner-decision` cards in `riftboard-tui --decisions` to render the full scrollable markdown description, attachments, and comments directly above `[S] Something else…` instead of a flattened 3-line excerpt (`riftpipe/tk_63d6002d`).
- Fixed `fallback_excerpt` in `riftboard-tui decisions` CLI output to skip bare markdown headings (`# ...`) so excerpts never terminate on an orphan `## What` heading (`riftpipe/tk_63d6002d`).

## [0.2.3] - 2026-12-21

### Fixed
- Fixed UTF-8 char-boundary panic in `clean_option_label`, `parse_decision_heading`, and `comment_answers_decision` when multi-byte characters (`—`, `→`, emoji, CJK) straddle ASCII prefix lengths, and guarded custom decision editor cursor slicing (#63, `riftpipe/tk_1d9bfe48`).
- Eliminated horizontal text cut-off on long option cards and dynamically wrapped detail header titles, decision slugs, and tags in `riftboard-tui --decisions` (#63, `riftpipe/tk_1d9bfe48`).

### Changed
- Raised `WIDE_BREAKPOINT` to 115 columns in `riftboard-tui --decisions` with a compact 1-line collapsible queue bar (`l` key or click) for narrow/split panes, and replaced the collapsed 1-line card fallback with true line-level virtual scrolling and a right-gutter scrollbar (#63, `riftpipe/tk_1d9bfe48`).

## [0.2.2] - 2026-12-21

### Added
- Standalone `--decisions` full-screen A/B/C/Something-else decision GUI in `riftboard-tui` (#60, `riftpipe/tk_e446336e`).
- Reload bar in the web app for newer web builds and newer-peer protocol mismatches (#59).

### Changed
- Upgraded `riftpipe` dependency to `v0.1.22` (#58).

## [0.2.1] - 2026-12-20

### Added
- Client provenance (`client`: `"web"`, `"cli"`, or `"tui"`, plus `clientVersion`) on every synced event log entry across the web app, Deno CLI, and `riftboard-tui`, surfaced via `eventClient()` and the Activity panel tooltip (`riftpipe/tk_770d1af5`).
- Rotating local diagnostic log (`tui.log`, 1 MiB cap with `.1` backup, configurable via `--log-file` / `RIFTBOARD_TUI_LOG` / `XDG_STATE_HOME`) and terminal-safe panic hook in `riftboard-tui` (`riftpipe/tk_770d1af5`).

### Changed
- Upgraded `riftpipe` dependency from `v0.1.19` to `v0.1.21` (protocol v10 `Hello`-first diffing, 3-lane `OutQueue` pacing, `StateDigest`/`ResyncRequest` out-of-sync recovery, WAL in-place tail appends + incremental `prefix_hash` cache, `ScopedHello`, and `TreePeer` stat-skip).

## [0.2.0] - 2026-12-20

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
- Pasting a board's invite into a tab that already had its own board open could leave the joined board stuck
  before its columns showed, on a busy board. riftpipe v0.1.3 keeps other peers' edits from holding up the
  tab's own reads (riftpipe tk_37b39ae6).
- A device that just joined a board, by an approved invite or by its link, offered "Claim board" for the first
  seconds, before the owner's claim had reached it. Clicking it would have cut that device off the board for good,
  with its own competing claim. Such a board now says "Syncing…" until it knows whether the board has an owner:
  Claim shows only on a board that turns out to be unclaimed (riftpipe tk_1c659a4f). Claim also stays hidden
  while a reloaded or switched-to board is still connecting, and in a second tab until that tab itself sees the
  owner's claim. With nobody online, Syncing… says it's waiting for the board's host or another member.
- A board joined by its link could never be claimed once its host was gone for good: it kept saying Syncing….
  With riftpipe v0.1.7 the wait also ends once the device has caught up with another member that has the board's
  full auth log, and it then offers Claim on an unclaimed board (`e2e/claim-any-member.mjs`, in the gate's smoke
  tier; riftpipe tk_6c0785de).
- An invite opened before its owner had the board open (or in the first seconds after the invite was made)
  reached the owner only after one to five minutes. With riftpipe v0.1.8 the request shows on an owner device
  within about 7–13 s of it opening the board, measured on the live pkarr relays (`e2e/invite-late-owner.mjs`, in
  the gate's smoke tier; riftpipe tk_a083285c, tk_a5966f64).

### Added
- Native terminal UI (`riftboard-tui`) and shared sans-I/O Rust domain crate (`riftboard-core`,
  wasm32-safe), built for narrow side panes (60–80 cols) alongside `riftpipe boards run`:
  - Live file-watched board updates across all boards in `~/.config/riftpipe/boards.toml`, with
    per-card incremental reload, header sync badge, and local unread tracking (`seen.json`).
  - Default saved views (`Todo/Review`, `Decisions`, `Board`, `All`) configurable via
    `~/.config/riftboard/tui.toml`.
  - Structured `## Decision[: <slug>]` split view with 1-key answering (`y` recommended, `1`–`9`
    options, `a` free-text), 10 s `u` undo, automatic `#owner-decision` untagging, and non-TTY
    `riftboard-tui decisions [--json]` subcommand.
  - Quick card actions (`c` comment, `Space` toggle done, `Tab` subtask, `[`/`]`/`m` move column,
    `x` archive, `t` tags, `n` new card), card link copy/open (`o` OSC 52 / `O` browser), and
    `$EDITOR` handoff (`e` card, `E` `tui.toml`).
  - Prebuilt 4-target release archives (`riftboard-tui-<target>.tar.gz` + `.sha256`).
- An **Unknown** column for cards whose `row.toml` doesn't place them on the board (no column, a column the
  board doesn't have, an unreadable row.toml, or none at all). It shows first, only while such a card exists,
  and each card says why. Drag one to a column, or click "Restore to <column>" (its last column from the
  Activity log), to write a whole row again; nothing rewrites a row by itself. `riftboard list` shows these
  cards as `[Unknown · <why>]` (`--column Unknown` lists just them), `show` prints the problem, and
  `riftboard edit --column` or `move` repairs one. Such a card used to sit in the first column looking healthy.
  A card with no row.toml waits 5 s before it shows there, so a peer's new card whose row.toml is still syncing
  doesn't flash in Unknown (at once on a board's first paint with no peer connected).
- Expiring invite links (riftpipe v0.1.4, riftpipe tk_8ee4d876). Share → Copy invite link and each card's Copy
  link give an invite that works for 24 hours and holds a random invite key, never the board's secret. Whoever
  opens it sees a safety code and waits; each owner device with the board open shows "*name* wants access" with
  the same code and Approve / Deny, and approving opens the board (and the link's card) on their device. Share
  lists the live invites with Revoke. A device reuses its own invite while it has more than 12 hours left, so
  revoking it ends every card link copied from it. Old links that carry the board's secret still join without
  approval. The owner needs the board open in a browser to approve: the CLI doesn't answer invites yet
  (`e2e/invite-link.mjs`, in the gate's smoke tier).

### Changed
- Share gives a fresh invite link each time it opens; the link starts working when you copy it (Copy invite link,
  Ctrl/Cmd+C). Card links are new each copy too. The Share list shows what each active link opens and who made
  it, with Revoke for card links as well. A request nobody picks up for two minutes says the link may not be
  active (riftpipe v0.1.12, tk_828c437d).
- One access request: "Ask to edit", on Restricted and Viewer boards alike ("Ask to join" is gone). The owner
  approves it once and the person reads and edits; while waiting it shows "asked to edit" with its safety code.
- Share's button is "Copy invite link", and the dialog says the address bar's link opens the board only on your
  own devices.
- Depends on riftpipe v0.1.19 (expiring invite links; v0.1.5: invite requests that reach a late owner; v0.1.6:
  `lockBoard()` refuses with "Board still syncing" on a link-joined device until it has caught up with the host,
  riftpipe tk_b5b0eccc; v0.1.7: or with another member that has the board's full auth log, riftpipe tk_6c0785de;
  v0.1.8: an owner that reopens the board publishes its invite channel records within a few seconds, riftpipe
  tk_a5966f64; v0.1.9: a joined device's wait forgets what members told it when it loses messages and asks them
  again, riftpipe tk_3956b458; v0.1.18: event-driven auth; v0.1.19: native `riftpipe::sync::events` event-log
  store used by `riftboard-tui`). v0.1.3's note stands: **after deploying it, reload every open tab of a board.**
  Until a tab still running the older build reloads, a tab on the new build can keep publishing a card's text that
  the older tab just replaced, for up to 30 s (riftpipe SECURITY.md, late edits).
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
