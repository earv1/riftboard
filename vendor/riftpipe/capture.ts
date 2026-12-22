// SPDX-License-Identifier: MIT OR Apache-2.0
// Pure, sans-I/O, zero-WASM TypeScript port of riftpipe-core's auto-capture engine
// (`core/src/sync/capture.rs` and `core/src/sync/filter.rs::glob_match`).
// Licensed under MIT OR Apache-2.0 (see vendor/riftpipe/LICENSE-MIT and LICENSE-APACHE).
import { decodeValue, parseRawRow } from "./rows.ts";

/** Event kind emitted when a `record` or `kv_toml` file is created. */
export const KIND_RECORD_CREATE = "record.create" as const;
/** Event kind emitted when a `record` or `kv_toml` file is updated. */
export const KIND_RECORD_UPDATE = "record.update" as const;
/** Event kind emitted when a `record` or `kv_toml` file is deleted. */
export const KIND_RECORD_DELETE = "record.delete" as const;

/** Event kind emitted when a `markdown` or `blob` file is created. */
export const KIND_FILE_CREATE = "file.create" as const;
/** Event kind emitted when a `markdown` or `blob` file is updated. */
export const KIND_FILE_UPDATE = "file.update" as const;
/** Event kind emitted when a `markdown` or `blob` file is deleted. */
export const KIND_FILE_DELETE = "file.delete" as const;

export type CaptureEventKind =
  | typeof KIND_RECORD_CREATE
  | typeof KIND_RECORD_UPDATE
  | typeof KIND_RECORD_DELETE
  | typeof KIND_FILE_CREATE
  | typeof KIND_FILE_UPDATE
  | typeof KIND_FILE_DELETE;

/** Maximum Unicode scalar values kept in a Markdown `heading`. */
export const MAX_HEADING_CHARS = 256;
/** Maximum ATX H2 entries kept in Markdown `sections`. */
export const MAX_SECTIONS = 64;
/** Maximum Unicode scalar values kept per Markdown section heading. */
export const MAX_SECTION_CHARS = 128;
/** Maximum top-level unordered list items kept in Markdown `list_items`. */
export const MAX_LIST_ITEMS = 64;
/** Maximum Unicode scalar values kept per Markdown list item. */
export const MAX_LIST_ITEM_CHARS = 128;
/** Maximum Unicode scalar values kept in any captured string field value. */
export const MAX_VALUE_CHARS = 256;
/** Maximum number of structural field keys emitted in one event payload. */
export const MAX_FIELDS_PER_EVENT = 64;
/** Maximum byte length parsed by {@link extractKvTomlSnapshot} (8 KiB). */
export const MAX_KV_TOML_BYTES = 8 * 1024;
/** Maximum byte length parsed for Markdown YAML frontmatter (8 KiB). */
export const MAX_FRONTMATTER_BYTES = 8 * 1024;

const RESERVED_FIELDS = new Set(["ts", "device", "kind"]);

const UTF8_DECODER = new TextDecoder("utf-8", { fatal: false });
const UTF8_ENCODER = new TextEncoder();

export type CaptureValue =
  | null
  | boolean
  | number
  | string
  | CaptureValue[]
  | { [key: string]: CaptureValue };

export interface MarkdownOptions {
  heading?: boolean;
  sections?: boolean;
  list_items?: boolean;
  frontmatter?: boolean;
}

export type CaptureFormat =
  | "off"
  | "blob"
  | "record"
  | "kv_toml"
  | { markdown: MarkdownOptions };

export interface CaptureRule {
  pattern: string;
  format: CaptureFormat;
  ignore_fields?: string[];
  settle_ms?: number;
  max_wait_ms?: number;
}

export interface CaptureConfig {
  rules: CaptureRule[];
  context?: Record<string, CaptureValue>;
}

export interface RecordSnapshot {
  kind: "record" | "kv_toml";
  fields: Map<string, CaptureValue>;
}

export interface MarkdownSnapshot {
  kind: "markdown";
  heading: string | null;
  sections: string[];
  list_items: string[];
  frontmatter: Map<string, CaptureValue>;
  bodyHash: string;
  bytes: number;
}

export interface BlobSnapshot {
  kind: "blob";
  bytes: number;
  hash: string;
}

export type Snapshot = RecordSnapshot | MarkdownSnapshot | BlobSnapshot;

export interface CapturedEvent {
  logDir: string;
  kind: CaptureEventKind;
  path: string;
  batch?: string;
  payload: Record<string, CaptureValue>;
  context: Record<string, CaptureValue>;
  /** Merged event data object (context + path + optional batch + payload), ready for `eventLine`. */
  data: Record<string, CaptureValue>;
}

export type CaptureAction =
  | { action: "none" }
  | { action: "emit_now"; event: CapturedEvent }
  | { action: "schedule_wake"; dueMs: number };

// ---------------------------------------------------------------------------
// Pure synchronous SHA-256 (used only for local equality checks, never emitted)
// ---------------------------------------------------------------------------

const SHA256_K = new Uint32Array([
  0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
  0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
  0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
  0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
  0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
  0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
  0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
  0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
]);

