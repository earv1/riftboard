# riftboard

A kanban board that syncs live, peer to peer and end-to-end encrypted, between browsers, terminals and
coding agents. No server holds your board. riftboard itself is a thin UI layer on top of
[riftpipe](https://github.com/earv1/riftpipe) — the sync, membership and event logic lives there.

## Why

- One markdown file per card, on your own disk.
- Live P2P sync over riftpipe (iroh), end-to-end encrypted, with access control (open or restricted
  boards, requests/approve).
- A CLI built for coding agents: `riftboard list/show/create/move/comment`.
- History and comments per card.

## Quick start (no Rust needed)

1. Open https://earv1.github.io/riftboard/ and create a board; copy its share link.
2. Install `riftboard-sync` and `riftboard` (https://github.com/earv1/riftboard/releases):
   download the tarball for your machine, check the `.sha256`, put the binary on `PATH`
   (or install `riftboard-sync` from source with `cargo install --path crates/riftboard-sync`).
3. Keep a synced copy on disk — copy the two commands from [`docs/riftboard-cli.md`](docs/riftboard-cli.md)
   §4 verbatim: `riftboard-sync boards join - [--as <slug>]` (paste the link) and `riftboard-sync boards run`.
4. Use it from a terminal or an agent: `riftboard boards`, `riftboard list <board>`,
   `riftboard create <board> --title "First card" --author me` (check flag names against
   `riftboard --help`).

## Terminal UI (`riftboard-tui`)

`riftboard-tui` is a native terminal client designed to stay open in a narrow side pane (e.g. Rex,
60–80 cols) while `riftboard-sync boards run` keeps your boards synced on disk.

- **Install:** download `riftboard-tui-<target>.tar.gz` (and verify `.sha256`) from
  [Releases](https://github.com/earv1/riftboard/releases), extract it, and put `riftboard-tui` on `PATH`.
- **Views:** ships with four default saved views — **Todo/Review**, **Decisions**, **Board**, and
  **All** — customizable via `~/.config/riftboard/tui.toml` (press `E` inside the TUI to edit it).
- **Decisions & quick actions:** answer open `## Decision` blocks in one key (`y` recommended,
  `1`–`9` numbered option, `a` free-text, `u` undo within 10 s); manage cards with `c` (comment),
  `Space` (done), `Tab` (subtasks), `[`/`]`/`m` (move column), `x` (archive), `t` (tags), `n` (new),
  `o`/`O` (copy/open card link), and `e` (`$EDITOR` on `card.md`).
- **Single-board lock:** pass `--only-board <slug>` (or `--board <slug> --only`) to lock either the
  board pane or `--decisions` pane strictly to one board with no cross-board pills or switching.
- **Non-TTY listing:** run `riftboard-tui decisions [--json]` to inspect open decisions across
  boards from scripts or agents.

See [`docs/tui-design.md`](docs/tui-design.md) for the full architecture, keymap, and `tui.toml`
format.

## How it compares

| | riftboard | Backlog.md | beads | vibe-kanban |
|---|---|---|---|---|
| Storage | markdown files per card on each device | markdown files per task in your repo | Dolt DB in `.beads/` | app database |
| Sync | live P2P, E2E encrypted | through git commits | through git commits | none (one machine) |
| Web board | yes (static app, any browser) | local web UI | no | yes |
| Agents | CLI (`riftboard`) | CLI + MCP | CLI + MCP | runs agents in worktrees |
| Access control | open/restricted boards, requests, approve | git permissions | git permissions | — |
| License | AGPL-3.0-only | MIT | MIT | Apache-2.0 |

riftboard tracks work; it doesn't run agents (vibe-kanban does).

## Self-hosting

The release's `riftboard-web.tar.gz` is a static site; a `config.json` with `{"newBoards": false}` next
to it makes it join-only (see [Join-only sites](#join-only-sites) below). An always-on peer for a board
is `riftboard-sync boards run`; see [`deploy/riftboard.Dockerfile`](deploy/riftboard.Dockerfile) for one way
to package it.

## Built on riftpipe

riftboard is a kanban app built on top of [riftpipe](https://github.com/earv1/riftpipe), the
peer-to-peer, end-to-end encrypted sync engine — see [docs/riftpipe.md](docs/riftpipe.md).

## The board is just files

```
board/
  board.md                       # columns (one per "- " line) + board title
  tickets/
    <id>/
      card.md                    # "# Title" + markdown description
      row.toml                   # column, position, done — a row, merged per field
      comments/<ts>__<author>.md  # one file per comment
      attachments/*              # uploaded files; a .png tile-merges (64×64 tiles),
                                 # other binaries are last-writer-wins
      canvas/<writer>.md         # the card's sketch: one stroke log per page session
  events/<device-id>.jsonl       # append-only event log, one file per device
```

### Change-event log (history)

Every mutation appends a line to `events/<device-id>.jsonl`. The trick: each
device writes its **own** file (named by its signing device id), so two peers
never touch the same file — the log merges across machines with **zero
conflicts**. Past 16 KiB the active file rotates into immutable
`events/<device-id>.NNNNNN.jsonl` segments. Board files stay the source of
truth; this is a purely additive trail. The log is a generic riftpipe-web
primitive (`logEvent`/`readEvents`, live `riftpipe:event`): the library records
remote merges and auth transitions, and `board.ts` logs `card.create`/`move`/
`check`/`edit` (one per settled edit) and `comment.add` via `src/events.ts`.
It's rendered as the **Activity** panel (topbar button) and each card's
**History** in the card view (`ActivityPanel.tsx`, `historyStore.ts`,
pure helpers in `history.ts`); on a claimed board it's sealed like content.

Why split prose (`card.md`) from structure (`row.toml`): they sync differently
under riftpipe — prose merges (text CRDT), scalars are a **row** that merges per
field (concurrent edits to different fields of one card both survive; DESIGN.md
§17.8). Boards from before rows keep a `meta.toml`; it's still read and migrated
on the card's first patch. Query the rows natively:

```sh
riftpipe query board tickets --where column=Todo --sort position   # JSON lines
```
See the planning & design docs in [`docs/`](docs/planned.md).

### Done follows the column

A card is done when it sits in the board's Done column: the column named
"Done" (any case), else the last column. There is no done checkbox. Moving a
card into that column (drag, `riftboard move`/`done`, `create --column`) writes
`done = true` to its `row.toml`, and moving it out writes `done = false`, so
older peers and row queries (`--where done=true`) agree; the app and
`riftboard` read done from the column, so a card whose stored flag disagrees
(written by an older version) shows by its column and isn't rewritten.
"Archive done cards" in the Done column moves its cards to the board's archive ("Archive (N)" opens it; a card there opens read-only, also from its link; Reopen brings one back).

### Subtasks and staleness

Subtasks are GitHub-style task items in a card's description (`- [ ] item` /
`- [x] item`), conventionally under a `## Subtasks` heading; every task item
in the description counts (none inside code). The card view renders them as
checkboxes: a writer ticks one and only that line of the description changes.
The tick is applied to the description as stored when it's written (the item
found by its number and text in the text the writer saw), the way
`riftboard subtask done` applies one, so an edit that synced in meanwhile, or
a tick still being written, is kept. A tile
shows the progress (a thin bar and `3/7`), and so does the Subtasks heading in
the card view. `riftboard subtask` lists, adds, ticks and unticks them
([docs/riftboard-cli.md](docs/riftboard-cli.md)).

A tile in any column but Done shows how long since the card last changed
(`5d`) once that's more than 2 days, more strongly after 7. "Last changed" is
the card's newest event in the board's synced history (create, edit, move,
comment, tag, attachment; from any peer or `riftboard`); a card with no events
shows none.

### Tags

A tag is a row field: `tag-<name> = true` in `row.toml`; removing a tag deletes
the field. Each tag is its own per-field register (riftpipe rows), so
concurrent tag edits on one card never clobber each other unless they touch
the very same tag, which resolves last-writer-wins. `ungroomed` is a reserved
tag: `riftboard create` adds it unless you pass `--groomed`; cards made in the
web UI start with none. Groom a card — remove `ungroomed` — from the card view's
**Mark groomed** button or `riftboard edit … --groomed`.

## Boards (one tree per board)

```
<board>/                # one synced tree = one board (e.g. ~/boards/<slug>/)
  riftpipe-board.toml   # synced board name (`name = "..."`)
  board.md              # columns + board title (follows riftpipe-board.toml), optional `repo: owner/name`
  tickets/              # cards (card.md, row.toml, comments/, attachments/, canvas/)
  archive/              # archived cards, same layout as tickets/ (the Done column's "Archive done cards")
  events/               # board history (<device>.jsonl)
```

Each board is its own riftpipe tree (its own link, topic, trust log, and keys).
Every device keeps a **local, never-synced board list** mapping a local slug
to the board:

- **Browser:** stored in `riftpipe-secrets` (IndexedDB, sealed under a
  non-extractable WebCrypto key); OPFS holds each board under `.boards/<topic>/`.
  One tab holds **one live board** at a time: the topbar **switcher** (`?b=<slug>`)
  reconnects to the selected board, **New board** founds a board (keeping the
  browser's iroh identity), and **Add board** joins a link. No param (or
  `?view=all`) opens the **All view**, which unions every listed board's columns
  by exact name, gives each card a coloured board chip, and shows other boards'
  local OPFS copies **read-only** (clicking a card switches to that board and
  opens it). **Rename** updates both `riftpipe-board.toml` and `board.md`'s `# Title`.
- **Native:** `~/.config/riftpipe/boards.toml` (0600, managed by
  `riftboard-sync boards host|join|list|link|remove|run|status`), defaulting to
  `~/boards/<slug>/`, with secrets sealed under a device master key in the OS
  keychain or `<config>/keys/master`. `riftboard-sync boards run` syncs every listed
  board in one process (one OS thread per board).

**The address bar never shows a board's link** (its secret). A link arriving in
the hash — a first join, an invite from **Share** — is stored on the board list
(a newer link for a board already listed replaces its stored one, unless this
device hosts it) and then dropped from the URL (`history.replaceState`); the URL names the board by
its slug, `?b=<slug>`, and a reload opens it from the list, so the address bar's link opens the board only on
devices that already have it. (The `?transport=ws`
bridge mode keeps its signaling room in the hash: it has no list.)

**Invite links** (riftpipe's expiring invite links, riftpipe `docs/planned/invite-links.md`): **Share → Copy invite
link** gives `?b=<slug>#inv1.…`, keeping only the URL's `?discovery=` / `?pkarr=` (how to find the board's peers;
card links keep them too). The fragment is a random invite key, never the board's link. An invite works for 24
hours, and the owner approves each use. Someone who opens it sees a safety code and "Waiting for the owner…";
every owner device that has the board open shows "*name* wants access" with the same code and **Approve** /
**Deny**. Approve sends the board's link sealed to the requester's device, and its page opens the board (and the
link's card), with "Approved by *name*". A device that already has the board opens it straight away. The Share
dialog lists the board's live invites with their time left; the maker, an Admin, or anyone on an unclaimed
board can **Revoke** one. A device reuses its own live invite while it has more than 12 hours left, so the card
links it copies in that time share one invite, and revoking it ends all of them. Only devices that can edit the
board can make invites. The owner has to have the board open in a browser to approve: the CLI
(`riftboard-sync boards run`) doesn't answer invites yet. Old links that carry the board's link
(`?b=<slug>#<link>`) still join without approval.

**Card links:** the open card is in the URL too, so the address bar is a link
straight to it — `?b=<slug>&card=<card id>`, the id as the CLI shows it
(`tk_` + 8 hex; a new card's id is drawn again if the board has a card with it
— in the web app, also if it had one that was deleted; the CLI doesn't see
deleted cards, so it could reuse one's id, a 1-in-2³² chance), e.g. `?b=riftpipe&card=tk_3f9a01c2`. The card pop-up's **Copy link**
copies an invite link that opens the card, `?b=<slug>&card=<card id>#inv1.…`
(on a board this device can't edit, or a card of another board in the All view,
the name-only link below instead). The name-only card link is that link with the board's fingerprint added —
`?b=<slug>&fp=<fingerprint>&card=<card id>`, the fingerprint being the first 8
hex of the board's topic, which riftpipe's logs name it by — and
`riftboard link <board> <id>` prints the same when the board's `.riftpipe-sync/`
directory contains exactly one topic directory. The CLI omits `fp` if there are
no topic directories, several, or `.riftpipe-sync/` can't be read. The link holds
no secret: it opens the card on a device that already has a unique fingerprint
match, even if the sender's slug isn't valid in the browser. The address bar
then names the board by the local slug. On a device without the board it says
"You don't have board <slug> on this device." — creating nothing — or, when that
device has another board under the link's slug, "You don't have this link's
board on this device: your board <slug> is a different one." Either way it goes on: "This link only names the
board, so it opens only on devices that already have it. Ask the owner for the invite link (Share → **Copy
invite link**) and paste it here:", with a box that opens the pasted invite (the same goes for a board link,
`?b=<slug>`, copied from someone's address bar). If several local
boards share the fingerprint, no card opens: the message names the candidates
so you can choose from the board list, where the candidates are labeled with
their slugs. A link without `fp=` (an older one)
finds the board by slug. If `fp` is present, it must appear once and be exactly
eight lowercase hex characters; otherwise the app rejects the link. Native
bridge links must omit `fp` because a bridge room has no board fingerprint.
In the All
view, which names no board, the card carries its board: `?view=all&card=<slug>/<card id>` (written `%2F`).
Opening a card is a new history entry, so **Back** closes it; closing it, or
switching to another card, rewrites the entry. A link opens its card once the
board lists it — on a fresh tab, after the cards sync in. A card the board
doesn't have (deleted, or not synced) just leaves the board showing; a `card`
naming another board is dropped from the URL.

**Artifact links:** in a card's rendered description and comments, a card id
(`tk_` + 8 hex) links to that card on the same board, opening it in place (same
tab, no reload). When `board.md` names the board's GitHub repo with a
`repo: owner/name` line, `PR #123` and commit hashes (7–40 hex) on a line
starting `Code:` link to GitHub. None of these link inside code spans or
blocks. Older versions ignore the `repo:` line (only `- ` lines are columns).

Cards have no 👍 vote button any more (the Activity log covers it): a board's
`votes.wal` from an older version stays in the tree, still syncs, and nothing
reads it.

An agent working on board `X` works inside `~/boards/X/` (or wherever `boards.toml`
points it) — query it directly (`riftpipe query ~/boards/X tickets --where column=Todo`)
or use [`riftboard`](docs/riftboard-cli.md), the agent CLI (`riftboard boards`,
`riftboard list X`, `riftboard rename X --name "…"`).

### Join-only sites

A host can serve a `config.json` next to `index.html`; the app reads it once at startup. `{"newBoards": false}`
makes the site join-only: no **New board** button, and a browser with no boards and no link sees "Open a board
link" (paste an invite) instead of the first-board form. Board links (`?b=…#<link>`), card links and the boards
already on the device open as before. A missing or invalid `config.json` (local dev, the e2e preview, GitHub Pages)
changes nothing. hal's image ships one (`deploy/riftboard.Dockerfile`), so riftboard.example.com is join-only.

This is UX, not a security boundary: anyone can serve the same open bundle without the file, or start a board
elsewhere. What protects a board is its access (restricted: only approved devices read or write it) and hal
hosting only the boards an admin listed in its `boards.toml`.

## Run it

One script drives everything (rebuilds the wasm payload only when Rust
sources changed, and handles the macOS wasm-clang setup):

```sh
./run.sh            # dev server → http://localhost:5173 (API runs in-page)
./run.sh build      # static bundle (wasm + vite) → dist/
./run.sh serve      # build + host dist/ via `riftpipe serve` → :8080
./run.sh demo       # two-browser convergence demo
./run.sh mesh       # three-browser gossip-mesh demo

WASM=force ./run.sh # rebuild the wasm even if fresh · WASM=skip to never
PORT=9090 ./run.sh serve
```

(Manually, that's `(cd wasm && wasm-pack build --target web)` + `deno task
dev|build`; production hosting is any static host / GitHub Pages.)

## Two-browser demo

Open the app, share the link in the header (it carries the iroh ticket), and
open it in a second browser/machine — both converge over the gossip mesh, no
server anywhere. Scripted versions live in [`e2e/`](e2e/)
(`run-iroh.sh`, `run-iroh-mesh.sh` for three browsers).

## Removing a device

An Admin removes a device with "Remove" next to it in the board's member list. Card
text the removed device wrote after that — and that still reached a member — is
undone everywhere by the removing device. "After" is measured against what the
removing device holds, so **let the board sync before you remove a device**: its
card edits the removing device hasn't received yet are undone too, even ones
made before the removal. The member list warns while the browser isn't
connected to any peer. Details and caveats: SECURITY.md, "Late edits from a
revoked device".

## Bring it to disk (vim, scripts, native tools)

```sh
riftboard-sync boards join - --as myboard                    # paste the link + Enter; adds it to ~/.config/riftpipe/boards.toml
                                                       # (a link argument also works, but shows in ps / shell history)
riftboard-sync boards run                                    # keep every listed board synced
# or one-off: riftpipe connect <connection-id> ~/boards/myboard
$EDITOR ~/boards/myboard/tickets/<id>/card.md          # edit; it converges back to the browser
riftpipe query ~/boards/myboard tickets --sort position   # the ticket rows as JSON lines
```
`riftpipe share ./board` / `join <ticket> ./board` similarly keep two on-disk
copies converged (folder mode) — the board is just files either way.

## Status
Vertical slice: columns, add card, move (←/→), toggle done, live refresh —
running fully in-browser (wasm + OPFS + gossip mesh), deployed on GitHub Pages.
Comments, card attachments (upload/preview/download/delete; concurrent edits to
different tiles of a `.png` both survive), a collaborative per-card sketch
(pen, colour, width, eraser, undo, live peer strokes, PNG export / save to the
card) and a history view are in; drag-and-drop is next
([`docs/planned.md`](docs/planned.md)).

**Card view**: the modal; markdown rendered (code highlighted); `![](attachments/<file>)`
shows the card's own images; Edit is the plain textarea; `riftboard attach`.

**Themes**: a topbar switcher (System, Classic + 6 palettes from unseen), saved per device,
all passing WCAG 2.2 AA contrast (`themes.test.ts`).

## License

riftboard is `AGPL-3.0-only` ([LICENSE](LICENSE)); the vendored `vendor/riftpipe/rows.ts` is
`MIT OR Apache-2.0`.
