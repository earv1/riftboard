// First-class `decisions/<dc_id>/` artifacts (TypeScript mirror of `crates/riftboard-core/src/decisions.rs`).
import type { BoardFs } from "./boardCore.ts";
import { sanitizeAuthor } from "./boardFormat.ts";

export const DECISIONS_DIR = "decisions";
export const DECISION_META_FILE = "meta.toml";
export const DECISION_MD_FILE = "decision.md";
export const DECISION_ANSWERS_DIR = "answers";
export const NEEDS_DECISION_COLUMN = "Needs Decision";

export type DecisionKind = "decision" | "question";
export type DecisionStatus = "open" | "answered";

export interface DecisionMeta {
  id: string;
  title: string;
  kind: DecisionKind;
  created_at: string;
  updated_at: string;
  author: string;
  ticket?: string;
  return_column?: string;
}

export interface DecisionOption {
  number: number;
  text: string;
  recommended: boolean;
}

export interface ParsedDecisionBody {
  message: string;
  options: DecisionOption[];
  recommended: number | null;
}

export interface DecisionAnswer {
  id: string;
  author: string;
  ts: string;
  text: string;
}

export interface Decision {
  meta: DecisionMeta;
  rawBody: string;
  message: string;
  options: DecisionOption[];
  recommended: number | null;
  answers: DecisionAnswer[];
  status: DecisionStatus;
}

export interface DecisionBlock {
  slug: string | null;
  question: string;
  options: DecisionOption[];
  recommended: number | null;
}

export function newDecisionId(): string {
  const bytes = new Uint8Array(4);
  crypto.getRandomValues(bytes);
  const hex = [...bytes].map((b) => b.toString(16).padStart(2, "0")).join("");
  return `dc_${hex}`;
}

export function isValidDecisionId(id: string): boolean {
  return /^dc_[0-9a-f]{8}$/.test(id);
}

export function isDecisionPath(path: string): boolean {
  return path === DECISIONS_DIR || path.startsWith(`${DECISIONS_DIR}/`);
}

export function parseDecisionKind(raw: string): DecisionKind {
  const norm = raw.trim().toLowerCase();
  if (norm === "decision" || norm === "question") return norm;
  throw new Error(`invalid decision kind "${raw}" (expected "decision" or "question")`);
}

export function isNeedsDecisionColumn(column: string): boolean {
  return column.trim().toLowerCase() === NEEDS_DECISION_COLUMN.toLowerCase();
}

export function ensureNeedsDecisionColumn(columns: readonly string[]): { columns: string[]; changed: boolean } {
  if (columns.some((c) => isNeedsDecisionColumn(c))) {
    return { columns: [...columns], changed: false };
  }
  const out = [...columns];
  let idx = out.findIndex((c) => c.trim().toLowerCase() === "review");
  if (idx === -1) idx = out.findIndex((c) => c.trim().toLowerCase() === "done");
  if (idx === -1) idx = out.length;
  out.splice(idx, 0, NEEDS_DECISION_COLUMN);
  return { columns: out, changed: true };
}