function sha256Hex(data: Uint8Array): string {
  const len = data.byteLength;
  const bitLenHi = Math.floor((len * 8) / 0x100000000);
  const bitLenLo = (len * 8) >>> 0;
  const paddedLen = ((len + 9 + 63) >> 6) << 6;
  const buf = new Uint8Array(paddedLen);
  buf.set(data);
  buf[len] = 0x80;
  const view = new DataView(buf.buffer);
  view.setUint32(paddedLen - 8, bitLenHi, false);
  view.setUint32(paddedLen - 4, bitLenLo, false);

  let h0 = 0x6a09e667;
  let h1 = 0xbb67ae85;
  let h2 = 0x3c6ef372;
  let h3 = 0xa54ff53a;
  let h4 = 0x510e527f;
  let h5 = 0x9b05688c;
  let h6 = 0x1f83d9ab;
  let h7 = 0x5be0cd19;

  const w = new Uint32Array(64);
  for (let offset = 0; offset < paddedLen; offset += 64) {
    for (let i = 0; i < 16; i++) {
      w[i] = view.getUint32(offset + i * 4, false);
    }
    for (let i = 16; i < 64; i++) {
      const s0 = ((w[i - 15] >>> 7) | (w[i - 15] << 25)) ^ ((w[i - 15] >>> 18) | (w[i - 15] << 14)) ^ (w[i - 15] >>> 3);
      const s1 = ((w[i - 2] >>> 17) | (w[i - 2] << 15)) ^ ((w[i - 2] >>> 19) | (w[i - 2] << 13)) ^ (w[i - 2] >>> 10);
      w[i] = (w[i - 16] + s0 + w[i - 7] + s1) >>> 0;
    }
    let a = h0, b = h1, c = h2, d = h3, e = h4, f = h5, g = h6, h = h7;
    for (let i = 0; i < 64; i++) {
      const S1 = ((e >>> 6) | (e << 26)) ^ ((e >>> 11) | (e << 21)) ^ ((e >>> 25) | (e << 7));
      const ch = (e & f) ^ (~e & g);
      const temp1 = (h + S1 + ch + SHA256_K[i] + w[i]) >>> 0;
      const S0 = ((a >>> 2) | (a << 30)) ^ ((a >>> 13) | (a << 19)) ^ ((a >>> 22) | (a << 10));
      const maj = (a & b) ^ (a & c) ^ (b & c);
      const temp2 = (S0 + maj) >>> 0;
      h = g; g = f; f = e; e = (d + temp1) >>> 0;
      d = c; c = b; b = a; a = (temp1 + temp2) >>> 0;
    }
    h0 = (h0 + a) >>> 0; h1 = (h1 + b) >>> 0; h2 = (h2 + c) >>> 0; h3 = (h3 + d) >>> 0;
    h4 = (h4 + e) >>> 0; h5 = (h5 + f) >>> 0; h6 = (h6 + g) >>> 0; h7 = (h7 + h) >>> 0;
  }

  return [h0, h1, h2, h3, h4, h5, h6, h7].map((n) => n.toString(16).padStart(8, "0")).join("");
}

// ---------------------------------------------------------------------------
// Glob matching & hardcoded exclusions (parity with riftpipe filter.rs/capture.rs)
// ---------------------------------------------------------------------------

type GlobToken =
  | { type: "double_star_slash" }
  | { type: "double_star" }
  | { type: "star" }
  | { type: "question" }
  | { type: "class"; negated: boolean; ranges: [string, string][]; chars: string[] }
  | { type: "literal"; ch: string };

function parseCharClass(chars: string[], start: number): [GlobToken, number] | null {
  let i = start + 1;
  if (i >= chars.length) return null;
  const negated = chars[i] === "!" || chars[i] === "^";
  if (negated) i += 1;
  const ranges: [string, string][] = [];
  const singles: string[] = [];
  const contentStart = i;
  while (i < chars.length) {
    if (chars[i] === "]" && i > contentStart) {
      return [{ type: "class", negated, ranges, chars: singles }, i + 1];
    }
    let c: string;
    if (chars[i] === "\\" && i + 1 < chars.length) {
      i += 1;
      c = chars[i];
    } else {
      c = chars[i];
    }
    if (i + 2 < chars.length && chars[i + 1] === "-" && chars[i + 2] !== "]") {
      ranges.push([c, chars[i + 2]]);
      i += 3;
    } else {
      singles.push(c);
      i += 1;
    }
  }
  return null;
}

function tokenizeGlob(pattern: string): GlobToken[] {
  const chars = Array.from(pattern);
  const tokens: GlobToken[] = [];
  let i = 0;
  while (i < chars.length) {
    const ch = chars[i];
    if (ch === "\\" && i + 1 < chars.length) {
      tokens.push({ type: "literal", ch: chars[i + 1] });
      i += 2;
    } else if (ch === "*") {
      if (i + 1 < chars.length && chars[i + 1] === "*") {
        while (i < chars.length && chars[i] === "*") i += 1;
        if (i < chars.length && chars[i] === "/") {
          tokens.push({ type: "double_star_slash" });
          i += 1;
        } else {
          tokens.push({ type: "double_star" });
        }
      } else {
        tokens.push({ type: "star" });
        i += 1;
      }
    } else if (ch === "?") {
      tokens.push({ type: "question" });
      i += 1;
    } else if (ch === "[") {
      const parsed = parseCharClass(chars, i);
      if (parsed !== null) {
        tokens.push(parsed[0]);
        i = parsed[1];
      } else {
        tokens.push({ type: "literal", ch: "[" });
        i += 1;
      }
    } else {
      tokens.push({ type: "literal", ch });
      i += 1;
    }
  }
  return tokens;
}

function classMatches(negated: boolean, ranges: [string, string][], chars: string[], c: string): boolean {
  if (c === "/") return false;
  const hit = chars.includes(c) || ranges.some(([lo, hi]) => lo <= c && c <= hi);
  return negated ? !hit : hit;
}

