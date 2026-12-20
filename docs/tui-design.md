# riftboard TUI: design & plan

**Card:** `riftpipe/tk_535a0192` · **Status:** design (awaiting owner stack sign-off)

A native terminal client (`riftboard tui`) meant to live permanently in a narrow Rex side pane
(60–80 cols). It shows live synced boards, customizable Todo/Review queues, and a one-key
**Decisions** view that replaces `~/.pi/agent/decisions/*.md` and its file watcher.

---

## 1. Stack choice

Two options were compared:

| Criterion | Option A: Rust (`ratatui`) on `riftpipe` crates | Option B: Deno TUI on `cli/` + `src/` + `riftpipe boards run` |
|---|---|---|
| **Code sharing with web & CLI** | **None.** riftboard moved its domain model out of Rust into TS (`src/boardFormat.ts`, `src/boardCore.ts`, `src/cardDetail/subtasks.ts`, `src/tags.ts`, `src/worker.ts`, `src/seen.ts`, `src/archive.ts`, `vendor/riftpipe/rows.ts`). Rust must reimplement and track every format/merge rule twice. | **~100%.** Imports `src/boardCore.ts`, `src/boardReload.ts`, `src/cardDetail/subtasks.ts`, `src/seen.ts`, `cli/denoFs.ts`, `cli/cliEvents.ts`, `cli/boardList.ts`, `cli/query.ts`, `cli/syncState.ts` directly. One `src/decisions.ts` parser serves TUI, CLI, and web. |
| **Live-sync latency** | Cannot embed a second riftpipe peer on `~/boards/<slug>`: `riftpipe boards run` holds `~/.config/riftpipe/boards-run.lock` and per-board `.riftpipe-peer.lock` (`riftpipe/src/sync/control.rs`). Running a rival peer collides on the lock; replacing `boards run` kills sync whenever the Rex pane closes. So Rust still watches disk via `notify` (~20–80 ms). | Same filesystem path: `riftpipe boards run` syncs peers to disk atomically; `Deno.watchFs` (FSEvents/inotify) triggers `boardReload.changed(path)` to reread only the changed card (~20–80 ms). Also picks up local agent `riftboard` and `$EDITOR` writes immediately. |
| **Device identity** | Shares riftpipe's sync identity only if it delegates sync to `riftpipe boards run` (otherwise needs separate device approval on restricted boards). Must reimplement `cli/cliEvents.ts` (`install-id` + sha256 log naming + `.<device>.lock` + 16 KiB segment rotation). | Shares **both** identities automatically: `riftpipe boards run` owns the Ed25519 signing/sealing key + OS keychain + `boards.toml` approvals; `cli/cliEvents.ts` gives the exact `install-id` event-log device id so `src/seen.ts` ignores this device's own edits. |
| **Binary distribution & CI** | Second release binary (~10–35 MB), new native Cargo workspace in riftboard, 4-target cross-compilation in `.github/workflows/release.yml` (currently only builds `wasm32` Rust), plus coupling to unpublished `riftpipe` crate internals. | Ships inside the existing `riftboard` binary (`riftboard tui`) via the existing `deno bundle` + `deno compile --no-config` 4-target release pipeline (~0 MB incremental size, zero new CI jobs, tested by `deploy/ci/gate.sh`). |
| **Terminal UI ergonomics** | `ratatui` + `crossterm`: mature widgets, tiny RSS, fast startup. | No `ratatui`-grade zero-dep crate; heavy npm TUI libs (Ink/blessed) bloat `deno compile`. Solved cleanly with a ~500 LOC pure-TS diffing ANSI `Screen` renderer (synchronized output `\x1b[?2026h`/`l`, East-Asian/emoji width, virtual buffer unit tests). |

### Recommendation: **Option B — Deno TUI (`riftboard tui`)**

Because `riftpipe boards run` already owns native sync, locking, and device keys on the machine, a
Rust binary cannot embed an in-process riftpipe peer without fighting `.riftpipe-peer.lock` or
stopping agent sync when the pane closes. Both stacks therefore sit on the exact same disk +
OS-watcher seam. Given equal sync latency, Deno wins decisively on **100% shared board/CRDT/event
code**, **zero format drift**, **shared CLI device identity**, and **single-binary distribution on
the existing `riftboard` release channel**. The narrow side-pane UI is intentionally minimal
(tabs, grouped list, wrapped card view, 1-line prompt), so a small pure-TS screen buffer avoids
npm bloat while remaining fully unit-testable.

*(Escape hatch: if we ever need richer graphics or sub-ms multi-thousand-card rendering, only the
thin UI shell in `cli/tui/` would be swapped; the disk model, `## Decision` format, and `tui.toml`
are stack-agnostic.)*

---