function escapeTomlString(s: string): string {
  return s
    .replace(/\\/g, "\\\\")
    .replace(/"/g, '\\"')
    .replace(/\n/g, "\\n")
    .replace(/\r/g, "\\r")
    .replace(/\t/g, "\\t");
}

function unescapeTomlString(raw: string): string {
  let out = "";
  for (let i = 0; i < raw.length; i++) {
    const ch = raw[i];
    if (ch === "\\" && i + 1 < raw.length) {
      const next = raw[++i];
      if (next === "n") out += "\n";
      else if (next === "r") out += "\r";
      else if (next === "t") out += "\t";
      else if (next === '"') out += '"';
      else if (next === "\\") out += "\\";
      else out += "\\" + next;
    } else {
      out += ch;
    }
  }
  return out;
}

export function renderDecisionMeta(meta: DecisionMeta): string {
  const lines = [
    `id = "${escapeTomlString(meta.id)}"`,
    `title = "${escapeTomlString(meta.title)}"`,
    `kind = "${escapeTomlString(meta.kind)}"`,
    `created_at = "${escapeTomlString(meta.created_at)}"`,
    `updated_at = "${escapeTomlString(meta.updated_at)}"`,
    `author = "${escapeTomlString(meta.author)}"`,
  ];
  if (meta.ticket) lines.push(`ticket = "${escapeTomlString(meta.ticket)}"`);
  if (meta.return_column) lines.push(`return_column = "${escapeTomlString(meta.return_column)}"`);
  return lines.join("\n") + "\n";
}

export function parseDecisionMeta(text: string): DecisionMeta {
  const kv: Record<string, string> = {};
  for (const rawLine of text.split(/\r?\n/)) {
    const line = rawLine.trim();
    if (!line || line.startsWith("#")) continue;
    const eq = line.indexOf("=");
    if (eq === -1) continue;
    const key = line.slice(0, eq).trim();
    let val = line.slice(eq + 1).trim();
    if (val.startsWith('"') && val.endsWith('"') && val.length >= 2) {
      val = unescapeTomlString(val.slice(1, -1));
    } else if (val.startsWith("'") && val.endsWith("'") && val.length >= 2) {
      val = val.slice(1, -1);
    }
    kv[key] = val;
  }
  if (!kv.id || !kv.title || !kv.created_at || !kv.updated_at || !kv.author) {
    throw new Error("invalid decision meta.toml: missing required field");
  }
  const kind: DecisionKind = kv.kind ? parseDecisionKind(kv.kind) : "decision";
  const meta: DecisionMeta = {
    id: kv.id,
    title: kv.title,
    kind,
    created_at: kv.created_at,
    updated_at: kv.updated_at,
    author: kv.author,
  };
  if (kv.ticket) meta.ticket = kv.ticket;
  if (kv.return_column) meta.return_column = kv.return_column;
  return meta;
}

function containsRecommendedMarker(text: string): boolean {
  return text.toLowerCase().includes("(recommended)");
}

function detectFenceStart(line: string): { ch: string; len: number } | null {
  const trimmed = line.replace(/^ {0,3}/, "");
  if (line.length - trimmed.length >= 4) return null;
  const ch = trimmed[0];
  if (ch !== "`" && ch !== "~") return null;
  let len = 0;
  while (len < trimmed.length && trimmed[len] === ch) len++;
  return len >= 3 ? { ch, len } : null;
}

function isFenceClose(line: string, fence: { ch: string; len: number }): boolean {
  const trimmed = line.replace(/^ {0,3}/, "");
  if (line.length - trimmed.length >= 4) return false;
  let len = 0;
  while (len < trimmed.length && trimmed[len] === fence.ch) len++;
  return len >= fence.len && trimmed.slice(len).trim() === "";
}

function parseOptionLine(line: string): { number: number; text: string } | null {
  const m = /^(\d+)\.[ \t]+(.+)$/.exec(line);
  if (!m) return null;
  const num = Number(m[1]);
  const text = m[2].trim();
  if (!Number.isInteger(num) || num <= 0 || !text) return null;
  return { number: num, text };
}

export function cleanOptionLabel(text: string): string {
  let s = text.trim();
  for (const prefix of ["**(recommended)**", "*(recommended)*", "(recommended)"]) {
    if (s.toLowerCase().startsWith(prefix)) {
      s = s.slice(prefix.length).trimStart();
      break;
    }
  }
  return s.trim();
}

export function parseDecisionMd(text: string): ParsedDecisionBody {
  const messageLines: string[] = [];
  const options: DecisionOption[] = [];
  let recommended: number | null = null;
  let seenOption = false;
  let fence: { ch: string; len: number } | null = null;

  for (const raw of text.split("\n")) {
    const line = raw.replace(/\r$/, "");
    if (fence) {
      if (isFenceClose(line, fence)) fence = null;
      if (!seenOption) messageLines.push(line);
      continue;
    }
    const start = detectFenceStart(line);
    if (start) {
      fence = start;
      if (!seenOption) messageLines.push(line);
      continue;
    }
    const opt = parseOptionLine(line);
    if (opt) {
      seenOption = true;
      const isRec = containsRecommendedMarker(opt.text);
      if (isRec && recommended === null) recommended = opt.number;
      options.push({ number: opt.number, text: opt.text, recommended: isRec });
    } else if (!seenOption) {
      messageLines.push(line);
    }
  }

  while (messageLines.length > 0 && messageLines[0].trim() === "") messageLines.shift();
  while (messageLines.length > 0 && messageLines[messageLines.length - 1].trim() === "") messageLines.pop();

  return {
    message: messageLines.join("\n"),
    options,
    recommended,
  };
}

export function renderDecisionMd(message: string, options: readonly string[], recommended?: number): string {
  const body = message.trim();
  let out = "";
  if (body) out += body + "\n";
  if (options.length > 0) {
    if (out) out += "\n";
    for (let i = 0; i < options.length; i++) {
      const num = i + 1;
      const opt = options[i].trim();
      if (recommended === num && !containsRecommendedMarker(opt)) {
        out += `${num}. **(Recommended)** ${opt}\n`;
      } else {
        out += `${num}. ${opt}\n`;
      }
    }
  }
  return out;
}

export function answerFilename(nowIso: string, author: string): string {
  const safeTs = nowIso.replace(/:/g, "-");
  return `${safeTs}__${sanitizeAuthor(author)}.md`;
}

export function parseDecisionAnswer(nameOrStem: string, text: string): DecisionAnswer | null {
  const stem = nameOrStem.endsWith(".md") ? nameOrStem.slice(0, -3) : nameOrStem;
  const sep = stem.indexOf("__");
  if (sep === -1) return null;
  return {
    id: stem,
    ts: stem.slice(0, sep),
    author: stem.slice(sep + 2),
    text,
  };
}

export function formatDecisionAnswerOption(number: number, label: string, note?: string): string {
  const clean = cleanOptionLabel(label);
  const n = note?.trim();
  if (n) {
    return clean ? `${number} (${clean}) \u2014 ${n}` : `${number} \u2014 ${n}`;
  }
  return clean ? `${number} (${clean})` : `${number}`;
}

export function formatDecisionAnswerText(text: string): string {
  return text.trim();
}

export function shouldAutoReturnTicket(
  answered: Decision,
  allBoardDecisions: readonly Decision[],
  ticketColumn: string,
): string | null {
  const ticket = answered.meta.ticket?.trim();
  const retCol = answered.meta.return_column?.trim();
  if (!ticket || !retCol) return null;
  if (!isNeedsDecisionColumn(ticketColumn)) return null;
  const hasOtherOpen = allBoardDecisions.some(
    (d) => d.meta.id !== answered.meta.id && d.status === "open" && d.meta.ticket?.trim() === ticket,
  );
  return hasOtherOpen ? null : retCol;
}

/** Legacy `## Decision[: <slug>]` block parser (used by `riftboard decision migrate`). */
export function parseLegacyDecisionBlocks(description: string): DecisionBlock[] {
  const blocks: DecisionBlock[] = [];
  const lines = description.split(/\r?\n/);
  let fence: { ch: string; len: number } | null = null;
  let i = 0;

  while (i < lines.length) {
    const line = lines[i];
    if (fence) {
      if (isFenceClose(line, fence)) fence = null;
      i++;
      continue;
    }
    const f = detectFenceStart(line);
    if (f) {
      fence = f;
      i++;
      continue;
    }
    const m = /^## decision(?::\s*([a-z0-9][a-z0-9_-]*))?\s*$/i.exec(line.trimEnd());
    if (m) {
      const slug = m[1] ?? null;
      i++;
      const qLines: string[] = [];
      const options: DecisionOption[] = [];
      let recommended: number | null = null;
      let seenOption = false;
      let innerFence: { ch: string; len: number } | null = null;
      while (i < lines.length) {
        const l = lines[i];
        if (innerFence) {
          if (isFenceClose(l, innerFence)) innerFence = null;
          if (!seenOption) qLines.push(l);
          i++;
          continue;
        }
        const f2 = detectFenceStart(l);
        if (f2) {
          innerFence = f2;
          if (!seenOption) qLines.push(l);
          i++;
          continue;
        }
        const te = l.trimEnd();
        if (te.startsWith("## ") || te.startsWith("# ")) break;
        const opt = parseOptionLine(l);
        if (opt) {
          seenOption = true;
          const isRec = containsRecommendedMarker(opt.text);
          if (isRec && recommended === null) recommended = opt.number;
          options.push({ number: opt.number, text: opt.text, recommended: isRec });
        } else if (!seenOption && l.trim() !== "") {
          qLines.push(l.trim());
        }
        i++;
      }
      blocks.push({ slug, question: qLines.join("\n"), options, recommended });
      continue;
    }
    i++;
  }
  return blocks;
}

export function legacyCommentAnswersDecision(commentText: string, slug: string | null): boolean {
  const firstLine = commentText.split(/\r?\n/).map((l) => l.trim()).find((l) => l.length > 0);
  if (!firstLine) return false;
  if (!firstLine.toLowerCase().startsWith("decision")) return false;
  const rest = firstLine.slice("decision".length);
  if (slug === null) return rest.startsWith(":");
  const m = /^[ \t]*\[([^\]]+)\]:/.exec(rest);
  return m !== null && m[1].trim().toLowerCase() === slug.toLowerCase();
}