/** Pure O(P * T) dynamic-programming glob matcher (zero catastrophic backtracking / ReDoS).
 *  Supports `**\/`, `**`, `*` (single segment), `?`, `[abc]`/`[a-z]`/`[!abc]`, and `\` escapes. */
export function globMatch(pattern: string, text: string): boolean {
  const tokens = tokenizeGlob(pattern);
  const textChars = Array.from(text);
  const n = textChars.length;

  let prev = new Array<boolean>(n + 1).fill(false);
  let next = new Array<boolean>(n + 1).fill(false);
  prev[0] = true;

  for (const tok of tokens) {
    next.fill(false);
    switch (tok.type) {
      case "double_star_slash": {
        let seenPrev = false;
        for (let j = 0; j <= n; j++) {
          if (prev[j]) {
            next[j] = true;
            seenPrev = true;
          } else if (j > 0 && textChars[j - 1] === "/" && seenPrev) {
            next[j] = true;
          }
        }
        break;
      }
      case "double_star": {
        let seenPrev = false;
        for (let j = 0; j <= n; j++) {
          if (prev[j]) seenPrev = true;
          next[j] = seenPrev;
        }
        break;
      }
      case "star": {
        let seenInSeg = false;
        for (let j = 0; j <= n; j++) {
          if (j > 0 && textChars[j - 1] === "/") seenInSeg = false;
          if (prev[j]) seenInSeg = true;
          next[j] = seenInSeg;
        }
        break;
      }
      case "question": {
        for (let j = 1; j <= n; j++) {
          if (textChars[j - 1] !== "/" && prev[j - 1]) next[j] = true;
        }
        break;
      }
      case "class": {
        for (let j = 1; j <= n; j++) {
          if (prev[j - 1] && classMatches(tok.negated, tok.ranges, tok.chars, textChars[j - 1])) {
            next[j] = true;
          }
        }
        break;
      }
      case "literal": {
        for (let j = 1; j <= n; j++) {
          if (prev[j - 1] && textChars[j - 1] === tok.ch) next[j] = true;
        }
        break;
      }
    }
    const tmp = prev;
    prev = next;
    next = tmp;
  }

  return prev[n];
}

/** Hardcoded non-overridable security and recursion exclusions. */
export function isExcludedCapturePath(path: string): boolean {
  if (path.length === 0 || path.includes("\\")) return true;
  if (
    path === "events" ||
    path.startsWith("events/") ||
    path.endsWith("/events") ||
    path.includes("/events/")
  ) {
    return true;
  }
  if (path.endsWith(".wal")) return true;
  return path.split("/").some((seg) => seg.length === 0 || seg.startsWith("."));
}

/** Resolve the active {@link CaptureRule} for `path`, or `null` if excluded, unmatched, or `off`. */
export function matchRule(config: CaptureConfig, path: string): CaptureRule | null {
  if (isExcludedCapturePath(path)) return null;
  for (const rule of config.rules) {
    if (globMatch(rule.pattern, path)) {
      return rule.format === "off" ? null : rule;
    }
  }
  return null;
}

// ---------------------------------------------------------------------------
// Value helpers
// ---------------------------------------------------------------------------

function truncateChars(s: string, maxChars: number): string {
  if (s.length <= maxChars) return s;
  const chars = Array.from(s);
  return chars.length <= maxChars ? s : chars.slice(0, maxChars).join("");
}

function truncateValue(v: CaptureValue, maxChars: number): CaptureValue {
  if (typeof v === "string") return truncateChars(v, maxChars);
  if (Array.isArray(v)) return v.map((item) => truncateValue(item, maxChars));
  if (v !== null && typeof v === "object") {
    const out: Record<string, CaptureValue> = {};
    for (const k of Object.keys(v).sort()) {
      setProp(out, k, truncateValue(v[k], maxChars));
    }
    return out;
  }
  return v;
}

function setProp(obj: Record<string, CaptureValue>, key: string, val: CaptureValue): void {
  Object.defineProperty(obj, key, {
    value: val,
    enumerable: true,
    writable: true,
    configurable: true,
  });
}

function valuesEqual(a: CaptureValue, b: CaptureValue): boolean {
  if (Object.is(a, b)) return true;
  if (typeof a === "number" && typeof b === "number") return a === b;
  if (Array.isArray(a) && Array.isArray(b)) {
    if (a.length !== b.length) return false;
    for (let i = 0; i < a.length; i++) {
      if (!valuesEqual(a[i], b[i])) return false;
    }
    return true;
  }
  if (a !== null && b !== null && typeof a === "object" && typeof b === "object" && !Array.isArray(a) && !Array.isArray(b)) {
    const aKeys = Object.keys(a);
    const bKeys = Object.keys(b);
    if (aKeys.length !== bKeys.length) return false;
    for (const k of aKeys) {
      if (!Object.prototype.hasOwnProperty.call(b, k)) return false;
      if (!valuesEqual(a[k], b[k])) return false;
    }
    return true;
  }
  return false;
}

function arraysEqual(a: readonly string[], b: readonly string[]): boolean {
  if (a.length !== b.length) return false;
  for (let i = 0; i < a.length; i++) {
    if (a[i] !== b[i]) return false;
  }
  return true;
}

// ---------------------------------------------------------------------------
// Snapshot extractors
// ---------------------------------------------------------------------------

/** Extract a compact {@link Snapshot} for `bytes` according to `format`. Returns `null` for `"off"`. */
export function extractSnapshot(bytes: Uint8Array, format: CaptureFormat): Snapshot | null {
  if (format === "off") return null;
  if (format === "blob") return extractBlobSnapshot(bytes);
  if (format === "record") return extractRecordSnapshot(bytes);
  if (format === "kv_toml") return extractKvTomlSnapshot(bytes);
  return extractMarkdownSnapshot(bytes, format.markdown);
}

