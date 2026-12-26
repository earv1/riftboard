// riftboard — the kanban CLI for coding agents. Reads and writes LOCAL board dirs (the ones
// `riftboard-sync boards run` keeps in sync); never talks to a server. Same domain code as the web app
// (src/boardCore.ts), so it writes the exact files the browser writes.
import { createBoard } from "../src/boardCore.ts";
import { BOARD_NAME_FILE } from "../src/boardName.ts";
import { cleanTags, normalizeTag, UNGROOMED } from "../src/tags.ts";
import { cleanAssignee, EVERYONE } from "../src/assignee.ts";
import { appendSection, type Card, rowProblemText } from "../src/boardFormat.ts";
import { appendImageLink, isInlineImageName } from "../src/attachments.ts";
import { addSubtask, findSubtask, parseSubtasks, setSubtaskDone } from "../src/cardDetail/subtasks.ts";
import { type CardRow, cardJson, filterCards, formatCardLine, type Filter, sortCards, type SortBy } from "./query.ts";
import { cliEventLogger, deviceIdFor, installId, withFileLock } from "./cliEvents.ts";
import { denoFs } from "./denoFs.ts";
import { capturedFs, type CapturedBoardFs } from "./capturedFs.ts";
import { riftboardCaptureConfig } from "../src/captureConfig.ts";
import { DEFAULT_WEB_URL, resolveConfig } from "./config.ts";
import { VERSION } from "./version.ts";
import { cardShareLink } from "../src/projects.ts";
import { boardFingerprint } from "../src/boardList/boardList.ts";
import { boardTopic } from "./boardTopic.ts";
import { boardListPath, parseBoardList, riftpipeConfigDir } from "./boardList.ts";
import { describeSync, readSyncInputs, type SyncReport, syncJson, syncLine, syncSummary } from "./syncState.ts";
import { replaceBoardColumns } from "../src/columnEdit.ts";
import {
  decisionJson,
  ensureNeedsDecisionColumn,
  formatDecisionAnswerOption,
  formatDecisionAnswerText,
  isNeedsDecisionColumn,
  listDecisions,
  loadDecision,
  NEEDS_DECISION_COLUMN,
  newDecisionId,
  openLegacyDecisionBlocks,
  parseDecisionKind,
  renderDecisionMd,
  renderDecisionMeta,
  shouldAutoReturnTicket,
  writeDecisionAnswer,
  writeDecisionFiles,
  type DecisionMeta,
} from "./decisions.ts";

export interface Io {
  env: Record<string, string | undefined>;
  out(s: string): void; // one line, no trailing newline needed
  err(s: string): void;
  readStdin(): Promise<string>;
  readFile(path: string): Promise<string>;
  readBytes(path: string): Promise<Uint8Array>;
  readConfig(path: string): string | null;
}

const USAGE = `riftboard — kanban CLI for coding agents (works on local, riftpipe-synced board dirs)

usage: riftboard [--dir <boards>] [--author <name>] [--json] <command> …

read:
  boards                                  the boards on this device, by name, with their sync state
  list [<board>…|--all] [filters] [--sort board|position|updated|title] [--desc] [--limit N]
       filters (all combine): --column C (repeat = any of)  --tag T / --no-tag T (repeat = all of)
                              --column Unknown: cards whose row.toml doesn't place them on the board (edit --column fixes one)
                              --open | --done (--done adds archived cards)   --groomed (= --no-tag ungroomed) | --ungroomed
                              --assignee NAME (repeat = any of; exact name, e.g. a board name or ${EVERYONE})
  show <board> <id>                       a card with its description and comments (an archived one too)
  subtask <board> <id>                    the card's subtasks (task items - [ ] / - [x]), numbered
  link <board> <id>                       the card's link in the web app (names the board by slug and fingerprint; opens on devices that have the board; holds no secret)
write (need --author / RIFTBOARD_AUTHOR; each ends with one line on stderr: "sync: connected …" or "saved here; not synced yet: <why>"):
  create <board> --title T [--column C] [--description D | --description-file F | --description-stdin]
         [--add-tag T]… [--groomed] [--assign NAME]   new card; tagged #ungroomed unless --groomed
  edit <board> <id> [--title T] [--description D | --description-file F | --description-stdin]
         [--append TEXT | --append-file F | --append-stdin] [--section HEADING]
         [--add-tag T]… [--remove-tag T]… [--groomed | --ungroomed] [--column C] [--done | --open]
         [--assign NAME | --unassign]
       assign: one assignee per card, any name — a board on this device (the project), ${EVERYONE}, or a session name
  move <board> <id> <column>
  done <board> <id>     reopen <board> <id>   move into the Done column / from it (or from the archive) to the first other column
  tag <board> <id> <tag>…     untag <board> <id> <tag>…
  comment <board> <id> (<text> | --file F | --stdin)
  subtask <board> <id> add <text>         add an open subtask at the end of the description's ## Subtasks (made if missing)
  subtask <board> <id> done|undo <n|text> tick / untick subtask n (1-based) or the one whose text matches
  attach <board> <id> <file> [--name N] [--no-link]   copy a file into the card's attachments; an image (png/jpg/gif/webp) is also shown at the end of the description
  rename <board> --name N                 change a board's name (synced: every device sees it)
  archive <board> [<id>]                  move every card in the Done column (or just <id>, which must be done) to the board's archive
  decision create <board> --title T [--kind decision|question] [--ticket tk_...] [--no-move]
           [--body B | --body-file F | --body-stdin] [--option O]… [--recommended N]
  decision list <board> [--open | --answered | --all] [--kind decision|question] [--ticket tk_...]
  decision show <board> <dc_id>
  decision answer <board> <dc_id> ["<answer>"] [--option N]
  decision migrate <board> [--dry-run]
  riftboard --version             print the version

dir:    the folder holding one folder per board: --dir, else $RIFTBOARD_DIR, else \`dir\` in ~/.config/riftboard/config.toml, else ~/boards. Boards on riftpipe's list (~/.config/riftpipe/boards.toml) are found wherever they live.
author: --author, else $RIFTBOARD_AUTHOR, else \`author\` in the config file
web:    the web app links open on: $RIFTBOARD_WEB_URL, else \`web_url\` in the config file, else ${DEFAULT_WEB_URL}`;

function printUsage(out: (s: string) => void): void {
  for (const line of USAGE.split("\n")) out(line);
}