export function openLegacyDecisionBlocks(description: string, commentTexts: readonly string[]): DecisionBlock[] {
  return parseLegacyDecisionBlocks(description).filter(
    (b) => !commentTexts.some((c) => legacyCommentAnswersDecision(c, b.slug)),
  );
}

export async function loadDecision(fs: BoardFs, id: string): Promise<Decision | null> {
  const metaText = await fs.read(`${DECISIONS_DIR}/${id}/${DECISION_META_FILE}`);
  if (metaText === null) return null;
  const meta = parseDecisionMeta(metaText);
  const rawBody = (await fs.read(`${DECISIONS_DIR}/${id}/${DECISION_MD_FILE}`)) ?? "";
  const parsed = parseDecisionMd(rawBody);
  const ansEntries = await fs.list(`${DECISIONS_DIR}/${id}/${DECISION_ANSWERS_DIR}`);
  const answers: DecisionAnswer[] = [];
  for (const name of ansEntries) {
    if (!name.endsWith(".md") || name.startsWith(".")) continue;
    const text = await fs.read(`${DECISIONS_DIR}/${id}/${DECISION_ANSWERS_DIR}/${name}`);
    if (text === null) continue;
    const ans = parseDecisionAnswer(name, text.trim());
    if (ans) answers.push(ans);
  }
  answers.sort((a, b) => (a.id < b.id ? -1 : a.id > b.id ? 1 : 0));
  return {
    meta,
    rawBody,
    message: parsed.message,
    options: parsed.options,
    recommended: parsed.recommended,
    answers,
    status: answers.length > 0 ? "answered" : "open",
  };
}