/** Extract a {@link RecordSnapshot} from a flat `row.toml` record via `rows.ts`. */
export function extractRecordSnapshot(bytes: Uint8Array): RecordSnapshot {
  const text = UTF8_DECODER.decode(bytes);
  const raw = parseRawRow(text);
  const fields = new Map<string, CaptureValue>();
  for (const k of Object.keys(raw).sort()) {
    const decoded = decodeValue(raw[k]);
    if (decoded !== null) {
      fields.set(k, truncateValue(decoded, MAX_VALUE_CHARS));
    }
  }
  return { kind: "record", fields };
}

function stripInlineComment(s: string): string {
  let inDouble = false;
  let inSingle = false;
  let escaped = false;
  for (let i = 0; i < s.length; i++) {
    const ch = s[i];
    if (escaped) {
      escaped = false;
      continue;
    }
    if (inDouble) {
      if (ch === "\\") escaped = true;
      else if (ch === '"') inDouble = false;
      continue;
    }
    if (inSingle) {
      if (ch === "'") inSingle = false;
      continue;
    }
    if (ch === '"') inDouble = true;
    else if (ch === "'") inSingle = true;
    else if (ch === "#") return s.slice(0, i).trimEnd();
  }
  return s.trimEnd();
}

const NUMERIC_UNDERSCORE_RE = /^[0-9+\-._eE]+$/;

function decodeKvTomlValue(raw: string): CaptureValue {
  const s = raw.trim();
  if (s.length >= 2 && s.startsWith("'") && s.endsWith("'")) {
    return s.slice(1, -1);
  }
  if (s.length >= 2 && s.startsWith('"') && s.endsWith('"')) {
    return decodeValue(s) ?? s;
  }
  if (s.includes("_") && NUMERIC_UNDERSCORE_RE.test(s)) {
    const compact = s.replaceAll("_", "");
    const decoded = decodeValue(compact);
    if (typeof decoded === "number") return decoded;
  }
  return decodeValue(s) ?? s;
}

/** Extract a {@link RecordSnapshot} from a flat key-value TOML file (capped at 8 KiB). */
export function extractKvTomlSnapshot(bytes: Uint8Array): RecordSnapshot {
  const fields = new Map<string, CaptureValue>();
  if (bytes.byteLength > MAX_KV_TOML_BYTES) {
    return { kind: "kv_toml", fields };
  }
  const text = UTF8_DECODER.decode(bytes);
  const unsorted = new Map<string, CaptureValue>();
  for (const rawLine of text.split("\n")) {
    const line = rawLine.trim();
    if (line.length === 0 || line.startsWith("#")) continue;
    if (line.startsWith("[")) break;
    const eq = line.indexOf("=");
    if (eq < 0) continue;
    const key = line.slice(0, eq).trim();
    if (key.length === 0 || key.startsWith("#")) continue;
    const valStr = stripInlineComment(line.slice(eq + 1).trim());
    if (valStr.length === 0) continue;
    unsorted.set(key, truncateValue(decodeKvTomlValue(valStr), MAX_VALUE_CHARS));
  }
  for (const k of [...unsorted.keys()].sort()) {
    fields.set(k, unsorted.get(k)!);
  }
  return { kind: "kv_toml", fields };
}

function splitFirstLine(s: string): [string, string] | null {
  const idx = s.indexOf("\n");
  if (idx < 0) return null;
  const raw = s.slice(0, idx);
  const line = raw.endsWith("\r") ? raw.slice(0, -1) : raw;
  return [line, s.slice(idx + 1)];
}

function trimTrailingSpacesTabs(s: string): string {
  let end = s.length;
  while (end > 0 && (s[end - 1] === " " || s[end - 1] === "\t")) end -= 1;
  return s.slice(0, end);
}

function splitYamlFrontmatter(text: string): [Map<string, CaptureValue>, string] {
  const first = splitFirstLine(text);
  if (first === null) return [new Map(), text];
  const [firstLine, rest] = first;
  if (trimTrailingSpacesTabs(firstLine) !== "---") return [new Map(), text];

  let offset = 0;
  let foundEnd: [number, number] | null = null;
  let cursor = rest;
  while (cursor.length > 0) {
    const next = splitFirstLine(cursor);
    const line = next !== null ? next[0] : cursor;
    const after = next !== null ? next[1] : "";
    const lineLen = cursor.length - after.length;
    const trimmed = trimTrailingSpacesTabs(line);
    if (trimmed === "---" || trimmed === "...") {
      foundEnd = [offset, offset + lineLen];
      break;
    }
    offset += lineLen;
    cursor = after;
  }

  if (foundEnd === null) return [new Map(), text];
  const [fmEnd, bodyStart] = foundEnd;
  const fmBlock = rest.slice(0, fmEnd);
  const body = rest.slice(bodyStart);
  if (UTF8_ENCODER.encode(fmBlock).byteLength > MAX_FRONTMATTER_BYTES) {
    return [new Map(), body];
  }

  const unsorted = new Map<string, CaptureValue>();
  for (const rawLine of fmBlock.split("\n")) {
    const line = rawLine.endsWith("\r") ? rawLine.slice(0, -1) : rawLine;
    if (line.length === 0 || line.startsWith(" ") || line.startsWith("\t") || line.startsWith("#")) {
      continue;
    }
    const colon = line.indexOf(":");
    if (colon < 0) continue;
    const key = line.slice(0, colon).trim();
    if (key.length === 0) continue;
    const valStr = stripInlineComment(line.slice(colon + 1).trim());
    const cv: CaptureValue =
      valStr.length === 0 || valStr === "null" || valStr === "~"
        ? null
        : truncateValue(decodeKvTomlValue(valStr), MAX_VALUE_CHARS);
    unsorted.set(key, cv);
  }
  const fields = new Map<string, CaptureValue>();
  for (const k of [...unsorted.keys()].sort()) {
    fields.set(k, unsorted.get(k)!);
  }
  return [fields, body];
}