## 2. Board model & live updates

`riftboard tui` follows the same file-as-database contract as `docs/data-model.md`,
`docs/riftboard-cli.md`, and `docs/app-and-frontends.md`:

- **Sync daemon:** `riftpipe boards run` (already running as the device's background sync process)
  syncs every board in `~/.config/riftpipe/boards.toml` using one OS thread per board and
  `notify::recommended_watcher` (`riftpipe/src/sync/tree.rs`). It has no multi-board IPC socket
  (`riftpipe serve` only exposes single-dir HTTP SSE in `riftpipe/src/app/host.rs`); the synced
  folder + machine-local dotfiles **are** the interface.
- **Discovery:** Reads `~/.config/riftpipe/boards.toml` (`cli/boardList.ts`) plus any extra board
  dirs under `resolveConfig().dir` (`~/boards`). Watches `boards.toml` so newly joined/removed
  boards appear live.
- **Reads & writes:** Uses `createBoard(denoFs(boardDir))` (`src/boardCore.ts`, `cli/denoFs.ts`)
  and `cliEventLogger` (`cli/cliEvents.ts`). Writes go to dot-temp files + atomic rename (never
  synced half-written), per-field `row.toml` updates (`vendor/riftpipe/rows.ts`), and conflict-free
  `comments/<ts>__<author>.md` files.
- **Change events (remote & local):**
  1. One `Deno.watchFs(boardDir, { recursive: true })` per active board directory.
  2. Filter out dot-temp files (`.riftboard-tmp`, `.*.lock`) and `.riftpipe-sync/` internals;
     coalesce bursts with a 75 ms debounce.
  3. Feed relative paths into `boardReload` (`src/boardReload.ts`): `changedCardIds(paths)`
     rereads **only the changed card(s)** (`tickets/<id>/…`, `archive/<id>/…`), falling back to a
     full reload on `board.md`, `riftpipe-board.toml`, or bulk resyncs (`> max(16, cards/2)`).
  4. Watch `.riftpipe-sync.json` (per board) and `~/.config/riftpipe/boards-run.json` to update
     the header sync indicator (`cli/syncState.ts`: `synced`, `offline`, `held`, `stopped`).
  5. Keep a 30 s safety-net rescan (mirroring `riftpipe/src/sync/tree.rs`) plus manual `r`
     refresh in case the OS watcher drops an event.
- **Unread state:** Reuses `src/seen.ts` (`lastChangeByOthers`, `isChanged`, `markSeen`) persisted
  locally in `~/.config/riftboard/seen.json` (never synced), keyed by board topic fingerprint
  (`cli/boardTopic.ts`). Opening a card clears its `•` dot.
- **Offline / daemon stopped:** The TUI still opens and edits local files cleanly, displaying a
  non-blocking status indicator (`! sync stopped`) from `describeSync()` instead of blocking.

---

## 3. Structured `## Decision` format

Replaces `~/.pi/agent/decisions/*.md` and its file watcher with plain Markdown on the card itself.

### Card block (written by agents in `card.md`)

An agent appends a `## Decision` section (or `## Decision: <slug>` when a card may have more than
one decision over its life) and tags the card `#owner-decision`:

```markdown
## Decision: tui-stack

Which stack should the riftboard TUI use?

1. **(Recommended)** Deno TUI on `cli/` + `riftpipe boards run` — shared model, single binary.
2. Rust `ratatui` on `riftpipe` crates — native UI, duplicates board model.
3. Pause until after the board-server cards.
```

Parsing rules (`src/decisions.ts`, pure, zero I/O — shared across TUI, CLI, and web):
- **Heading:** `^## Decision(?::\s*([a-z0-9][a-z0-9_-]*))?\s*$` (case-insensitive). Missing slug
  defaults to `null` (single-decision card). Section runs until the next `^## ` heading or EOF.
- **Question:** Non-empty lines between the heading and the first numbered option.
- **Options:** Ordered list items `^(\d+)\.\s+(.+)$` (1-based). An option containing
  `(recommended)` (case-insensitive, plain or bold) sets `recommended = n`; if none matches,
  `recommended = null` (so one-key `y` is disabled and never rubber-stamps an unmarked option).
- **Fallback:** A card tagged `#owner-decision` with no `## Decision` block still appears in the
  Decisions view with its description and a free-text answer prompt.

### Recording the answer (conflict-free comment)

Answers **never edit `card.md`** (avoids CRDT churn while an agent may still edit subtasks).
Instead, the TUI posts a comment (`boardCore.addComment`):

```markdown
Decision [tui-stack]: 1 (Deno TUI on cli/ + riftpipe boards run)
```

For an unnamed `## Decision`, omit `[<slug>]` (`Decision: 1 (...)`). Free-text or option+note:
`Decision [tui-stack]: 1 — keep OSC 52 clipboard for MVP` or `Decision [tui-stack]: Defer to v0.2`.

- **Open vs answered:** A decision block is **answered** once any comment's first non-empty line
  matches `^Decision\s*\[<slug>\]:` (or `^Decision:` when `slug === null`), case-insensitive.
- **Auto-untag:** When the owner answers the last open decision on a card, the TUI removes
  `#owner-decision` (`boardCore.editCard({ removeTags: ["owner-decision"] })`) in the same action.
- **Waking agents:** Both `comments/<ts>__<author>.md` and the `comment.add` event in
  `events/<device>.jsonl` sync via `riftpipe boards run`. Agents waiting on a decision watch the
  card's `comments/` (or check `riftboard show <board> <id> --json`) for the matching `Decision`
  comment, retiring the external `decisions-*.md` watcher.

---

## 4. View config (`~/.config/riftboard/tui.toml`)

Stored separately from `~/.config/riftboard/config.toml` because `cli/config.ts` parses
`config.toml` with flat `parseRawRow` (adding TOML tables there would collide with older CLI
versions). Override path via `$RIFTBOARD_TUI_CONFIG` or `--views <path>`. Hot-reloaded on save.

```toml
default_view = "for-me"
# confirm_decision = false   # set true to prompt [y/N] before posting a 1-key decision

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

Filter semantics (extending `cli/query.ts`'s `Filter`, all specified fields combine with AND):
- `boards`: list of slugs (omit/empty = all boards in `boards.toml` + `dir`).
- `columns` / `exclude_columns`: exact column name (case-insensitive fallback).
- `tags` (must have **all**), `any_tags` (must have **at least one**), `no_tags` (must have **none**).
- `assignee`: any of these exact names (`src/assignee.ts`).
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
│  [1★] Deno TUI on cli/ + riftpipe boards run — shared model  │
│  [2 ] Rust ratatui on riftpipe crates — native UI, dup model │
│  [3 ] Pause until after the board-server cards.              │
│ y:accept #1 · 1-3:pick · a:custom · Enter:card · ?:help      │  ← 1-line action/prompt
└──────────────────────────────────────────────────────────────┘
```

In **List / Board views** (60–80 cols):
- Unselected rows stay 1 line (`• rp/tk_535a  Title truncated…  [3/7]`), fitting ~25–35 cards.
- Only the selected row expands a dim 2nd meta line (`@owner #for-owner · Doing · pi · 4m`).
- `•` marks unread cards (`src/seen.ts`); sync badge shows `●N` (synced), `○` (offline), `!` (stopped/held).

### Keyboard map

Aligns with web `src/settings/shortcuts.ts` (`n`, `/`, `[`, `]`, `Enter`, `Esc`, `?`) plus vim motion:

| Context | Key | Action |
|---|---|---|
| **Global** | `Tab` / `S-Tab`, `1`–`9` | Cycle saved views (`1`–`9` jumps directly outside Decisions) |
| | `j`/`k` or `↑`/`↓`, `g`/`G` | Move selection / scroll detail; top / bottom |
| | `h`/`l` or `←`/`→` | Switch column tab (`Board`) or collapse/expand group |
| | `/` | Live incremental search (`src/boardSearch.ts`); `Esc` clears |
| | `b` | Switch active board (`Board` view) |
| | `r` / `?` / `q` | Force full rescan / toggle help overlay / quit |
| **List / Card** | `Enter` / `Esc` | Open card detail / return to list (marks card seen) |
| | `[` / `]` / `m` | Move card one column left / right / pick column |
| | `x` | Toggle done / reopen (`boardCore.editCard({ done })`) |
| | `c` / `t` / `n` | Add comment (1-line prompt) / edit tags / new card |
| | `Space` | Toggle focused subtask (`setSubtaskDoneMatching`, detail view) |
| | `o` | Copy web card link (OSC 52) or open in browser |
| | `e` | Suspend TTY and edit `card.md` in `$EDITOR` (no homegrown editor) |
| **Decisions** | `y` | Accept recommended option (posts `Decision` comment + untags) |
| | `1`–`9` | Pick option N (overrides view-jump; `Tab` still leaves Decisions) |
| | `a` | Type free-text answer or option + note |

---

## 6. Implementation plan

### Phase 1 — MVP (live board + Todo/Review view in a Rex side pane)

1. **Terminal runtime & diffing screen buffer**
   - *Files:* `cli/tui/term.ts`, `cli/tui/screen.ts`, `cli/tui/screen.test.ts`
   - *Change:* Raw TTY enter/exit (alt screen, hide cursor, synchronized output, `SIGWINCH`, safe restore on throw/SIGINT), ANSI keypress decoder, pure virtual `Screen` buffer with Unicode display-width clamping and line-diff flushing.
   - *Check:* `deno test -q cli/tui/screen.test.ts` (diff correctness + 60-col truncation/wide-char tests).
   - *Commit:* `tui: add terminal lifecycle and diffing screen buffer`
2. **Multi-board live store & filesystem watcher**
   - *Files:* `cli/tui/store.ts`, `cli/tui/store.test.ts`
   - *Change:* Discover boards (`boardList.ts` + `config.ts`), load via `createBoard(denoFs)` + `boardReload`, watch board dirs with `Deno.watchFs` (75 ms debounce + 30 s fallback), read sync status (`syncState.ts`), persist unread state in `~/.config/riftboard/seen.json` (`src/seen.ts`).
   - *Check:* `deno test -q --allow-read --allow-write --allow-env cli/tui/store.test.ts` (disk write to one card triggers incremental reload without full rescan).
   - *Commit:* `tui: add multi-board live store with Deno.watchFs`
3. **Saved view config & filter engine**
   - *Files:* `cli/tui/views.ts`, `cli/tui/views.test.ts`
   - *Change:* Parse `~/.config/riftboard/tui.toml` (`[[view]]`, `default_view`, zero-config built-in defaults), extend `cli/query.ts` filtering (`anyTags`, `excludeColumns`, `groupBy`), watch `tui.toml` for hot-reload.
   - *Check:* `deno test -q cli/tui/views.test.ts` (TOML parsing, `for-me` / `Review` filtering, malformed-config fallback).
   - *Commit:* `tui: add tui.toml view config and filter engine`
4. **Narrow-pane UI, Board/Review views & read-only card detail**
   - *Files:* `cli/tui/app.ts`, `cli/tui/render.ts`, `cli/tui/app.test.ts`
   - *Change:* Pure state reducer + 60–80 col renderer: tab header with counts & sync badge, grouped card list with unread dots and selected-row metadata, `/` live search, full-pane card detail (wrapped description, subtasks, comments), `?` help overlay.
   - *Check:* `deno test -q cli/tui/app.test.ts` (key-sequence + 60×24 / 80×40 virtual screen snapshots).
   - *Commit:* `tui: add narrow-pane views, live search, and card detail`
5. **CLI wiring, docs & gate verification**
   - *Files:* `cli/riftboard.ts`, `docs/riftboard-cli.md`
   - *Change:* Add `riftboard tui [--view <id>] [--board <slug>] [--views <file>]`, verify `deno task riftboard:compile` embeds zero extra npm deps, document usage.
   - *Check:* `deploy/hal-check.sh -- deploy/ci/gate.sh` + manual live test in a 64-col Rex pane with `riftpipe boards run`.
   - *Commit:* `tui: wire riftboard tui subcommand`

### Phase 2 — Decisions view & agent protocol
- Add `src/decisions.ts` + `src/decisions.test.ts` (pure `## Decision` block & `Decision:` comment parser).
- Add Decisions tab renderer & `y` / `1`–`9` / `a` handlers in `cli/tui/decisions.ts` (comment + auto-untag `#owner-decision`).
- Add `riftboard decisions [--json]` helper for agent/script polling; update the riftboard agent skill and AGENTS.md decision workflow; retire `~/.pi/agent/decisions/*.md` + watcher.

### Phase 3 — Quick actions & `$EDITOR` handoff
- Wire mutations through `boardCore` + `cliEventLogger`: `c` (comment), `Space` (subtask tick via `setSubtaskDoneMatching`), `[`/`]`/`m` (move), `x` (done/reopen), `t` (tag/untag), `n` (create), `o` (OSC 52 link copy / browser open), `e` (`$EDITOR` on `card.md` and `tui.toml`).

### Phase 4 — Release & 1-week dogfood
- Update `.github/workflows/release.yml` (add `--allow-run` if `$EDITOR`/`open` is enabled; keep `--no-config` lean bundle), bump `cli/version.ts` + `CHANGELOG.md`, release on the `riftboard` CLI channel, and run daily in a Rex side pane for one week replacing decision files.

---

## Open questions for the owner

1. **Stack sign-off:** OK to proceed with **Option B (Deno `riftboard tui`)**?
2. **One-key decision safety:** Should `y` / `1`–`9` post immediately (with a toast) or ask `Post option 1? [y/N]` by default?
3. **Subprocess permissions (`$EDITOR` / `open`):** OK to add `--allow-run` to `deno compile` for `e` (`$EDITOR`) and `o` (`open`/`xdg-open`), or keep zero subprocesses (OSC 52 clipboard only) for MVP?
4. **Auto-untag:** Confirm removing `#owner-decision` automatically once the card's last open `## Decision` block is answered.