export async function listDecisions(fs: BoardFs): Promise<Decision[]> {
  const entries = await fs.list(DECISIONS_DIR);
  const out: Decision[] = [];
  for (const name of entries) {
    if (name.startsWith(".")) continue;
    const id = name.endsWith("/") ? name.slice(0, -1) : name;
    if (!id) continue;
    try {
      const dec = await loadDecision(fs, id);
      if (dec) out.push(dec);
    } catch {
      // Skip unreadable decision directories
    }
  }
  out.sort((a, b) => {
    const ca = a.meta.created_at;
    const cb = b.meta.created_at;
    if (ca !== cb) return ca < cb ? -1 : 1;
    return a.meta.id < b.meta.id ? -1 : a.meta.id > b.meta.id ? 1 : 0;
  });
  return out;
}

export async function writeDecisionFiles(fs: BoardFs, meta: DecisionMeta, body: string): Promise<void> {
  await fs.write(`${DECISIONS_DIR}/${meta.id}/${DECISION_META_FILE}`, renderDecisionMeta(meta));
  await fs.write(`${DECISIONS_DIR}/${meta.id}/${DECISION_MD_FILE}`, body);
}

export async function writeDecisionAnswer(
  fs: BoardFs,
  id: string,
  nowIso: string,
  author: string,
  text: string,
): Promise<{ filename: string; answer: DecisionAnswer }> {
  const base = answerFilename(nowIso, author);
  const existing = new Set(await fs.list(`${DECISIONS_DIR}/${id}/${DECISION_ANSWERS_DIR}`));
  let filename = base;
  if (existing.has(filename)) {
    const stem = base.slice(0, -3);
    for (let i = 2; i < 1000; i++) {
      const cand = `${stem}-${i}.md`;
      if (!existing.has(cand)) {
        filename = cand;
        break;
      }
    }
  }
  await fs.write(`${DECISIONS_DIR}/${id}/${DECISION_ANSWERS_DIR}/${filename}`, text.trim() + "\n");
  const ans = parseDecisionAnswer(filename, text.trim());
  if (!ans) throw new Error(`internal error: invalid answer filename ${filename}`);
  return { filename, answer: ans };
}