function stripUpTo3Spaces(line: string): string | null {
  let spaces = 0;
  while (spaces < line.length && line[spaces] === " ") spaces += 1;
  if (spaces > 3) return null;
  return line.slice(spaces);
}

function parseOpeningFence(line: string): [string, number] | null {
  const trimmed = stripUpTo3Spaces(line);
  if (trimmed === null || trimmed.length === 0) return null;
  const first = trimmed[0];
  if (first !== "`" && first !== "~") return null;
  let count = 0;
  while (count < trimmed.length && trimmed[count] === first) count += 1;
  if (count < 3) return null;
  if (first === "`" && trimmed.slice(count).includes("`")) return null;
  return [first, count];
}

function isClosingFence(line: string, fch: string, flen: number): boolean {
  const trimmed = stripUpTo3Spaces(line);
  if (trimmed === null) return false;
  let count = 0;
  while (count < trimmed.length && trimmed[count] === fch) count += 1;
  if (count < flen) return false;
  for (let i = count; i < trimmed.length; i++) {
    if (trimmed[i] !== " " && trimmed[i] !== "\t") return false;
  }
  return true;
}

function parseAtxHeading(line: string): [number, string] | null {
  const trimmed = stripUpTo3Spaces(line);
  if (trimmed === null) return null;
  let hashes = 0;
  while (hashes < trimmed.length && trimmed[hashes] === "#") hashes += 1;
  if (hashes === 0 || hashes > 6) return null;
  const rest = trimmed.slice(hashes);
  if (rest.length > 0 && rest[0] !== " " && rest[0] !== "\t") return null;
  let title = rest.trim();
  let end = title.length;
  while (end > 0 && title[end - 1] === "#") end -= 1;
  if (end < title.length) {
    const withoutHashes = title.slice(0, end);
    if (
      withoutHashes.length === 0 ||
      withoutHashes.endsWith(" ") ||
      withoutHashes.endsWith("\t")
    ) {
      title = withoutHashes.trimEnd();
    }
  }
  return [hashes, title];
}

/** Extract a {@link MarkdownSnapshot} (ATX `# H1`, `## H2`, optional YAML frontmatter, body hash, bytes). */
export function extractMarkdownSnapshot(bytes: Uint8Array, opts: MarkdownOptions): MarkdownSnapshot {
  let text = UTF8_DECODER.decode(bytes);
  if (text.startsWith("\uFEFF")) text = text.slice(1);

  const [frontmatter, bodyText] = opts.frontmatter ? splitYamlFrontmatter(text) : [new Map<string, CaptureValue>(), text];

  let heading: string | null = null;
  const sections: string[] = [];
  const list_items: string[] = [];
  const bodyChunks: string[] = [];
  let fence: [string, number] | null = null;

  let hasBody = false;
  let pendingBlanks = 0;
  let afterStrippedHeading = false;

  const lines = bodyText.length === 0 ? [] : bodyText.split("\n");
  // Match Rust's str::lines(): a trailing '\n' does not produce a final empty line.
  if (lines.length > 0 && lines[lines.length - 1] === "") lines.pop();

  for (const rawLine of lines) {
    const line = rawLine.endsWith("\r") ? rawLine.slice(0, -1) : rawLine;
    if (fence !== null) {
      if (isClosingFence(line, fence[0], fence[1])) fence = null;
      bodyChunks.push(line, "\n");
      continue;
    }
    const opened = parseOpeningFence(line);
    if (opened !== null) {
      if (hasBody) {
        for (let i = 0; i < pendingBlanks; i++) bodyChunks.push("\n");
      }
      pendingBlanks = 0;
      afterStrippedHeading = false;
      hasBody = true;
      fence = opened;
      bodyChunks.push(line, "\n");
      continue;
    }

    const atx = parseAtxHeading(line);
    if (atx !== null) {
      const [level, title] = atx;
      if (level === 1 && opts.heading && heading === null) {
        if (title.length > 0) heading = truncateChars(title, MAX_HEADING_CHARS);
        afterStrippedHeading = true;
        continue;
      }
      if (level === 2 && opts.sections) {
        if (title.length > 0 && sections.length < MAX_SECTIONS) {
          sections.push(truncateChars(title, MAX_SECTION_CHARS));
        }
        afterStrippedHeading = true;
        continue;
      }
    }

    if (opts.list_items) {
      const rest = line.startsWith("- ") ? line.slice(2) : line.startsWith("* ") ? line.slice(2) : null;
      if (rest !== null) {
        const item = rest.trim();
        if (item.length > 0) {
          if (list_items.length < MAX_LIST_ITEMS) {
            list_items.push(truncateChars(item, MAX_LIST_ITEM_CHARS));
          }
          afterStrippedHeading = true;
          continue;
        }
      }
    }

    if (line.trim().length === 0) {
      if (!afterStrippedHeading && hasBody) pendingBlanks += 1;
      continue;
    }

    if (hasBody) {
      for (let i = 0; i < pendingBlanks; i++) bodyChunks.push("\n");
    }
    pendingBlanks = 0;
    afterStrippedHeading = false;
    hasBody = true;
    bodyChunks.push(line, "\n");
  }

  return {
    kind: "markdown",
    heading,
    sections,
    list_items,
    frontmatter,
    bodyHash: sha256Hex(UTF8_ENCODER.encode(bodyChunks.join(""))),
    bytes: bytes.byteLength,
  };
}

