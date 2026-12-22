# riftboard TUI: design & plan

**Card:** `riftpipe/tk_535a0192` · **Status:** approved (owner decision 2026-12-20: Rust `ratatui` + `riftpipe` library event-log)

A native terminal client (`riftboard-tui`) meant to live permanently in a narrow Rex side pane
(60–80 cols). It shows live synced boards, customizable Todo/Review queues, and a one-key
**Decisions** view that replaces `~/.pi/agent/decisions/*.md` and its file watcher.

---

## 1. Architecture & stack choice (approved 2026-12-20)

**Decision (owner, 2026-12-20):** **Rust (`ratatui` + `crossterm`)** in `earv1/riftboard`, with
native event-log persistence moved into `riftpipe` and shared board domain logic factored so only
the frontend layer differs.

### Layering

1. **`riftpipe` library (`earv1/riftpipe`) — generic sync, boards, status, and event-log I/O**
   - `riftpipe-core`: pure, sans-I/O `file_types::record` (`row.toml` per-field LWW parsing &
     canonicalization), `sync::board_meta` (`riftpipe-board.toml`, topic fingerprints),
     `sync::status` (`SyncStatus`, `SyncHealth`), and `sync::events` (JSONL layout, 16 KiB
     rotation, `plan_append`, `next_segment_seq`, `event_line`).
   - `riftpipe` (`default-features = false, features = ["tree", "manifest", "events"]`): native
     `boards::{list, meta, run}`, `sync::{status, control}`, and the new **`sync::events`**
     filesystem store (`install_id`, `device_id_for`, `with_file_lock`, `append_event`,
     `read_events`) symmetric with `riftpipe-web`'s OPFS event log — eliminating native
     reimplementation of event-log rotation/locking in consumers (`riftpipe/tk_39e8c209`).
2. **`crates/riftboard-core/` (`earv1/riftboard`) — pure, sans-I/O, wasm-safe kanban domain**
   - Owns the canonical board file model over `riftpipe-core`: `board.md` (columns, title,
     `repo:`), `card.md` (title + description), `row.toml` ticket fields, `comments/<ts>__<author>.md`,
     subtasks (`[done/total]`, `set_subtask_done_matching`), tags, assignee, archive, incremental
     reload planner (`changed_card_ids`), `## Decision[: <slug>]` parser & answer matcher,
     unread tracking (`seen`), and `tui.toml` saved-view config + filter/sort/group/search engine.
   - Because `riftboard-core` is pure and wasm-safe, it compiles natively for `riftboard-tui` (and
     future native CLI commands) and can also be linked into `wasm/` (`kanban-wasm`) so the web
     frontend (`src/`) and terminal frontend (`crates/riftboard-tui/`) share one domain model with
     only frontend rendering differing.
3. **`crates/riftboard-tui/` (`earv1/riftboard`) — native `ratatui` + `crossterm` terminal frontend**
   - Standalone native binary (`riftboard-tui`, separate stack from the Deno `riftboard` CLI so
     Deno stays free of `--allow-run`).
   - Watches `riftboard-sync boards run`'s synced folders via `notify` (~20–80 ms latency), renders with
     `ratatui`, and uses native Rust `std::process::Command` for `$EDITOR` (`e`) and browser open
     (`o`, plus OSC 52 clipboard copy).

---

## 2. Board model & live updates

`riftboard-tui` follows the same file-as-database contract as `docs/data-model.md`,
`docs/riftboard-cli.md`, and `docs/app-and-frontends.md`:

- **Sync daemon:** `riftboard-sync boards run` (already running as the device's background sync process)
  syncs every board in `~/.config/riftpipe/boards.toml` and holds per-board `.riftpipe-peer.lock`.
  The synced folder + machine-local dotfiles **are** the interface (no rival peer lock collision,
  and background sync keeps running when the Rex pane closes).
- **Discovery:** Reads `~/.config/riftpipe/boards.toml` via `riftpipe::boards::list::read_list`
  plus any extra board dirs under `~/.config/riftboard/config.toml` (`~/boards`). Watches
  `boards.toml` so newly joined/removed boards appear live.
- **Reads & writes:** Uses `riftboard-core` parsers/writers over local disk with dot-temp atomic
  renames (`.riftboard-tmp.<pid>` + rename, never synced half-written), canonical per-field
  `row.toml` serialization via `riftpipe_core::file_types::record`, and conflict-free
  `comments/<ts>__<author>.md` files.
- **Event logging & device identity:** Uses `riftpipe::sync::events` (`install_id` at
  `~/.config/riftboard/install-id`, `device_id_for("riftboard", author, install_id)`,
  `append_event` with `.<device>.lock` and 16 KiB rotation, `read_events`). Byte-for-byte
  compatible with `cli/cliEvents.ts` and the browser's `riftpipe-web` event log, so TUI edits
  appear in web Activity and `seen` ignores this device's own edits.
- **Change events (remote & local):**
  1. `notify::recommended_watcher` on each active board directory (recursive), plus `boards.toml`,
     `boards-run.json`, and `tui.toml`.
  2. Filter out dot-temp files (`.riftboard-tmp*`, `.*.lock`) and `.riftpipe-sync/` internals;
     coalesce bursts with a 75 ms debounce.
  3. Feed relative paths into `riftboard_core::reload::changed_card_ids(paths)` to reread **only
     the changed card(s)** (`tickets/<id>/…`, `archive/<id>/…`), falling back to a full board
     reload on `board.md`, `riftpipe-board.toml`, or bulk resyncs (`> max(16, cards/2)`).
  4. Watch `.riftpipe-sync.json` (per board) and `~/.config/riftpipe/boards-run.json` via
     `riftpipe::boards::run::board_status_report` to update the header sync badge (`synced`,
     `offline`, `held`, `stopped`).
  5. Keep a 30 s safety-net rescan plus manual `r` refresh in case the OS watcher drops an event.
- **Unread state:** Persisted locally in `~/.config/riftboard/seen.json` (never synced), keyed by
  board topic fingerprint (`riftpipe_core::sync::board_meta::topic_fingerprint`). Opening a card
  clears its `•` dot.
- **Offline / daemon stopped:** The TUI still opens and edits local files cleanly, displaying a
  non-blocking status indicator (`! sync stopped`) instead of blocking.

---

## 3. Structured `## Decision` format

Replaces `~/.pi/agent/decisions/*.md` and its file watcher with plain Markdown on the card itself.

### Card block (written by agents in `card.md`)

An agent appends a `## Decision` section (or `## Decision: <slug>` when a card may have more than
one decision over its life) and tags the card `#owner-decision`:

```markdown
## Decision: tui-stack

Which stack should the riftboard TUI use?

1. **(Recommended)** Rust `ratatui` on `riftpipe` crates + shared `riftboard-core`.
2. Deno TUI on `cli/` + `src/`.
3. Pause until after the board-server cards.
```

Parsing rules (`riftboard_core::decisions`, pure, zero I/O — shared across TUI and future web/CLI):
- **Heading:** `^## Decision(?::\s*([a-z0-9][a-z0-9_-]*))?\s*$` (case-insensitive). Missing slug
  defaults to `None` (single-decision card). Section runs until the next `^## ` heading or EOF.
- **Question:** Non-empty lines between the heading and the first numbered option.
- **Options:** Ordered list items `^(\d+)\.\s+(.+)$` (1-based). An option containing
  `(recommended)` (case-insensitive, plain or bold) sets `recommended = Some(n)`; if none matches,
  `recommended = None` (so one-key `y` is disabled and never rubber-stamps an unmarked option).
- **Fallback:** A card tagged `#owner-decision` with no `## Decision` block still appears in the
  Decisions view with its description and a free-text answer prompt.

### Recording the answer (conflict-free comment)

Answers **never edit `card.md`** (avoids CRDT churn while an agent may still edit subtasks).
Instead, the TUI writes a comment file (`comments/<ts>__<author>.md`) and logs `comment.add`:

```markdown
Decision [tui-stack]: 1 (Rust ratatui on riftpipe crates + shared riftboard-core)
```

For an unnamed `## Decision`, omit `[<slug>]` (`Decision: 1 (...)`). Free-text or option+note:
`Decision [tui-stack]: 1 — keep confirm_decision configurable` or `Decision [tui-stack]: Defer`.

- **One-key behavior (approved 2026-12-20):** `y` / `1`–`9` post immediately with a short
  confirmation toast and `u` undo for 10 s (undo removes the just-written comment file and restores
  `#owner-decision` if it was auto-removed). Setting `confirm_decision = true` in `tui.toml`
  switches to an explicit `Post option N? [y/N]` prompt before writing.
- **Open vs answered:** A decision block is **answered** once any comment's first non-empty line
  matches `^Decision\s*\[<slug>\]:` (or `^Decision:` when `slug` is `None`), case-insensitive.
- **Auto-untag (approved 2026-12-20):** When the owner answers the last open decision on a card,
  the TUI automatically removes `#owner-decision` from `row.toml` in the same action.
- **Waking agents:** Both `comments/<ts>__<author>.md` and the `comment.add` event in
  `events/<device>.jsonl` sync via `riftboard-sync boards run`. Agents waiting on a decision watch the
  card's `comments/` (or query `riftboard show <board> <id> --json`) for the matching `Decision`
  comment, retiring the external `decisions-*.md` watcher.

---

## 4. View config (`~/.config/riftboard/tui.toml`)

Stored separately from `~/.config/riftboard/config.toml` because `cli/config.ts` parses
`config.toml` with flat `parseRawRow`. Override path via `$RIFTBOARD_TUI_CONFIG` or
`--views <path>`. Hot-reloaded on save.

```toml
default_view = "for-me"
confirm_decision = false   # set true to prompt [y/N] before posting a 1-key decision

[[view]]
id = "decisions"
name = "Dec"
kind = "decisions"            # special renderer: question + numbered options + 1-key answer
any_tags = ["owner-decision"] # also includes any card with an open ## Decision block
done = false

[[view]]
id = "for-me"
name = "Me"
any_tags = ["for-owner", "owner-decision"]
done = false
sort = "updated"
desc = true
group_by = "board"

[[view]]
id = "review"
name = "Rev"
columns = ["Review"]
done = false
sort = "updated"
desc = true
group_by = "board"

[[view]]
id = "todo"
name = "Todo"
boards = ["riftpipe"]
columns = ["Todo", "Doing"]
no_tags = ["ungroomed"]
assignee = ["owner", "everyone"]
sort = "board"
group_by = "column"

[[view]]
id = "board"
name = "Board"
kind = "board"                # single-board live view with column tabs & board switcher
```

Filter semantics (all specified fields combine with AND):
- `boards`: list of slugs (omit/empty = all boards in `boards.toml` + `dir`).
- `columns` / `exclude_columns`: exact column name (case-insensitive fallback).
- `tags` (must have **all**), `any_tags` (must have **at least one**), `no_tags` (must have **none**).
- `assignee`: any of these exact names.
- `done`: `false` open only, `true` done only, omit = either.
- `has_decision`: `true` requires an open `## Decision` block.
- `sort`: `board | position | updated | title`; `desc`: bool; `group_by`: `column | board | none`.

If `tui.toml` is absent, built-in defaults (`Dec`, `Me`, `Rev`, `Board`) load automatically.

---

## 5. Narrow layout (60–80 cols) & keyboard map

At 60–80 cols, side-by-side Kanban columns are unreadable (~15 chars wide). The TUI uses a
full-width vertical layout tuned for a tall Rex side pane, switching to full-pane drill-down on
`Enter` (wide panes `>= 120 cols` may optionally render 2–3 side-by-side columns in `Board` view).

```text
┌─ 64 cols (Rex side pane) ────────────────────────────────────┐
│ [1:Dec(2)] 2:Me(4) 3:Rev(3) 4:Board                     ●2   │  ← tabs + counts + sync
│ Dec · 2 waiting · / to filter                                │  ← context / search bar
│ ▸ rp/tk_535a  riftboard TUI: stack choice         [rec: #1]  │  ← 1-line dense list
│   rp/tk_9c12  board-server TLS mode               [rec: #1]  │
│ ── Decision: tui-stack (riftpipe/tk_535a0192) ────────────── │  ← selected decision pane
│ Which stack should the riftboard TUI use?                    │
│  [1★] Rust ratatui on riftpipe crates + shared core          │
│  [2 ] Deno TUI on cli/ + src/                                │
│  [3 ] Pause until after the board-server cards.              │
│ y:accept #1 · 1-3:pick · a:custom · Enter:card · ?:help      │  ← 1-line action/prompt
└──────────────────────────────────────────────────────────────┘
```

In **List / Board views** (60–80 cols):
- Unselected rows stay 1 line (`• rp/tk_535a  Title truncated…  [3/7]`), fitting ~25–35 cards.
- Only the selected row expands a dim 2nd meta line (`@owner #for-owner · Doing · pi · 4m`).
- `•` marks unread cards (`seen`); sync badge shows `●N` (synced), `○` (offline), `!` (stopped/held).

### Keyboard map

Aligns with web `src/settings/shortcuts.ts` (`n`, `/`, `[`, `]`, `Enter`, `Esc`, `?`) plus vim motion:

| Context | Key | Action |
|---|---|---|
| **Global** | `Tab` / `S-Tab`, `1`–`9` | Cycle saved views (`1`–`9` jumps directly outside Decisions) |
| | `j`/`k` or `↑`/`↓`, `g`/`G` | Move selection / scroll detail; top / bottom |
| | `h`/`l` or `←`/`→` | Switch column tab (`Board`) or collapse/expand group |
| | `/` | Live incremental search; `Esc` clears |
| | `b` | Switch active board (`Board` view) |
| | `r` / `?` / `q` | Force full rescan / toggle help overlay / quit |
| **List / Card** | `Enter` / `Esc` | Open card detail / return to list (marks card seen) |
| | `[` / `]` / `m` | Move card one column left / right / pick column |
| | `x` | Toggle done / reopen (`row.toml` `done` + column) |
| | `c` / `t` / `n` | Add comment (1-line prompt) / edit tags / new card |
| | `Space` | Toggle focused subtask (`set_subtask_done_matching`, detail view) |
| | `o` | Copy web card link (OSC 52) or open in browser (`open`/`xdg-open`) |
| | `e` | Suspend TTY and edit `card.md` (or `tui.toml`) in `$EDITOR` |
| **Decisions** | `y` | Accept recommended option (posts `Decision` comment + auto-untags) |
| | `1`–`9` | Pick option N (overrides view-jump; `Tab` still leaves Decisions) |
| | `a` | Type free-text answer or option + note |
| | `u` | Undo last decision answer within 10 s toast window |

---

## 6. Implementation plan

### Phase 0 — `riftpipe` native event-log store (`riftpipe/tk_39e8c209`)
- Add `events = ["dep:sha2"]` feature in `earv1/riftpipe` (enabled in `default` and `tree`).
- Implement `riftpipe::sync::events` on `riftpipe_core::sync::events`: `install_id`,
  `device_id_for`, `with_file_lock`, `append_event` (16 KiB rotation + exclusive segments), and
  `read_events` (merged + sorted + `scope`).
- Verify via `deploy/hal-check.sh -- deploy/ci/gate.sh`, merge, and publish `riftpipe v0.1.19`.

### Phase 1 — MVP (live board + Todo/Review view in a Rex side pane)
1. **Pure Rust domain crate (`crates/riftboard-core/`)**
   - Root `Cargo.toml` native workspace (`members = ["crates/riftboard-core", "crates/riftboard-tui"]`,
     `exclude = ["wasm"]`) pinning `riftpipe` / `riftpipe-core` at `v0.1.19`.
   - Modules: `board_format` (`board.md`, `card.md`, `row.toml` over `riftpipe_core::file_types::record`,
     comments, `riftpipe-board.toml`), `subtasks`, `tags`, `assignee`, `reload`, `decisions`,
     `seen`, `views` (`tui.toml` + filter/sort/group/search).
   - Unit tests verifying byte-level compatibility with existing `~/boards/` files and `src/*.test.ts`.
2. **Multi-board live store & `notify` watcher (`crates/riftboard-tui/src/store.rs`)**
   - Discover boards via `riftpipe::boards::list` + `~/.config/riftboard/config.toml`; read sync
     health via `riftpipe::boards::run::board_status_report`; read/write events via
     `riftpipe::sync::events`.
   - `notify` watcher (75 ms debounce + 30 s safety rescan) driving incremental card reloads,
     `boards.toml`/`tui.toml` hot reload, and `~/.config/riftboard/seen.json` persistence.
3. **Narrow-pane `ratatui` UI (`crates/riftboard-tui/src/{app,ui,main}.rs`)**
   - Pure app state + `ratatui` 60–80 col renderer: tab header with counts & sync badge, grouped
     card list with unread `•` dots and selected-row metadata, `/` live search, `b` board switcher,
     full-pane card detail (wrapped description, subtasks, comments), `?` help overlay.
   - Headless `ratatui::backend::TestBackend` tests at 64×24 and 80×40.

### Phase 2 — Decisions view & agent protocol
- Decisions tab renderer + `y` / `1`–`9` / `a` / `u` (10 s undo) + `confirm_decision` toggle.
- Conflict-free `Decision [<slug>]: ...` comment write + `comment.add` event + automatic removal
  of `#owner-decision` when last open decision is answered.
- Add `riftboard-tui decisions [--json]` (or CLI helper) and update the `riftboard` agent skill
  and `AGENTS.md` decision workflow; retire `~/.pi/agent/decisions/*.md` + watcher.

### Phase 3 — Quick actions & `$EDITOR` handoff
- Wire mutations with atomic writes + `riftpipe::sync::events` logging: `c` (comment), `Space`
  (subtask tick), `[`/`]`/`m` (move), `x` (done/reopen), `t` (tag/untag), `n` (new card),
  `o` (OSC 52 link copy / browser open), `e` (suspend TTY → `$EDITOR` on `card.md` or `tui.toml`
  → restore TTY).

### Phase 4 — CI, release & 1-week dogfood
- Add `cargo test --workspace` to `deploy/ci/gate.sh` and 4-target `riftboard-tui` archives to
  `.github/workflows/release.yml`, bump `riftboard`, install locally, and run daily in a Rex side
  pane for one week replacing decision files.