interface Flags {
  dir?: string;
  author?: string;
  columns?: string;
  sort?: string;
  limit?: string;
  title?: string;
  name?: string;
  description?: string;
  descriptionFile?: string;
  append?: string;
  appendFile?: string;
  section?: string;
  file?: string;
  column: string[];
  tag: string[];
  noTag: string[];
  addTag: string[];
  removeTag: string[];
  assign?: string;
  assignee: string[];
  unassign: boolean;
  json: boolean;
  all: boolean;
  done: boolean;
  open: boolean;
  groomed: boolean;
  ungroomed: boolean;
  desc: boolean;
  descriptionStdin: boolean;
  appendStdin: boolean;
  stdin: boolean;
  noLink: boolean;
  help: boolean;
  version: boolean;
  kind?: string;
  ticket?: string;
  noMove: boolean;
  body?: string;
  bodyFile?: string;
  bodyStdin: boolean;
  option: string[];
  recommended?: string;
  answered: boolean;
  dryRun: boolean;
}

const FLAG_KEY: Record<string, keyof Flags> = {
  dir: "dir",
  author: "author",
  column: "column",
  columns: "columns",
  tag: "tag",
  "no-tag": "noTag",
  sort: "sort",
  limit: "limit",
  title: "title",
  name: "name",
  description: "description",
  "description-file": "descriptionFile",
  append: "append",
  "append-file": "appendFile",
  section: "section",
  "add-tag": "addTag",
  "remove-tag": "removeTag",
  assign: "assign",
  assignee: "assignee",
  unassign: "unassign",
  file: "file",
  json: "json",
  all: "all",
  done: "done",
  open: "open",
  groomed: "groomed",
  ungroomed: "ungroomed",
  desc: "desc",
  "description-stdin": "descriptionStdin",
  "append-stdin": "appendStdin",
  stdin: "stdin",
  "no-link": "noLink",
  help: "help",
  version: "version",
  kind: "kind",
  ticket: "ticket",
  "no-move": "noMove",
  body: "body",
  "body-file": "bodyFile",
  "body-stdin": "bodyStdin",
  option: "option",
  recommended: "recommended",
  answered: "answered",
  "dry-run": "dryRun",
};
const REPEATABLE_FLAGS = new Set(["column", "tag", "no-tag", "add-tag", "remove-tag", "assignee", "option"]);
const VALUE_FLAGS = new Set([
  "dir",
  "author",
  "column",
  "columns",
  "tag",
  "no-tag",
  "sort",
  "limit",
  "title",
  "name",
  "description",
  "description-file",
  "append",
  "append-file",
  "section",
  "add-tag",
  "remove-tag",
  "assign",
  "assignee",
  "file",
  "kind",
  "ticket",
  "body",
  "body-file",
  "option",
  "recommended",
]);
const BOOL_FLAGS = new Set([
  "json",
  "all",
  "done",
  "open",
  "groomed",
  "ungroomed",
  "unassign",
  "desc",
  "description-stdin",
  "append-stdin",
  "stdin",
  "no-link",
  "help",
  "version",
  "no-move",
  "body-stdin",
  "answered",
  "dry-run",
]);

function newFlags(): Flags {
  return {
    column: [],
    tag: [],
    noTag: [],
    addTag: [],
    removeTag: [],
    assignee: [],
    unassign: false,
    json: false,
    all: false,
    done: false,
    open: false,
    groomed: false,
    ungroomed: false,
    desc: false,
    descriptionStdin: false,
    appendStdin: false,
    stdin: false,
    noLink: false,
    help: false,
    version: false,
    noMove: false,
    bodyStdin: false,
    option: [],
    answered: false,
    dryRun: false,
  };
}

/** `argv` split into flags and positional args, or a usage error message. */
function parseArgs(argv: string[]): { flags: Flags; positional: string[] } | { usageError: string } {
  const flags = newFlags();
  const positional: string[] = [];
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    if (!a.startsWith("--")) {
      positional.push(a);
      continue;
    }
    const name = a.slice(2);
    if (VALUE_FLAGS.has(name)) {
      const v = argv[++i];
      if (v === undefined) return { usageError: `--${name} needs a value` };
      const key = FLAG_KEY[name];
      if (REPEATABLE_FLAGS.has(name)) (flags[key] as string[]).push(v);
      else (flags as unknown as Record<string, string>)[key] = v;
    } else if (BOOL_FLAGS.has(name)) {
      (flags as unknown as Record<string, boolean>)[FLAG_KEY[name]] = true;
    } else {
      return { usageError: `unknown flag --${name}` };
    }
  }
  return { flags, positional };
}

class UsageError extends Error {}

/** Commands that write a board (`rest[0]` is the board); each ends with a sync line on stderr.
 *  `subtask` writes only with an action. */
const WRITE_COMMANDS = new Set(["create", "edit", "move", "done", "reopen", "tag", "untag", "comment", "attach", "rename", "archive"]);
function isWrite(command: string, rest: string[], flags: Flags): boolean {
  if (WRITE_COMMANDS.has(command)) return true;
  if (command === "subtask" && rest[2] !== undefined) return true;
  if (command === "decision") {
    const sub = rest[0];
    if (sub === "create" || sub === "answer") return true;
    if (sub === "migrate" && !flags.dryRun) return true;
  }
  return false;
}

type Board = ReturnType<typeof createBoard>;
type Fs = ReturnType<typeof denoFs>;

/** Card `id`'s mtime-derived `updated` (ISO): the newest of its card.md and row.toml, or `null` if
 *  neither has one. An archived card (`dir` "archive") counts its late tickets/<id>/ files too. */
async function cardUpdated(bfs: Fs, id: string, dir: "tickets" | "archive" = "tickets"): Promise<string | null> {
  const dirs = dir === "archive" ? ["archive", "tickets"] : ["tickets"];
  const vals: number[] = [];
  for (const d of dirs) {
    for (const f of ["card.md", "row.toml"]) {
      const t = await bfs.mtime(`${d}/${id}/${f}`);
      if (t !== null) vals.push(t);
    }
  }
  return vals.length === 0 ? null : new Date(Math.max(...vals)).toISOString();
}