/** Extract a {@link BlobSnapshot} (byte length + content hash). */
export function extractBlobSnapshot(bytes: Uint8Array): BlobSnapshot {
  return {
    kind: "blob",
    bytes: bytes.byteLength,
    hash: sha256Hex(bytes),
  };
}

// ---------------------------------------------------------------------------
// Diff engine
// ---------------------------------------------------------------------------

function filterAndCapFields(
  fields: Map<string, CaptureValue>,
  ignoreFields: readonly string[],
): Record<string, CaptureValue> {
  const out: Record<string, CaptureValue> = {};
  let count = 0;
  for (const k of [...fields.keys()].sort()) {
    if (count >= MAX_FIELDS_PER_EVENT) break;
    if (ignoreFields.includes(k)) continue;
    setProp(out, k, truncateValue(fields.get(k)!, MAX_VALUE_CHARS));
    count += 1;
  }
  return out;
}

function diffFieldMaps(
  before: Map<string, CaptureValue>,
  after: Map<string, CaptureValue>,
  ignoreFields: readonly string[],
): Record<string, CaptureValue> | null {
  const setObj: Record<string, CaptureValue> = {};
  const removedObj: Record<string, CaptureValue> = {};
  let setCount = 0;
  let removedCount = 0;
  let totalCount = 0;

  for (const k of [...after.keys()].sort()) {
    if (totalCount >= MAX_FIELDS_PER_EVENT) break;
    if (ignoreFields.includes(k)) continue;
    const afterV = after.get(k)!;
    if (!before.has(k)) {
      setProp(setObj, k, { to: truncateValue(afterV, MAX_VALUE_CHARS) });
      setCount += 1;
      totalCount += 1;
    } else {
      const beforeV = before.get(k)!;
      if (!valuesEqual(beforeV, afterV)) {
        setProp(setObj, k, {
          from: truncateValue(beforeV, MAX_VALUE_CHARS),
          to: truncateValue(afterV, MAX_VALUE_CHARS),
        });
        setCount += 1;
        totalCount += 1;
      }
    }
  }

  for (const k of [...before.keys()].sort()) {
    if (totalCount >= MAX_FIELDS_PER_EVENT) break;
    if (ignoreFields.includes(k)) continue;
    if (!after.has(k)) {
      setProp(removedObj, k, truncateValue(before.get(k)!, MAX_VALUE_CHARS));
      removedCount += 1;
      totalCount += 1;
    }
  }

  if (setCount === 0 && removedCount === 0) return null;

  const payload: Record<string, CaptureValue> = {};
  if (setCount > 0) payload.set = setObj;
  if (removedCount > 0) payload.removed = removedObj;
  return payload;
}

function markdownOptsFor(format: CaptureFormat): MarkdownOptions {
  return typeof format === "object" && "markdown" in format ? format.markdown : {};
}

function buildEventData(
  path: string,
  batch: string | undefined,
  payload: Record<string, CaptureValue>,
  context: Record<string, CaptureValue>,
): Record<string, CaptureValue> {
  const data: Record<string, CaptureValue> = {};
  for (const k of Object.keys(context).sort()) {
    if (
      RESERVED_FIELDS.has(k) ||
      k === "path" ||
      k === "batch" ||
      Object.prototype.hasOwnProperty.call(payload, k)
    ) {
      continue;
    }
    setProp(data, k, context[k]);
  }
  data.path = path;
  if (batch !== undefined) data.batch = batch;
  for (const k of Object.keys(payload).sort()) {
    if (RESERVED_FIELDS.has(k)) continue;
    setProp(data, k, payload[k]);
  }
  return data;
}

/** Pure diff engine: compare `before` and `after` snapshots under `rule` and produce a
 *  {@link CapturedEvent}, or `null` if the mutation is a no-op or only changed ignored fields. */