export function decisionJson(boardSlug: string, d: Decision): Record<string, unknown> {
  return {
    board: boardSlug,
    id: d.meta.id,
    title: d.meta.title,
    kind: d.meta.kind,
    status: d.status,
    created_at: d.meta.created_at,
    updated_at: d.meta.updated_at,
    author: d.meta.author,
    ticket: d.meta.ticket ?? null,
    return_column: d.meta.return_column ?? null,
    message: d.message,
    options: d.options,
    recommended: d.recommended,
    answers: d.answers,
  };
}

/** Group open decisions by linked ticket id (`meta.ticket`). */
export function openDecisionsByTicket(decisions: readonly Decision[]): Map<string, Decision[]> {
  const map = new Map<string, Decision[]>();
  for (const d of decisions) {
    if (d.status !== "open") continue;
    const ticket = d.meta.ticket?.trim();
    if (!ticket) continue;
    const list = map.get(ticket);
    if (list) list.push(d);
    else map.set(ticket, [d]);
  }
  return map;
}

/** All decisions (open first, then answered) linked to `ticketId`. */
export function decisionsForTicket(decisions: readonly Decision[], ticketId: string): Decision[] {
  return decisions
    .filter((d) => d.meta.ticket?.trim() === ticketId)
    .sort((a, b) => {
      if (a.status !== b.status) return a.status === "open" ? -1 : 1;
      return a.meta.created_at < b.meta.created_at ? -1 : a.meta.created_at > b.meta.created_at ? 1 : 0;
    });
}

/** Whether a URL query string opens the decisions page (`?decisions=1` or `?decisions=<dc_id>`). */
export function parseDecisionsParam(search: string): { open: boolean; id: string | null } {
  const val = new URLSearchParams(search).get("decisions");
  if (val === null) return { open: false, id: null };
  const trimmed = val.trim();
  return { open: true, id: isValidDecisionId(trimmed) ? trimmed : null };
}

/** `search` with the decisions page open (`decisions=1` or `decisions=<dc_id>`) or closed (param removed). */
export function decisionsSearch(search: string, state: boolean | string): string {
  const q = new URLSearchParams(search);
  if (typeof state === "string" && state.trim() !== "") {
    q.set("decisions", state.trim());
  } else if (state === true) {
    q.set("decisions", "1");
  } else {
    q.delete("decisions");
  }
  const s = q.toString();
  return s ? `?${s}` : "";
}