export async function run(argv: string[], io: Io): Promise<number> {
  const parsed = parseArgs(argv);
  if ("usageError" in parsed) {
    io.err(`riftboard: ${parsed.usageError}`);
    printUsage(io.err);
    return 2;
  }
  const { flags, positional } = parsed;
  if (flags.help) {
    printUsage(io.out);
    return 0;
  }
  if (flags.version) {
    io.out(`riftboard ${VERSION}`);
    return 0;
  }
  const [command, ...rest] = positional;
  if (!command) {
    printUsage(io.err);
    return 2;
  }

  const resolved = resolveConfig({ dir: flags.dir, author: flags.author }, io.env, io.readConfig);
  const listEntries = parseBoardList(io.readConfig(boardListPath(io.env)) ?? "");
  const listBySlug = new Map(listEntries.map((e) => [e.slug, e]));
  let dirExists = false;
  try {
    dirExists = (await Deno.stat(resolved.dir)).isDirectory;
  } catch {
    dirExists = false;
  }
  if (!dirExists && listEntries.length === 0) {
    io.err(
      `riftboard: ${resolved.dir} doesn't exist — add a board first (riftboard-sync boards host|join, then riftboard-sync boards run; see docs/riftboard-cli.md)`,
    );
    return 1;
  }

  const isBoardDir = async (dir: string): Promise<boolean> => {
    for (const f of ["board.md", BOARD_NAME_FILE]) {
      try {
        if ((await Deno.stat(`${dir}/${f}`)).isFile) return true;
      } catch { /* absent */ }
    }
    return false;
  };

  let cachedBoards: { slug: string; dir: string }[] | null = null;
  const knownBoards = async (): Promise<{ slug: string; dir: string }[]> => {
    if (cachedBoards) return cachedBoards;
    const bySlug = new Map<string, string>();
    if (dirExists) {
      for await (const entry of Deno.readDir(resolved.dir)) {
        if (!entry.isDirectory || entry.name.startsWith(".")) continue;
        const sub = `${resolved.dir}/${entry.name}`;
        if (await isBoardDir(sub)) bySlug.set(entry.name, sub);
      }
    }
    for (const e of listEntries) bySlug.set(e.slug, e.dir);
    cachedBoards = [...bySlug.entries()]
      .sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0))
      .map(([slug, dir]) => ({ slug, dir }));
    return cachedBoards;
  };

  const dirOf = (slug: string): string => {
    const found = cachedBoards?.find((b) => b.slug === slug) ?? listBySlug.get(slug);
    return found ? found.dir : `${resolved.dir}/${slug}`;
  };

  const fsCache = new Map<string, Fs>();
  const fsOf = (slug: string): Fs => {
    let f = fsCache.get(slug);
    if (!f) {
      f = denoFs(dirOf(slug));
      fsCache.set(slug, f);
    }
    return f;
  };
  const author = resolved.author;
  const needAuthor = (): string => {
    if (!author) throw new Error("set --author, RIFTBOARD_AUTHOR or author in the config — writes are attributed");
    return author;
  };
  let cachedDevice: string | null = null;
  const loggerCache = new Map<string, ReturnType<typeof cliEventLogger>>();
  const logEvent = async (kind: string, data: Record<string, unknown>, slug: string): Promise<void> => {
    const auth = needAuthor();
    let logger = loggerCache.get(slug);
    if (!logger) {
      cachedDevice ??= await deviceIdFor(auth, await installId(io.env));
      const d = dirOf(slug);
      logger = cliEventLogger(fsOf(slug), cachedDevice, auth, (rel, fn) => withFileLock(`${d}/${rel}`, fn));
      loggerCache.set(slug, logger);
    }
    await logger(kind, data, "");
  };
  const captureConfig = riftboardCaptureConfig({ cardSettleMs: 0, cardMaxWaitMs: 0 });
  const capturedCache = new Map<string, CapturedBoardFs>();
  const capturedFsOf = (slug: string): CapturedBoardFs => {
    let f = capturedCache.get(slug);
    if (!f) {
      f = capturedFs(fsOf(slug), { project: slug, config: captureConfig, logEvent });
      capturedCache.set(slug, f);
    }
    return f;
  };
  const board = createBoard({
    fsOf: capturedFsOf,
    withBatch: (project, fn) => capturedFsOf(project).withBatch(fn),
    flushCapture: async (project) => {
      if (project !== undefined) {
        await capturedCache.get(project)?.flushCapture();
      } else {
        for (const f of capturedCache.values()) await f.flushCapture();
      }
    },
  });

  /** `slug`'s sync state at `now` (unix s), from the files riftpipe leaves (syncState.ts). */
  const syncReport = async (slug: string, now: number): Promise<SyncReport> =>
    describeSync(await readSyncInputs({ board: slug, boardDir: dirOf(slug), listed: listBySlug.has(slug), cfgDir: riftpipeConfigDir(io.env), now }));

  /** `name` checked against the known boards, else throws. */
  const checkBoard = async (name: string): Promise<string> => {
    const slugs = (await knownBoards()).map((b) => b.slug);
    if (!slugs.includes(name)) throw new Error(`no board “${name}” on this device (riftboard boards lists them)`);
    return name;
  };

  /** The assignee `--assign` / `--unassign` ask for: a cleaned name, null (`--unassign`), or
   *  undefined (neither). Throws on both, an empty `--assign` or a bad name. */
  const assignFlag = (): string | null | undefined => {
    if (flags.assign !== undefined && flags.unassign) throw new UsageError("--assign and --unassign can't both be given");
    if (flags.unassign) return null;
    if (flags.assign === undefined) return undefined;
    const name = cleanAssignee(flags.assign);
    if (name === null) throw new UsageError("--assign needs a name (--unassign clears the assignee)");
    return name;
  };

  /** Every card of `boards`, as `CardRow`s, plus each board's column order. `includeArchived` adds
   *  each board's archived cards too (`archived: true`, `updated` from `archive/<id>/`). */
  const loadRows = async (boards: string[], includeArchived: boolean): Promise<{ rows: CardRow[]; columnOrder: Record<string, string[]> }> => {
    const rows: CardRow[] = [];
    const columnOrder: Record<string, string[]> = {};
    for (const p of boards) {
      const b = await board.getBoard(p);
      columnOrder[p] = b.columns;
      for (const card of b.cards) rows.push({ ...card, project: p, updated: await cardUpdated(fsOf(p), card.id) });
      if (includeArchived) {
        for (const a of await board.listArchive(p)) {
          rows.push({ ...a, project: p, archived: true, updated: await cardUpdated(fsOf(p), a.id, "archive") });
        }
      }
    }
    return { rows, columnOrder };
  };

  const card = async (boardSlug: string, id: string) => {
    const detail = await board.getCardDetail(boardSlug, id);
    if (!detail) {
      if (await board.isArchived(boardSlug, id)) {
        throw new Error(`${id} is archived in ${boardSlug} — riftboard reopen ${boardSlug} ${id} brings it back`);
      }
      throw new Error(`no card ${id} in ${boardSlug}`);
    }
    return detail;
  };

  /** Print the result of a write command: `formatCardLine`, or `cardJson` with `--json`. */
  const printCard = async (boardSlug: string, c: Card): Promise<void> => {
    const updated = await cardUpdated(fsOf(boardSlug), c.id);
    const row: CardRow = { ...c, project: boardSlug, updated };
    io.out(flags.json ? JSON.stringify(cardJson(row)) : formatCardLine(row));
  };

  /** Print a card like `show`: its description and comments, or JSON with `--json`. Falls back to
   *  the archive when the card isn't live. */
  const printShow = async (boardSlug: string, id: string): Promise<void> => {
    const live = await board.getCardDetail(boardSlug, id);
    const archived = live === null ? await board.getArchivedCardDetail(boardSlug, id) : null;
    const detail = live ?? archived;
    if (!detail) throw new Error(`no card ${id} in ${boardSlug}`);
    const updated = await cardUpdated(fsOf(boardSlug), id, archived ? "archive" : "tickets");
    if (flags.json) {
      io.out(JSON.stringify({
        ...cardJson({ ...detail, project: boardSlug, updated, archived: archived !== null }),
        ...(archived ? { archivedAt: archived.archivedAt } : {}),
        description: detail.description,
        comments: detail.comments.map((c) => ({ id: c.id, author: c.author, ts: c.ts, text: c.text })),
        attachments: detail.attachments.map((a) => a.name),
      }));
      return;
    }
    io.out(`${boardSlug}/${id}  [${detail.column}]  ${detail.done ? "done" : "open"}` + (archived ? `  archived${archived.archivedAt ? " " + archived.archivedAt : ""}` : ""));
    if (detail.rowProblem !== undefined) {
      io.out(`problem: ${rowProblemText(detail.rowProblem)} (riftboard edit ${boardSlug} ${id} --column <column> puts it on the board)`);
    }
    io.out(`# ${detail.title}`);
    io.out(detail.tags.length ? `tags: ${detail.tags.map((t) => "#" + t).join(" ")}` : "tags: (none)");
    io.out(`assignee: ${detail.assignee ?? "(none)"}`);
    io.out(detail.subtasks.total ? `subtasks: ${detail.subtasks.done}/${detail.subtasks.total}` : "subtasks: (none)");
    io.out(`updated: ${updated ?? "unknown"}`);
    io.out("");
    io.out(detail.description.trim() ? detail.description : "(no description)");
    io.out("");
    io.out(`comments (${detail.comments.length}):`);
    for (const c of detail.comments) {
      const lines = c.text.split("\n");
      io.out(`- ${c.ts} ${c.author}: ${lines[0]}`);
      for (const l of lines.slice(1)) io.out(`  ${l}`);
    }
    if (detail.attachments.length) io.out(`attachments: ${detail.attachments.map((a) => a.name).join(", ")}`);
  };

  // A write command that turned out to change nothing (`archive` with an empty Done column): no sync line.
  let wroteNothing = false;
  try {
    const code = await (async (): Promise<number> => {
      switch (command) {
        case "boards": {
          const now = Math.floor(Date.now() / 1000);
          for (const { slug } of await knownBoards()) {
            const b = await board.getBoard(slug);
            const name = (await board.boardName(slug)) ?? slug;
            const open = b.cards.filter((c) => !c.done).length;
            const sync = await syncReport(slug, now);
            if (flags.json) {
              io.out(JSON.stringify({ board: slug, name, columns: b.columns, cards: b.cards.length, open, archived: b.archived, sync: syncJson(sync) }));
            } else {
              io.out(`${slug.padEnd(20)} ${name}  (${b.cards.length} cards, ${open} open${b.archived > 0 ? `, ${b.archived} archived` : ""})  sync: ${syncSummary(sync, now)}`);
            }
          }
          return 0;
        }
        case "list": {
          if (flags.done && flags.open) throw new UsageError("--done and --open can't both be given");
          const sortBy = flags.sort ?? "board";
          if (!["board", "position", "updated", "title"].includes(sortBy)) throw new UsageError(`invalid --sort "${flags.sort}"`);
          let limit: number | undefined;
          if (flags.limit !== undefined) {
            limit = Number(flags.limit);
            if (!Number.isInteger(limit) || limit < 0) throw new UsageError(`invalid --limit "${flags.limit}"`);
          }
          const assignees = flags.assignee.map((a) => {
            const name = cleanAssignee(a);
            if (name === null) throw new UsageError("--assignee needs a name");
            return name;
          });

          let chosen: string[];
          if (flags.all || rest.length === 0) chosen = (await knownBoards()).map((b) => b.slug);
          else {
            chosen = [];
            for (const p of rest) chosen.push(await checkBoard(p));
          }

          const { rows, columnOrder } = await loadRows(chosen, flags.done);
          const filter: Filter = {
            projects: chosen,
            columns: flags.column,
            tags: [...flags.tag, ...(flags.ungroomed ? ["ungroomed"] : [])].map(normalizeTag),
            noTags: [...flags.noTag, ...(flags.groomed ? ["ungroomed"] : [])].map(normalizeTag),
            done: flags.done ? true : flags.open ? false : null,
            assignees,
          };
          let out = filterCards(rows, filter);
          out = sortCards(out, sortBy as SortBy, flags.desc, columnOrder);
          if (limit !== undefined) out = out.slice(0, limit);
          for (const r of out) io.out(flags.json ? JSON.stringify(cardJson(r)) : formatCardLine(r));
          return 0;
        }
        case "show": {
          const [boardSlug, id] = rest;
          if (!boardSlug || !id) throw new UsageError("show needs <board> <id>");
          await checkBoard(boardSlug);
          await printShow(boardSlug, id);
          return 0;
        }
        case "link": {
          const [boardSlug, id] = rest;
          if (!boardSlug || !id) throw new UsageError("link needs <board> <id>");
          await checkBoard(boardSlug);
          if (!(await board.isArchived(boardSlug, id))) await card(boardSlug, id);
          const topic = await boardTopic(dirOf(boardSlug));
          const fp = topic === null ? null : boardFingerprint(topic);
          let url: string;
          try {
            url = cardShareLink(resolved.webUrl, boardSlug, id, fp);
          } catch {
            throw new Error(`the web app URL "${resolved.webUrl}" isn't a URL (RIFTBOARD_WEB_URL / web_url)`);
          }
          io.out(flags.json ? JSON.stringify({ board: boardSlug, id, url }) : url);
          return 0;
        }
        case "create": {
          const [boardSlug] = rest;
          if (!boardSlug) throw new UsageError("create needs <board>");
          needAuthor();
          const assignee = assignFlag();
          if (assignee === null) throw new UsageError("create takes --assign, not --unassign");
          await checkBoard(boardSlug);
          if (flags.title === undefined) throw new UsageError("create needs --title");
          const descSources = [flags.description !== undefined, flags.descriptionFile !== undefined, flags.descriptionStdin].filter(Boolean).length;
          if (descSources > 1) throw new UsageError("give at most one of --description / --description-file / --description-stdin");
          const description = flags.description !== undefined
            ? flags.description
            : flags.descriptionFile !== undefined
            ? await io.readFile(flags.descriptionFile)
            : flags.descriptionStdin
            ? await io.readStdin()
            : "";
          const b = await board.getBoard(boardSlug);
          const column = flags.column[0];
          if (column !== undefined && !b.columns.includes(column)) {
            throw new Error(`no column “${column}” (columns: ${b.columns.join(", ")})`);
          }
          const tags = flags.groomed ? flags.addTag : [...flags.addTag, UNGROOMED];
          await board.backfillBoardName(boardSlug);
          const created = await board.addCard(boardSlug, column ?? b.columns[0], flags.title, { tags, description, assignee });
          await printCard(boardSlug, created);
          return 0;
        }
        case "move": {
          const [boardSlug, id, column] = rest;
          if (!boardSlug || !id || !column) throw new UsageError("move needs <board> <id> <column>");
          needAuthor();
          await checkBoard(boardSlug);
          await card(boardSlug, id);
          await board.backfillBoardName(boardSlug);
          const moved = await board.moveCard(boardSlug, id, column);
          await printCard(boardSlug, moved);
          return 0;
        }
        case "done":
        case "reopen": {
          const [boardSlug, id] = rest;
          if (!boardSlug || !id) throw new UsageError(`${command} needs <board> <id>`);
          needAuthor();
          await checkBoard(boardSlug);
          if (command === "reopen" && (await board.isArchived(boardSlug, id))) {
            await board.backfillBoardName(boardSlug);
            await printCard(boardSlug, await board.unarchiveCard(boardSlug, id));
            return 0;
          }
          await card(boardSlug, id);
          await board.backfillBoardName(boardSlug);
          // Done follows the column: `done` moves the card into the Done column, `reopen` moves it
          // from there to the first column that isn't Done (a card already open stays where it is).
          const patched = await board.editCard(boardSlug, id, { done: command === "done" });
          await printCard(boardSlug, patched);
          return 0;
        }
        case "tag":
        case "untag": {
          const [boardSlug, id, ...tags] = rest;
          if (!boardSlug || !id || tags.length === 0) throw new UsageError(`${command} needs <board> <id> <tag>…`);
          needAuthor();
          await checkBoard(boardSlug);
          await card(boardSlug, id);
          await board.backfillBoardName(boardSlug);
          const tagged = command === "tag"
            ? await board.setTags(boardSlug, id, tags, [])
            : await board.setTags(boardSlug, id, [], tags);
          await printCard(boardSlug, tagged);
          return 0;
        }
        case "comment": {
          const [boardSlug, id, ...textWords] = rest;
          if (!boardSlug || !id) throw new UsageError("comment needs <board> <id> (<text> | --file F | --stdin)");
          const literal = textWords.join(" ");
          const sources = [literal !== "", flags.file !== undefined, flags.stdin].filter(Boolean).length;
          if (sources > 1) throw new UsageError("give exactly one of <text>, --file, --stdin");
          if (sources === 0) throw new UsageError("comment needs <text>, --file or --stdin");
          const text = literal !== "" ? literal : flags.file !== undefined ? await io.readFile(flags.file) : await io.readStdin();
          const authorName = needAuthor();
          await checkBoard(boardSlug);
          await card(boardSlug, id);
          await board.backfillBoardName(boardSlug);
          await board.addComment(boardSlug, id, text, authorName);
          io.out(`commented on ${boardSlug}/${id}`);
          return 0;
        }
        case "attach": {
          const [boardSlug, id, file] = rest;
          if (!boardSlug || !id || !file) throw new UsageError("attach needs <board> <id> <file>");
          needAuthor();
          await checkBoard(boardSlug);
          await card(boardSlug, id);
          const bytes = await io.readBytes(file);
          await board.backfillBoardName(boardSlug);
          const { name } = await board.addAttachment(boardSlug, id, flags.name ?? file.slice(file.lastIndexOf("/") + 1), bytes);
          const linked = !flags.noLink && isInlineImageName(name);
          if (linked) await board.editCard(boardSlug, id, { description: (cur) => appendImageLink(cur, name) });
          await board.flushCapture();
          if (flags.json) io.out(JSON.stringify({ board: boardSlug, id, attachment: name, linked }));
          else io.out(`attached ${name} to ${boardSlug}/${id}${linked ? " and showed it in the description" : isInlineImageName(name) ? "" : " (not in the description: only png/jpg/gif/webp show inline)"}`);
          return 0;
        }
        case "edit": {
          const [boardSlug, id] = rest;
          if (!boardSlug || !id) throw new UsageError("edit needs <board> <id>");
          const column = flags.column[0];
          const hasChange = flags.title !== undefined || flags.description !== undefined ||
            flags.descriptionFile !== undefined || flags.descriptionStdin || flags.append !== undefined ||
            flags.appendFile !== undefined || flags.appendStdin || flags.addTag.length > 0 ||
            flags.removeTag.length > 0 || flags.groomed || flags.ungroomed || column !== undefined ||
            flags.done || flags.open || flags.assign !== undefined || flags.unassign;
          if (!hasChange) throw new UsageError("edit needs at least one change flag");
          // Every check before any write (and before reading slow input).
          if (flags.title !== undefined && flags.title.trim() === "") throw new UsageError("--title can't be empty");
          const descSources = [flags.description !== undefined, flags.descriptionFile !== undefined, flags.descriptionStdin]
            .filter(Boolean).length;
          if (descSources > 1) throw new UsageError("give at most one of --description / --description-file / --description-stdin");
          const appendSources = [flags.append !== undefined, flags.appendFile !== undefined, flags.appendStdin]
            .filter(Boolean).length;
          if (appendSources > 1) throw new UsageError("give at most one of --append / --append-file / --append-stdin");
          if (flags.section !== undefined && appendSources === 0) {
            throw new UsageError("--section needs --append / --append-file / --append-stdin");
          }
          if (flags.descriptionStdin && flags.appendStdin) {
            throw new UsageError("--description-stdin and --append-stdin can't both be given");
          }
          if (flags.done && flags.open) throw new UsageError("--done and --open can't both be given");
          if (flags.groomed && flags.ungroomed) throw new UsageError("--groomed and --ungroomed can't both be given");
          const addTags = [...flags.addTag, ...(flags.ungroomed ? [UNGROOMED] : [])];
          const removeTags = [...flags.removeTag, ...(flags.groomed ? [UNGROOMED] : [])];
          cleanTags(addTags);
          cleanTags(removeTags);
          const assignee = assignFlag();
          needAuthor();
          await checkBoard(boardSlug);
          const b = await board.getBoard(boardSlug);
          if (column !== undefined && !b.columns.includes(column)) {
            throw new Error(`no column “${column}” (columns: ${b.columns.join(", ")})`);
          }
          await card(boardSlug, id);

          // Slow input (a file, an agent's piped output) first; the card is re-read when the edit
          // runs, so a browser edit synced meanwhile isn't reverted.
          const replaced = flags.description !== undefined
            ? flags.description
            : flags.descriptionFile !== undefined
            ? await io.readFile(flags.descriptionFile)
            : flags.descriptionStdin
            ? await io.readStdin()
            : undefined;
          const appended = flags.append !== undefined
            ? flags.append
            : flags.appendFile !== undefined
            ? await io.readFile(flags.appendFile)
            : flags.appendStdin
            ? await io.readStdin()
            : undefined;
          const description = replaced === undefined && appended === undefined ? undefined : (current: string) => {
            const base = replaced === undefined ? current : replaced.replace(/\s+$/, "");
            return appended === undefined ? base : appendSection(base, appended, flags.section);
          };
          await board.backfillBoardName(boardSlug);
          await board.editCard(boardSlug, id, {
            title: flags.title?.trim(),
            description,
            column,
            done: flags.done ? true : flags.open ? false : undefined,
            addTags,
            removeTags,
            assignee,
          });

          await board.flushCapture();
          await printShow(boardSlug, id);
          return 0;
        }
        case "subtask": {
          const [boardSlug, id, action, ...words] = rest;
          if (!boardSlug || !id) throw new UsageError("subtask needs <board> <id> [add <text> | done <n|text> | undo <n|text>]");
          const arg = words.join(" ").trim();
          if (action !== undefined) {
            if (!["add", "done", "undo"].includes(action)) throw new UsageError(`unknown subtask action "${action}" (add, done, undo)`);
            if (!arg) throw new UsageError(action === "add" ? "subtask add needs <text>" : `subtask ${action} needs <n|text>`);
            needAuthor();
          }
          await checkBoard(boardSlug);
          const before = await card(boardSlug, id);
          if (action !== undefined) {
            // Checked against the card now (nothing written on a bad <n|text>), then applied to the
            // description current when the edit runs, through the edit path a browser edit merges with.
            if (action !== "add") findSubtask(parseSubtasks(before.description), arg);
            const change = action === "add"
              ? (cur: string) => addSubtask(cur, arg)
              : (cur: string) => setSubtaskDone(cur, findSubtask(parseSubtasks(cur), arg), action === "done");
            await board.backfillBoardName(boardSlug);
            await board.editCard(boardSlug, id, { description: change });
            await board.flushCapture();
          }
          const items = parseSubtasks((await card(boardSlug, id)).description);
          const done = items.filter((s) => s.done).length;
          if (flags.json) {
            io.out(JSON.stringify({
              board: boardSlug,
              id,
              subtasks: { done, total: items.length },
              items: items.map((s, i) => ({ n: i + 1, done: s.done, text: s.text })),
            }));
          } else {
            io.out(`${boardSlug}/${id}  subtasks: ${items.length ? `${done}/${items.length}` : "(none)"}`);
            items.forEach((s, i) => io.out(`${i + 1}. [${s.done ? "x" : " "}] ${s.text}`));
          }
          return 0;
        }
        case "archive": {
          const [boardSlug, id] = rest;
          if (!boardSlug) throw new UsageError("archive needs <board> [<id>]");
          needAuthor();
          await checkBoard(boardSlug);
          await board.backfillBoardName(boardSlug);
          const archived = id ? [await board.archiveCard(boardSlug, id)] : await board.archiveDone(boardSlug);
          wroteNothing = archived.length === 0;
          if (wroteNothing && !flags.json) io.out(`nothing to archive: ${boardSlug}'s Done column is empty`);
          for (const c of archived) {
            io.out(flags.json ? JSON.stringify({ board: boardSlug, id: c.id, title: c.title, archivedAt: c.archivedAt }) : `archived ${boardSlug}/${c.id}  ${c.title}`);
          }
          return 0;
        }
        case "rename": {
          const [slug] = rest;
          if (!slug) throw new UsageError("rename needs <board>");
          if (flags.name === undefined) throw new UsageError("rename needs --name");
          needAuthor();
          await checkBoard(slug);
          const name = await board.renameBoard(slug, flags.name);
          if (flags.json) io.out(JSON.stringify({ board: slug, name }));
          else io.out(`renamed ${slug} to “${name}”`);
          return 0;
        }
        case "decision": {
          const [sub, ...drest] = rest;
          if (!sub) {
            throw new UsageError("decision needs a subcommand (create, list, show, answer, migrate)");
          }
          const ensureNeedsDecisionCol = async (slug: string): Promise<string> => {
            const b = await board.getBoard(slug);
            const existing = b.columns.find((c) => isNeedsDecisionColumn(c));
            if (existing) return existing;
            const { columns: nextCols, changed } = ensureNeedsDecisionColumn(b.columns);
            if (changed) {
              const curText = await capturedFsOf(slug).read("board.md");
              if (curText !== null) {
                await capturedFsOf(slug).write("board.md", replaceBoardColumns(curText, nextCols));
              } else {
                await capturedFsOf(slug).write("board.md", `# ${b.title}\n\n${nextCols.map((c) => `- ${c}\n`).join("")}`);
              }
            }
            return NEEDS_DECISION_COLUMN;
          };

          switch (sub) {
            case "create": {
              const [boardSlug] = drest;
              if (!boardSlug) throw new UsageError("decision create needs <board>");
              const authorName = needAuthor();
              await checkBoard(boardSlug);
              const title = flags.title?.trim();
              if (!title) throw new UsageError("decision create needs --title");
              const kind = flags.kind !== undefined ? parseDecisionKind(flags.kind) : "decision";
              const bodySources = [
                flags.body !== undefined,
                flags.bodyFile !== undefined,
                flags.bodyStdin,
              ].filter(Boolean).length;
              if (bodySources > 1) {
                throw new UsageError("give at most one of --body / --body-file / --body-stdin");
              }
              const bodyText = flags.body !== undefined
                ? flags.body
                : flags.bodyFile !== undefined
                ? await io.readFile(flags.bodyFile)
                : flags.bodyStdin
                ? await io.readStdin()
                : "";
              let recommended: number | undefined;
              if (flags.recommended !== undefined) {
                recommended = Number(flags.recommended);
                if (!Number.isInteger(recommended) || recommended < 1 || recommended > flags.option.length) {
                  throw new UsageError(
                    `--recommended must be between 1 and ${flags.option.length} (got "${flags.recommended}")`,
                  );
                }
              }

              const ticketId = flags.ticket?.trim() || undefined;
              let returnColumn: string | undefined;
              let movedTicket = false;
              let needsDecisionCol = NEEDS_DECISION_COLUMN;
              if (ticketId) {
                const linked = await card(boardSlug, ticketId);
                if (!flags.noMove && !isNeedsDecisionColumn(linked.column)) {
                  returnColumn = linked.column;
                  needsDecisionCol = await ensureNeedsDecisionCol(boardSlug);
                  movedTicket = true;
                }
              }

              const nowIso = new Date().toISOString();
              const id = newDecisionId();
              const meta: DecisionMeta = {
                id,
                title,
                kind,
                created_at: nowIso,
                updated_at: nowIso,
                author: authorName,
                ...(ticketId ? { ticket: ticketId } : {}),
                ...(returnColumn ? { return_column: returnColumn } : {}),
              };
              const md = renderDecisionMd(bodyText, flags.option, recommended);
              await board.backfillBoardName(boardSlug);
              await writeDecisionFiles(capturedFsOf(boardSlug), meta, md);
              if (movedTicket && ticketId) {
                await board.moveCard(boardSlug, ticketId, needsDecisionCol);
              }
              const created = await loadDecision(capturedFsOf(boardSlug), id);
              if (flags.json && created) {
                io.out(JSON.stringify({ ...decisionJson(boardSlug, created), moved_ticket: movedTicket }));
              } else {
                const suffix = ticketId
                  ? `  (ticket: ${ticketId}${movedTicket ? ` → ${needsDecisionCol}` : ""})`
                  : "";
                io.out(`${boardSlug}/${id}  [${kind}]  ${title}${suffix}`);
              }
              return 0;
            }
            case "list": {
              const [boardSlug] = drest;
              if (!boardSlug) throw new UsageError("decision list needs <board>");
              await checkBoard(boardSlug);
              const modeCount = [flags.open, flags.answered, flags.all].filter(Boolean).length;
              if (modeCount > 1) {
                throw new UsageError("give at most one of --open / --answered / --all");
              }
              const kindFilter = flags.kind !== undefined ? parseDecisionKind(flags.kind) : null;
              const ticketFilter = flags.ticket?.trim() || null;
              const all = await listDecisions(fsOf(boardSlug));
              const filtered = all.filter((d) => {
                if (flags.answered && d.status !== "answered") return false;
                if (!flags.all && !flags.answered && d.status !== "open") return false;
                if (kindFilter && d.meta.kind !== kindFilter) return false;
                if (ticketFilter && d.meta.ticket !== ticketFilter) return false;
                return true;
              });
              for (const d of filtered) {
                if (flags.json) {
                  io.out(JSON.stringify(decisionJson(boardSlug, d)));
                } else {
                  const ticketTag = d.meta.ticket ? `  (${d.meta.ticket})` : "";
                  io.out(`${boardSlug}/${d.meta.id}  [${d.meta.kind}:${d.status}]  ${d.meta.title}${ticketTag}`);
                }
              }
              return 0;
            }
            case "show": {
              const [boardSlug, id] = drest;
              if (!boardSlug || !id) throw new UsageError("decision show needs <board> <dc_id>");
              await checkBoard(boardSlug);
              const d = await loadDecision(fsOf(boardSlug), id);
              if (!d) throw new Error(`no decision ${id} in ${boardSlug}`);
              if (flags.json) {
                io.out(JSON.stringify(decisionJson(boardSlug, d)));
              } else {
                io.out(`${boardSlug}/${d.meta.id}  [${d.meta.kind}]  ${d.status}`);
                io.out(`# ${d.meta.title}`);
                io.out(`author: ${d.meta.author}  created: ${d.meta.created_at}`);
                if (d.meta.ticket) {
                  io.out(
                    `ticket: ${d.meta.ticket}${d.meta.return_column ? `  (return_column: ${d.meta.return_column})` : ""}`,
                  );
                }
                if (d.message) {
                  io.out("");
                  io.out(d.message);
                }
                if (d.options.length > 0) {
                  io.out("");
                  for (const opt of d.options) {
                    const mark = d.recommended === opt.number ? "★" : " ";
                    io.out(`  [${opt.number}${mark}] ${opt.text}`);
                  }
                }
                io.out("");
                io.out(`answers (${d.answers.length}):`);
                for (const a of d.answers) {
                  io.out(`- ${a.ts} ${a.author}: ${a.text}`);
                }
              }
              return 0;
            }
            case "answer": {
              const [boardSlug, id, ...words] = drest;
              if (!boardSlug || !id) throw new UsageError("decision answer needs <board> <dc_id> [\"<answer>\"] [--option <n>]");
              const authorName = needAuthor();
              await checkBoard(boardSlug);
              const d = await loadDecision(fsOf(boardSlug), id);
              if (!d) throw new Error(`no decision ${id} in ${boardSlug}`);
              if (flags.option.length > 1) {
                throw new UsageError("decision answer takes at most one --option");
              }
              const freeText = words.join(" ").trim();
              let answerText: string;
              if (flags.option.length === 1) {
                const n = Number(flags.option[0]);
                const opt = Number.isInteger(n) ? d.options.find((o) => o.number === n) : undefined;
                if (!opt) {
                  throw new UsageError(`invalid --option "${flags.option[0]}" for ${boardSlug}/${id}`);
                }
                answerText = formatDecisionAnswerOption(opt.number, opt.text, freeText || undefined);
              } else {
                if (!freeText) {
                  throw new UsageError("decision answer needs <answer> text or --option <n>");
                }
                answerText = formatDecisionAnswerText(freeText);
              }

              const nowIso = new Date().toISOString();
              const bfs = capturedFsOf(boardSlug);
              await board.backfillBoardName(boardSlug);
              const { filename, answer } = await writeDecisionAnswer(bfs, id, nowIso, authorName, answerText);
              const nextMeta: DecisionMeta = { ...d.meta, updated_at: nowIso };
              await bfs.write(`decisions/${id}/meta.toml`, renderDecisionMeta(nextMeta));

              let returnedTo: string | null = null;
              if (d.meta.ticket && d.meta.return_column) {
                const liveTicket = await board.getCardDetail(boardSlug, d.meta.ticket);
                if (liveTicket) {
                  const allDecisions = await listDecisions(bfs);
                  const targetCol = shouldAutoReturnTicket(d, allDecisions, liveTicket.column);
                  if (targetCol) {
                    const b = await board.getBoard(boardSlug);
                    const exactCol = b.columns.find((c) => c.toLowerCase() === targetCol.toLowerCase());
                    if (exactCol) {
                      await board.moveCard(boardSlug, d.meta.ticket, exactCol);
                      returnedTo = exactCol;
                    }
                  }
                }
              }

              if (flags.json) {
                io.out(JSON.stringify({
                  board: boardSlug,
                  id,
                  answer_file: filename,
                  answer,
                  ticket: d.meta.ticket ?? null,
                  returned_to: returnedTo,
                }));
              } else {
                const retNote = returnedTo ? `  (returned ${d.meta.ticket} → ${returnedTo})` : "";
                io.out(`answered ${boardSlug}/${id}: ${answerText}${retNote}`);
              }
              return 0;
            }
            case "migrate": {
              const [boardSlug] = drest;
              if (!boardSlug) throw new UsageError("decision migrate needs <board>");
              if (!flags.dryRun) needAuthor();
              const authorName = author ?? "migrator";
              await checkBoard(boardSlug);

              const b = await board.getBoard(boardSlug);
              const existingDecisions = await listDecisions(fsOf(boardSlug));
              const bfs = capturedFsOf(boardSlug);
              let needsDecisionCol = b.columns.find((c) => isNeedsDecisionColumn(c)) ?? NEEDS_DECISION_COLUMN;
              let ensuredCol = false;

              const migrated: Array<{
                ticket: string;
                decision_id: string;
                title: string;
                return_column: string | null;
                moved: boolean;
                untagged: boolean;
                dry_run: boolean;
              }> = [];
              let skipped = 0;

              for (const c of b.cards) {
                if (c.done) continue;
                const detail = await board.getCardDetail(boardSlug, c.id);
                if (!detail) continue;
                const commentTexts = detail.comments.map((cm) => cm.text);
                const openBlocks = openLegacyDecisionBlocks(detail.description, commentTexts);
                const hasOwnerDecisionTag = detail.tags.includes("owner-decision");
                if (openBlocks.length === 0 && !hasOwnerDecisionTag) continue;

                const toCreate: Array<{ title: string; body: string }> = [];
                if (openBlocks.length > 0) {
                  for (const blk of openBlocks) {
                    const title = blk.slug ? `${detail.title} (${blk.slug})` : detail.title;
                    const already = existingDecisions.some(
                      (d) => d.meta.ticket === detail.id && d.meta.title === title,
                    );
                    if (already) {
                      skipped++;
                      continue;
                    }
                    const body = renderDecisionMd(
                      blk.question || detail.title,
                      blk.options.map((o) => o.text),
                      blk.recommended ?? undefined,
                    );
                    toCreate.push({ title, body });
                  }
                } else if (hasOwnerDecisionTag) {
                  const already = existingDecisions.some(
                    (d) => d.meta.ticket === detail.id && d.status === "open",
                  );
                  if (already) {
                    skipped++;
                  } else {
                    const body = renderDecisionMd(detail.description.trim() || detail.title, []);
                    toCreate.push({ title: detail.title, body });
                  }
                }

                const shouldMove = !isNeedsDecisionColumn(detail.column) &&
                  (toCreate.length > 0 || existingDecisions.some((d) => d.meta.ticket === detail.id && d.status === "open"));
                const retCol = !isNeedsDecisionColumn(detail.column) ? detail.column : undefined;

                if (toCreate.length === 0 && !hasOwnerDecisionTag && !shouldMove) continue;

                if (!flags.dryRun) {
                  await board.backfillBoardName(boardSlug);
                  if (shouldMove && !ensuredCol) {
                    needsDecisionCol = await ensureNeedsDecisionCol(boardSlug);
                    ensuredCol = true;
                  }
                }

                for (const item of toCreate) {
                  const nowIso = new Date().toISOString();
                  const id = newDecisionId();
                  const meta: DecisionMeta = {
                    id,
                    title: item.title,
                    kind: "decision",
                    created_at: nowIso,
                    updated_at: nowIso,
                    author: authorName,
                    ticket: detail.id,
                    ...(retCol ? { return_column: retCol } : {}),
                  };
                  if (!flags.dryRun) {
                    await writeDecisionFiles(bfs, meta, item.body);
                  }
                  existingDecisions.push({
                    meta,
                    rawBody: item.body,
                    message: item.body,
                    options: [],
                    recommended: null,
                    answers: [],
                    status: "open",
                  });
                  migrated.push({
                    ticket: detail.id,
                    decision_id: id,
                    title: item.title,
                    return_column: retCol ?? null,
                    moved: shouldMove,
                    untagged: hasOwnerDecisionTag,
                    dry_run: flags.dryRun,
                  });
                }

                if (!flags.dryRun) {
                  if (hasOwnerDecisionTag) {
                    await board.setTags(boardSlug, detail.id, [], ["owner-decision"]);
                  }
                  if (shouldMove) {
                    await board.moveCard(boardSlug, detail.id, needsDecisionCol);
                  }
                }
              }

              wroteNothing = flags.dryRun || migrated.length === 0;
              if (flags.json) {
                io.out(JSON.stringify({ board: boardSlug, dry_run: flags.dryRun, migrated, skipped }));
              } else if (migrated.length === 0) {
                io.out(`nothing to migrate in ${boardSlug}${skipped > 0 ? ` (${skipped} already migrated)` : ""}`);
              } else {
                const prefix = flags.dryRun ? "[dry-run] would migrate" : "migrated";
                for (const m of migrated) {
                  io.out(`${prefix} ${boardSlug}/${m.ticket} → ${m.decision_id}  ${m.title}`);
                }
              }
              return 0;
            }
            default:
              throw new UsageError(`unknown decision subcommand "${sub}" (create, list, show, answer, migrate)`);
          }
        }
        default:
          throw new UsageError(`unknown command "${command}"`);
      }
    })();
    await board.flushCapture();
    if (code === 0 && isWrite(command, rest, flags) && !wroteNothing) {
      const writeBoard = command === "decision" ? rest[1] : rest[0];
      try {
        io.err(syncLine(await syncReport(writeBoard, Math.floor(Date.now() / 1000))));
      } catch (e) {
        io.err(`saved here; can't tell whether it synced: ${e instanceof Error ? e.message : String(e)}`);
      }
    }
    return code;
  } catch (e) {
    await board.flushCapture().catch(() => {});
    if (e instanceof UsageError) {
      io.err(`riftboard: ${e.message}`);
      printUsage(io.err);
      return 2;
    }
    io.err(`riftboard: ${e instanceof Error ? e.message : String(e)}`);
    return 1;
  }
}

if (import.meta.main) {
  const code = await run(Deno.args, {
    env: Deno.env.toObject(),
    out: (s) => console.log(s),
    err: (s) => console.error(s),
    readStdin: () => new Response(Deno.stdin.readable).text(),
    readFile: (p) => Deno.readTextFile(p),
    readBytes: (p) => Deno.readFile(p),
    readConfig: (p) => {
      try {
        return Deno.readTextFileSync(p);
      } catch {
        return null;
      }
    },
  });
  Deno.exit(code);
}