export function diffSnapshots(
  before: Snapshot | null,
  after: Snapshot | null,
  rule: CaptureRule,
  logDir: string,
  path: string,
  batch: string | undefined,
  context: Record<string, CaptureValue> = {},
): CapturedEvent | null {
  const ignoreFields = rule.ignore_fields ?? [];
  let kind: CaptureEventKind;
  let payload: Record<string, CaptureValue>;

  if (before === null && after === null) {
    return null;
  } else if (before === null && after !== null && (after.kind === "record" || after.kind === "kv_toml")) {
    kind = KIND_RECORD_CREATE;
    payload = { fields: filterAndCapFields(after.fields, ignoreFields) };
  } else if (
    before !== null &&
    after !== null &&
    (before.kind === "record" || before.kind === "kv_toml") &&
    (after.kind === "record" || after.kind === "kv_toml")
  ) {
    const diff = diffFieldMaps(before.fields, after.fields, ignoreFields);
    if (diff === null) return null;
    kind = KIND_RECORD_UPDATE;
    payload = diff;
  } else if (before !== null && after === null && (before.kind === "record" || before.kind === "kv_toml")) {
    kind = KIND_RECORD_DELETE;
    payload = { fields: filterAndCapFields(before.fields, ignoreFields) };
  } else if (before === null && after !== null && after.kind === "markdown") {
    const opts = markdownOptsFor(rule.format);
    kind = KIND_FILE_CREATE;
    payload = { bytes: after.bytes };
    if (opts.heading && after.heading !== null) payload.heading = after.heading;
    if (opts.sections && after.sections.length > 0) payload.sections = [...after.sections];
    if (opts.list_items && after.list_items.length > 0) payload.listItems = [...after.list_items];
    if (opts.frontmatter) {
      const fm = filterAndCapFields(after.frontmatter, ignoreFields);
      if (Object.keys(fm).length > 0) payload.frontmatter = fm;
    }
  } else if (before !== null && after !== null && before.kind === "markdown" && after.kind === "markdown") {
    const opts = markdownOptsFor(rule.format);
    payload = {};
    if (opts.heading && before.heading !== after.heading) {
      const diff: Record<string, CaptureValue> = {};
      if (before.heading !== null) diff.from = before.heading;
      if (after.heading !== null) diff.to = after.heading;
      payload.heading = diff;
    }
    if (opts.sections && !arraysEqual(before.sections, after.sections)) {
      payload.sections = { from: [...before.sections], to: [...after.sections] };
    }
    if (opts.list_items && !arraysEqual(before.list_items, after.list_items)) {
      payload.listItems = { from: [...before.list_items], to: [...after.list_items] };
    }
    if (opts.frontmatter) {
      const fmDiff = diffFieldMaps(before.frontmatter, after.frontmatter, ignoreFields);
      if (fmDiff !== null) payload.frontmatter = fmDiff;
    }
    if (before.bodyHash !== after.bodyHash) {
      payload.bodyChanged = true;
    }
    if (Object.keys(payload).length === 0) return null;
    kind = KIND_FILE_UPDATE;
  } else if (before !== null && after === null && before.kind === "markdown") {
    const opts = markdownOptsFor(rule.format);
    kind = KIND_FILE_DELETE;
    payload = {};
    if (opts.heading && before.heading !== null) payload.heading = before.heading;
    if (opts.sections && before.sections.length > 0) payload.sections = [...before.sections];
    if (opts.list_items && before.list_items.length > 0) payload.listItems = [...before.list_items];
  } else if (before === null && after !== null && after.kind === "blob") {
    kind = KIND_FILE_CREATE;
    payload = { bytes: after.bytes };
  } else if (before !== null && after !== null && before.kind === "blob" && after.kind === "blob") {
    if (before.hash === after.hash) return null;
    kind = KIND_FILE_UPDATE;
    payload = { bytes: after.bytes, changed: true };
  } else if (before !== null && after === null && before.kind === "blob") {
    kind = KIND_FILE_DELETE;
    payload = {};
  } else {
    return null;
  }

  const ctxCopy: Record<string, CaptureValue> = { ...context };
  const ev: CapturedEvent = {
    logDir,
    kind,
    path,
    payload,
    context: ctxCopy,
    data: buildEventData(path, batch, payload, ctxCopy),
  };
  if (batch !== undefined) ev.batch = batch;
  return ev;
}

// ---------------------------------------------------------------------------
// Coalescing & batching state machine
// ---------------------------------------------------------------------------

interface PendingEntry {
  scope: string;
  logDir: string;
  path: string;
  rule: CaptureRule;
  baseline: Snapshot | null;
  latest: Snapshot | null;
  context: Record<string, CaptureValue>;
  firstMs: number;
  dueMs: number;
}

interface ActiveBatch {
  id: string;
  depth: number;
  buffered: CapturedEvent[];
}

function computeDueMs(firstMs: number, nowMs: number, settleMs: number, maxWaitMs: number): number {
  const target = nowMs + settleMs;
  return maxWaitMs > 0 ? Math.min(target, firstMs + maxWaitMs) : target;
}

function pendingKey(scope: string, logDir: string, path: string): string {
  return `${scope}\0${logDir}\0${path}`;
}

/** Pure, sans-I/O coalescing and batching state machine for auto-captured events. */
export class CaptureCoalescer {
  private readonly pending = new Map<string, PendingEntry>();
  private readonly batches = new Map<string, ActiveBatch>();
  private nextBatchSeq = 0;

  /** Number of currently unsettled pending paths across all scopes. */
  pendingLen(): number {
    return this.pending.size;
  }

  /** Earliest `dueMs` among pending entries for `scope`, if any. */
  nextDueMs(scope: string): number | null {
    let min: number | null = null;
    for (const entry of this.pending.values()) {
      if (entry.scope === scope && (min === null || entry.dueMs < min)) {
        min = entry.dueMs;
      }
    }
    return min;
  }

  /** Begin a multi-file batch in `scope` and return its batch token (re-entrant). */
  beginBatch(scope: string): string {
    const active = this.batches.get(scope);
    if (active !== undefined) {
      active.depth += 1;
      return active.id;
    }
    this.nextBatchSeq += 1;
    const id = `b${this.nextBatchSeq}`;
    this.batches.set(scope, { id, depth: 1, buffered: [] });
    return id;
  }

  /** End a batch previously opened with {@link beginBatch}. Flushes on outermost close. */
  endBatch(scope: string, token: string): CapturedEvent[] {
    const active = this.batches.get(scope);
    if (active === undefined || active.id !== token) return [];
    active.depth = Math.max(0, active.depth - 1);
    if (active.depth > 0) return [];
    this.batches.delete(scope);
    return active.buffered;
  }

  /** Record a local file write (`beforeBytes = null` for newly created files). */
  recordWrite(
    config: CaptureConfig,
    scope: string,
    logDir: string,
    path: string,
    beforeBytes: Uint8Array | null,
    afterBytes: Uint8Array,
    nowMs: number,
  ): CaptureAction {
    const rule = matchRule(config, path);
    if (rule === null) return { action: "none" };
    const after = extractSnapshot(afterBytes, rule.format);
    if (after === null) return { action: "none" };

    const key = pendingKey(scope, logDir, path);
    const context = config.context ?? {};

    const active = this.batches.get(scope);
    if (active !== undefined) {
      const prev = this.pending.get(key);
      if (prev !== undefined) this.pending.delete(key);
      const baseline = prev !== undefined
        ? prev.baseline
        : beforeBytes !== null ? extractSnapshot(beforeBytes, rule.format) : null;
      const ev = diffSnapshots(baseline, after, rule, logDir, path, active.id, context);
      if (ev !== null) active.buffered.push(ev);
      return { action: "none" };
    }

    const settleMs = rule.settle_ms ?? 0;
    const maxWaitMs = rule.max_wait_ms ?? 0;

    if (settleMs === 0) {
      const prev = this.pending.get(key);
      if (prev !== undefined) this.pending.delete(key);
      const baseline = prev !== undefined
        ? prev.baseline
        : beforeBytes !== null ? extractSnapshot(beforeBytes, rule.format) : null;
      const ev = diffSnapshots(baseline, after, rule, logDir, path, undefined, context);
      return ev !== null ? { action: "emit_now", event: ev } : { action: "none" };
    }

    const existing = this.pending.get(key);
    if (existing !== undefined) {
      existing.latest = after;
      existing.context = { ...context };
      existing.rule = rule;
      existing.dueMs = computeDueMs(existing.firstMs, nowMs, settleMs, maxWaitMs);
      return { action: "schedule_wake", dueMs: existing.dueMs };
    }

    const baseline = beforeBytes !== null ? extractSnapshot(beforeBytes, rule.format) : null;
    if (diffSnapshots(baseline, after, rule, logDir, path, undefined, context) === null) {
      return { action: "none" };
    }

    const dueMs = computeDueMs(nowMs, nowMs, settleMs, maxWaitMs);
    this.pending.set(key, {
      scope,
      logDir,
      path,
      rule,
      baseline,
      latest: after,
      context: { ...context },
      firstMs: nowMs,
      dueMs,
    });
    return { action: "schedule_wake", dueMs };
  }

  /** Record a local file deletion (`beforeBytes` = bytes present immediately before delete). */
  recordDelete(
    config: CaptureConfig,
    scope: string,
    logDir: string,
    path: string,
    beforeBytes: Uint8Array | null,
    _nowMs: number,
  ): CaptureAction {
    const rule = matchRule(config, path);
    if (rule === null) return { action: "none" };

    const key = pendingKey(scope, logDir, path);
    const context = config.context ?? {};

    let deleteSnap: Snapshot | null;
    const prev = this.pending.get(key);
    if (prev !== undefined) {
      this.pending.delete(key);
      if (prev.baseline === null) return { action: "none" };
      deleteSnap = prev.latest ?? prev.baseline;
    } else {
      deleteSnap = beforeBytes !== null ? extractSnapshot(beforeBytes, rule.format) : null;
    }

    if (deleteSnap === null) return { action: "none" };

    const active = this.batches.get(scope);
    if (active !== undefined) {
      const ev = diffSnapshots(deleteSnap, null, rule, logDir, path, active.id, context);
      if (ev !== null) active.buffered.push(ev);
      return { action: "none" };
    }

    const ev = diffSnapshots(deleteSnap, null, rule, logDir, path, undefined, context);
    return ev !== null ? { action: "emit_now", event: ev } : { action: "none" };
  }

  /** Drop other scopes' pending state, then drain all entries in `activeScope` with `dueMs <= nowMs`. */
  pollDue(activeScope: string, nowMs: number): CapturedEvent[] {
    this.dropOtherScopes(activeScope);
    const dueKeys: string[] = [];
    for (const [k, entry] of this.pending) {
      if (entry.scope === activeScope && entry.dueMs <= nowMs) dueKeys.push(k);
    }
    return this.drainKeys(dueKeys);
  }

  /** Immediately flush all pending unsettled entries for `scope`. */
  flushScope(scope: string): CapturedEvent[] {
    const keys: string[] = [];
    for (const [k, entry] of this.pending) {
      if (entry.scope === scope) keys.push(k);
    }
    return this.drainKeys(keys);
  }

  /** Drain and return any buffered events from an open batch in `scope`. */
  drainBatches(scope: string): CapturedEvent[] {
    const active = this.batches.get(scope);
    if (active === undefined) return [];
    this.batches.delete(scope);
    return active.buffered;
  }

  /** Drop all pending entries and open batches whose scope does not match `activeScope`. */
  dropOtherScopes(activeScope: string): void {
    for (const [k, entry] of this.pending) {
      if (entry.scope !== activeScope) this.pending.delete(k);
    }
    for (const s of this.batches.keys()) {
      if (s !== activeScope) this.batches.delete(s);
    }
  }

  private drainKeys(keys: string[]): CapturedEvent[] {
    keys.sort();
    const out: CapturedEvent[] = [];
    for (const k of keys) {
      const entry = this.pending.get(k);
      if (entry === undefined) continue;
      this.pending.delete(k);
      const ev = diffSnapshots(
        entry.baseline,
        entry.latest,
        entry.rule,
        entry.logDir,
        entry.path,
        undefined,
        entry.context,
      );
      if (ev !== null) out.push(ev);
    }
    return out;
  }
}
