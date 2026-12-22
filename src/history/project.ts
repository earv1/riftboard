// Pure auto-capture event projector: translates raw riftpipe `record.*` and `file.*` events
// into riftboard's canonical semantic events (`card.*`, `comment.*`, `attachment.*`, `column.*`,
// `board.*`), while passing legacy and unrecognized events through unchanged.
// Zero DOM / WASM imports — runs under `deno test` in isolation.

import type { HistoryEvent } from "./history.ts";
import { TAG_FIELD_PREFIX } from "../tags.ts";

export const AUTO_CAPTURE_KINDS = [
  "record.create",
  "record.update",
  "record.delete",
  "file.create",
  "file.update",
  "file.delete",
] as const;

const AUTO_CAPTURE_KIND_SET: ReadonlySet<string> = new Set(AUTO_CAPTURE_KINDS);

const PROVENANCE_KEYS = ["author", "client", "clientVersion", "scope"] as const;

const UNBATCHED_CREATE_WINDOW_MS = 2000;

export function isAutoCaptureEvent(e: HistoryEvent): boolean {
  return AUTO_CAPTURE_KIND_SET.has(e.kind);
}

export function pathCardId(path: string): { area: "tickets" | "archive"; id: string; rest: string } | null {
  const m = /^(tickets|archive)\/([^/]+)\/(.+)$/.exec(path);
  if (!m) return null;
  return { area: m[1] as "tickets" | "archive", id: m[2], rest: m[3] };
}

function asRecord(x: unknown): Record<string, unknown> | null {
  return typeof x === "object" && x !== null && !Array.isArray(x) ? (x as Record<string, unknown>) : null;
}

function asString(x: unknown): string | undefined {
  return typeof x === "string" ? x : undefined;
}

function asStringArray(x: unknown): string[] | null {
  if (!Array.isArray(x)) return null;
  for (const item of x) {
    if (typeof item !== "string") return null;
  }
  return x as string[];
}

function withProvenance(src: HistoryEvent, kind: string, data: Record<string, unknown>): HistoryEvent {
  const out: HistoryEvent = { ts: src.ts, device: src.device, kind };
  for (const k of PROVENANCE_KEYS) {
    if (src[k] !== undefined) out[k] = src[k];
  }
  for (const [k, v] of Object.entries(data)) {
    if (v !== undefined) out[k] = v;
  }
  return out;
}

function arraysEqual(a: readonly string[], b: readonly string[]): boolean {
  if (a.length !== b.length) return false;
  for (let i = 0; i < a.length; i++) {
    if (a[i] !== b[i]) return false;
  }
  return true;
}

type ColumnDiff =
  | { kind: "column.rename"; from: string; to: string }
  | { kind: "column.add"; column: string }
  | { kind: "column.remove"; column: string }
  | { kind: "column.move"; column: string; to: number };

function diffColumns(from: readonly string[], to: readonly string[]): ColumnDiff | null {
  if (arraysEqual(from, to)) return null;

  if (from.length === to.length) {
    const diffIdx: number[] = [];
    for (let i = 0; i < from.length; i++) {
      if (from[i] !== to[i]) diffIdx.push(i);
    }
    if (diffIdx.length === 1) {
      const i = diffIdx[0];
      return { kind: "column.rename", from: from[i], to: to[i] };
    }
    // Check single-element move (same multiset).
    const sortedFrom = [...from].sort();
    const sortedTo = [...to].sort();
    if (arraysEqual(sortedFrom, sortedTo)) {
      for (let oldIdx = 0; oldIdx < from.length; oldIdx++) {
        const col = from[oldIdx];
        const without = [...from.slice(0, oldIdx), ...from.slice(oldIdx + 1)];
        for (let newIdx = 0; newIdx <= without.length; newIdx++) {
          if (newIdx === oldIdx) continue;
          const candidate = [...without.slice(0, newIdx), col, ...without.slice(newIdx)];
          if (arraysEqual(candidate, to)) {
            return { kind: "column.move", column: col, to: newIdx };
          }
        }
      }
    }
    return null;
  }

  if (to.length === from.length + 1) {
    for (let i = 0; i < to.length; i++) {
      const candidate = [...to.slice(0, i), ...to.slice(i + 1)];
      if (arraysEqual(candidate, from)) {
        return { kind: "column.add", column: to[i] };
      }
    }
    return null;
  }

  if (from.length === to.length + 1) {
    for (let i = 0; i < from.length; i++) {
      const candidate = [...from.slice(0, i), ...from.slice(i + 1)];
      if (arraysEqual(candidate, to)) {
        return { kind: "column.remove", column: from[i] };
      }
    }
    return null;
  }

  return null;
}

function extractRowCreateFields(fields: Record<string, unknown> | null): {
  column: string;
  tags: string[];
  assignee?: string;
} {
  const f = fields ?? {};
  const column = asString(f.column) ?? "?";
  const assignee = asString(f.assignee);
  const tags: string[] = [];
  for (const [k, v] of Object.entries(f)) {
    if (k.startsWith(TAG_FIELD_PREFIX) && v === true) {
      tags.push(k.slice(TAG_FIELD_PREFIX.length));
    }
  }
  tags.sort();
  return { column, tags, assignee };
}

function projectRowUpdate(e: HistoryEvent, id: string): HistoryEvent[] {
  const set = asRecord(e.set);
  const removedMap = asRecord(e.removed);
  const setKeys = set ? Object.keys(set) : [];
  const removedKeys = removedMap ? Object.keys(removedMap) : [];

  if (setKeys.length === 0 && removedKeys.length === 0) return [];

  const out: HistoryEvent[] = [];
  let moved = false;

  // 1. Column move
  const colEntry = asRecord(set?.column);
  const toCol = asString(colEntry?.to);
  const fromCol = asString(colEntry?.from);
  if (toCol !== undefined && toCol !== fromCol) {
    moved = true;
    out.push(withProvenance(e, "card.move", { id, from: fromCol ?? "Unknown", to: toCol }));
  }

  // A row losing its `column` field was wiped or corrupted — don't project
  // its removed fields as intentional unassign/untag edits (preserves lastKnownRow).
  if (removedMap && "column" in removedMap) return [e];

  // 2. Tag changes
  const addedSet = new Set<string>();
  const removedSet = new Set<string>();
  if (set) {
    for (const [k, v] of Object.entries(set)) {
      if (!k.startsWith(TAG_FIELD_PREFIX)) continue;
      const tag = k.slice(TAG_FIELD_PREFIX.length);
      const entry = asRecord(v);
      if (entry?.to === true) addedSet.add(tag);
      else if (entry?.to === false) removedSet.add(tag);
    }
  }
  if (removedMap) {
    for (const [k, v] of Object.entries(removedMap)) {
      if (!k.startsWith(TAG_FIELD_PREFIX)) continue;
      if (v === true) removedSet.add(k.slice(TAG_FIELD_PREFIX.length));
    }
  }
  const added = [...addedSet].sort();
  const removed = [...removedSet].sort();
  if (added.length > 0 || removed.length > 0) {
    out.push(withProvenance(e, "card.tag", { id, added, removed }));
  }

  // 3. Assignee
  if (set && "assignee" in set) {
    const entry = asRecord(set.assignee);
    if (typeof entry?.to === "string") {
      out.push(withProvenance(e, "card.assign", { id, assignee: entry.to }));
    } else if (entry?.to === null) {
      out.push(withProvenance(e, "card.assign", { id, assignee: null }));
    }
  } else if (removedMap && "assignee" in removedMap) {
    out.push(withProvenance(e, "card.assign", { id, assignee: null }));
  }

  // 4. Done checkbox (only when column did not change)
  if (!moved && set && "done" in set) {
    const doneEntry = asRecord(set.done);
    if (typeof doneEntry?.to === "boolean" && doneEntry.to !== doneEntry.from) {
      out.push(withProvenance(e, "card.check", { id, done: doneEntry.to }));
    }
  }

  if (out.length > 0) return out;

  // Suppress position-only diffs (if any slipped through unignored).
  const onlyPosition =
    setKeys.every((k) => k === "position") &&
    removedKeys.every((k) => k === "position");
  if (onlyPosition) return [];

  // Unknown custom field in row.toml — pass through raw event for fallback describe().
  return [e];
}

/** Project one unbatched auto-captured event into 0..N canonical semantic events.
 *  Non-auto-capture events and unrecognized paths pass through untouched. */
export function projectSingleEvent(e: HistoryEvent): HistoryEvent[] {
  if (!isAutoCaptureEvent(e)) return [e];
  const path = asString(e.path);
  if (!path) return [e];

  // Ticket paths: tickets/<id>/...
  const cardPath = pathCardId(path);
  if (cardPath && cardPath.area === "tickets") {
    const { id, rest } = cardPath;

    if (rest === "row.toml") {
      if (e.kind === "record.create") {
        const { column, tags, assignee } = extractRowCreateFields(asRecord(e.fields));
        return [
          withProvenance(e, "card.create", {
            id,
            column,
            ...(tags.length > 0 ? { tags } : {}),
            ...(assignee !== undefined ? { assignee } : {}),
          }),
        ];
      }
      if (e.kind === "record.update") {
        return projectRowUpdate(e, id);
      }
      if (e.kind === "record.delete") {
        return [withProvenance(e, "card.delete", { id })];
      }
    }

    if (rest === "card.md") {
      if (e.kind === "file.create") {
        const title = asString(e.heading);
        return [withProvenance(e, "card.create", { id, column: "?", ...(title !== undefined ? { title } : {}) })];
      }
      if (e.kind === "file.update") {
        const out: HistoryEvent[] = [];
        const h = asRecord(e.heading);
        const toHeading = asString(h?.to);
        const fromHeading = asString(h?.from);
        if (toHeading !== undefined && toHeading !== fromHeading) {
          out.push(withProvenance(e, "card.edit", { id, field: "title", value: toHeading }));
        }
        if (e.bodyChanged === true) {
          out.push(withProvenance(e, "card.edit", { id, field: "description" }));
        }
        if (out.length > 0) return out;
        if (e.frontmatter !== undefined || e.sections !== undefined || e.listItems !== undefined) return [e];
        return [];
      }
      if (e.kind === "file.delete") {
        const title = asString(e.heading);
        return [withProvenance(e, "card.delete", { id, ...(title !== undefined ? { title } : {}) })];
      }
    }

    const commentMatch = /^comments\/(.+)\.md$/.exec(rest);
    if (commentMatch) {
      const comment = commentMatch[1];
      if (e.kind === "file.create") return [withProvenance(e, "comment.add", { id, comment })];
      if (e.kind === "file.delete") return [withProvenance(e, "comment.delete", { id, comment })];
      return [e];
    }

    const attachMatch = /^attachments\/(.+)$/.exec(rest);
    if (attachMatch) {
      const name = attachMatch[1];
      if (e.kind === "file.create" || e.kind === "file.update") {
        return [withProvenance(e, "attachment.add", { id, name })];
      }
      if (e.kind === "file.delete") {
        return [withProvenance(e, "attachment.delete", { id, name })];
      }
    }

    return [e];
  }

  // Board markdown: board.md
  if (path === "board.md") {
    if (e.kind === "file.create") {
      const name = asString(e.heading) ?? "?";
      const columns = asStringArray(e.listItems) ?? asStringArray(e.sections) ?? [];
      return [withProvenance(e, "board.create", { name, columns })];
    }
    if (e.kind === "file.update") {
      const out: HistoryEvent[] = [];
      const sec = asRecord(e.listItems) ?? asRecord(e.sections);
      const from = asStringArray(sec?.from);
      const to = asStringArray(sec?.to);
      let multiColumnEdit = false;
      if (from && to && !arraysEqual(from, to)) {
        const diff = diffColumns(from, to);
        if (diff) {
          const { kind, ...rest } = diff;
          out.push(withProvenance(e, kind, rest));
        } else {
          multiColumnEdit = true;
        }
      }
      const h = asRecord(e.heading);
      const toHeading = asString(h?.to);
      const fromHeading = asString(h?.from);
      if (toHeading !== undefined && toHeading !== fromHeading) {
        out.push(withProvenance(e, "board.rename", { name: toHeading }));
      }
      if (multiColumnEdit && out.length === 0) return [e];
      if (out.length > 0) return out;
      return [e];
    }
    return [e];
  }

  // Board config: riftpipe-board.toml
  if (path === "riftpipe-board.toml") {
    if (e.kind === "record.create") {
      const fields = asRecord(e.fields);
      const name = asString(fields?.name);
      if (name !== undefined) return [withProvenance(e, "board.create", { name })];
      return [e];
    }
    if (e.kind === "record.update") {
      const set = asRecord(e.set);
      const nameEntry = asRecord(set?.name);
      const name = asString(nameEntry?.to);
      if (name !== undefined) return [withProvenance(e, "board.rename", { name })];
      return [e];
    }
    return [e];
  }

  // Unknown paths and orphan archive/* events pass through untouched.
  return [e];
}

function stripColumnFromRowUpdate(e: HistoryEvent): HistoryEvent | null {
  const set = asRecord(e.set);
  const removed = asRecord(e.removed);
  const nextSet: Record<string, unknown> = {};
  if (set) {
    for (const [k, v] of Object.entries(set)) {
      if (k !== "column") nextSet[k] = v;
    }
  }
  const hasSet = Object.keys(nextSet).length > 0;
  const hasRemoved = removed !== null && Object.keys(removed).length > 0;
  if (!hasSet && !hasRemoved) return null;
  const copy: HistoryEvent = { ...e };
  if (hasSet) copy.set = nextSet;
  else delete copy.set;
  return copy;
}

function projectBatch(group: HistoryEvent[]): HistoryEvent[] {
  const out: HistoryEvent[] = [];
  const consumed = new Set<number>();

  // 1. Column rename batch: board.md listItems/sections rename (or bodyChanged with uniform card column moves)
  //    + 0..N tickets/*/row.toml column updates.
  for (let i = 0; i < group.length; i++) {
    const e = group[i];
    if (e.kind !== "file.update" || e.path !== "board.md") continue;
    const sec = asRecord(e.listItems) ?? asRecord(e.sections);
    const from = asStringArray(sec?.from);
    const to = asStringArray(sec?.to);
    const diff = from && to ? diffColumns(from, to) : null;

    let renameFrom: string | null = null;
    let renameTo: string | null = null;
    if (diff && diff.kind === "column.rename") {
      renameFrom = diff.from;
      renameTo = diff.to;
    } else if (e.bodyChanged === true && !sec) {
      // Infer column.rename when board.md body changed alongside 1..N tickets/*/row.toml updates
      // that all share the exact same column { from, to } transition (board.md stores columns as
      // bullet lines, which MarkdownMeta does not expose in `sections`).
      let inferredFrom: string | null = null;
      let inferredTo: string | null = null;
      let uniform = true;
      let count = 0;
      for (let j = 0; j < group.length; j++) {
        if (j === i || consumed.has(j)) continue;
        const re = group[j];
        if (re.kind !== "record.update" || typeof re.path !== "string") continue;
        const cp = pathCardId(re.path);
        if (!cp || cp.area !== "tickets" || cp.rest !== "row.toml") continue;
        const colEntry = asRecord(asRecord(re.set)?.column);
        const f = asString(colEntry?.from);
        const t = asString(colEntry?.to);
        if (!f || !t || f === t) {
          uniform = false;
          break;
        }
        if (inferredFrom === null) {
          inferredFrom = f;
          inferredTo = t;
        } else if (f !== inferredFrom || t !== inferredTo) {
          uniform = false;
          break;
        }
        count++;
      }
      if (uniform && count > 0 && inferredFrom !== null && inferredTo !== null) {
        renameFrom = inferredFrom;
        renameTo = inferredTo;
      }
    }
    if (renameFrom === null || renameTo === null) continue;

    let movedCount = 0;
    const extraEvents: HistoryEvent[] = [];
    for (let j = 0; j < group.length; j++) {
      if (j === i || consumed.has(j)) continue;
      const re = group[j];
      if (re.kind !== "record.update" || typeof re.path !== "string") continue;
      const cp = pathCardId(re.path);
      if (!cp || cp.area !== "tickets" || cp.rest !== "row.toml") continue;
      const set = asRecord(re.set);
      const colEntry = asRecord(set?.column);
      const toCol = asString(colEntry?.to);
      const fromCol = asString(colEntry?.from);
      if (toCol === renameTo && (fromCol === undefined || fromCol === renameFrom)) {
        movedCount++;
        consumed.add(j);
        const remainder = stripColumnFromRowUpdate(re);
        if (remainder) extraEvents.push(...projectSingleEvent(remainder));
      }
    }

    consumed.add(i);
    out.push(withProvenance(e, "column.rename", { from: renameFrom, to: renameTo, cards: movedCount }));
    out.push(...extraEvents);
  }

  // 2. Board create / rename batch: riftpipe-board.toml + optional board.md.
  for (let i = 0; i < group.length; i++) {
    if (consumed.has(i)) continue;
    const e = group[i];
    if (e.path !== "riftpipe-board.toml") continue;

    if (e.kind === "record.create") {
      const name = asString(asRecord(e.fields)?.name);
      if (name === undefined) continue;
      let columns: string[] | undefined;
      let isRename = false;
      for (let j = 0; j < group.length; j++) {
        if (j === i || consumed.has(j)) continue;
        const bm = group[j];
        if (bm.path === "board.md" && bm.kind === "file.create") {
          const secs = asStringArray(bm.listItems) ?? asStringArray(bm.sections);
          if (secs) columns = secs;
          consumed.add(j);
          break;
        }
        if (bm.path === "board.md" && bm.kind === "file.update") {
          const h = asRecord(bm.heading);
          if (asString(h?.to) !== undefined && asString(h?.to) !== asString(h?.from)) {
            // Backfilling riftpipe-board.toml alongside a board.md heading rename.
            isRename = true;
            consumed.add(j);
            break;
          }
        }
      }
      consumed.add(i);
      if (isRename) {
        out.push(withProvenance(e, "board.rename", { name }));
      } else {
        out.push(withProvenance(e, "board.create", { name, ...(columns !== undefined ? { columns } : {}) }));
      }
    } else if (e.kind === "record.update") {
      const name = asString(asRecord(asRecord(e.set)?.name)?.to);
      if (name === undefined) continue;
      consumed.add(i);
      out.push(withProvenance(e, "board.rename", { name }));
      for (let j = 0; j < group.length; j++) {
        if (j === i || consumed.has(j)) continue;
        const bm = group[j];
        if (bm.path === "board.md" && bm.kind === "file.update") {
          const sec = asRecord(bm.listItems) ?? asRecord(bm.sections);
          const from = asStringArray(sec?.from);
          const to = asStringArray(sec?.to);
          if (from && to && !arraysEqual(from, to)) {
            // Keep sections diff, drop heading so we don't emit a duplicate board.rename.
            const withoutHeading: HistoryEvent = { ...bm };
            delete withoutHeading.heading;
            out.push(...projectSingleEvent(withoutHeading));
          }
          consumed.add(j);
          break;
        }
      }
    }
  }

  // 3. Per-card operations grouped by card id across tickets/<id>/* and archive/<id>/*.
  const byCard = new Map<string, number[]>();
  for (let i = 0; i < group.length; i++) {
    if (consumed.has(i)) continue;
    const p = asString(group[i].path);
    if (!p) continue;
    const cp = pathCardId(p);
    if (!cp) continue;
    let list = byCard.get(cp.id);
    if (!list) {
      list = [];
      byCard.set(cp.id, list);
    }
    list.push(i);
  }

  for (const [id, indices] of byCard) {
    let archiveRowCreate: HistoryEvent | null = null;
    let archiveCardCreate: HistoryEvent | null = null;
    let ticketRowCreateIdx: number | null = null;
    let ticketRowUpdateIdx: number | null = null;
    let ticketCardCreateIdx: number | null = null;
    let ticketCardDelete: HistoryEvent | null = null;
    let archiveCardDelete: HistoryEvent | null = null;
    let hasTicketDelete = false;
    let hasArchiveDelete = false;
    let hasTicketRowOrCardDelete = false;

    for (const idx of indices) {
      const ev = group[idx];
      const cp = pathCardId(ev.path as string)!;
      if (cp.area === "archive") {
        if (cp.rest === "row.toml" && ev.kind === "record.create") archiveRowCreate = ev;
        if (cp.rest === "card.md" && ev.kind === "file.create") archiveCardCreate = ev;
        if (cp.rest === "card.md" && ev.kind === "file.delete") archiveCardDelete = ev;
        if (ev.kind === "record.delete" || ev.kind === "file.delete") hasArchiveDelete = true;
      } else {
        if (cp.rest === "row.toml" && ev.kind === "record.create") ticketRowCreateIdx = idx;
        if (cp.rest === "row.toml" && ev.kind === "record.update") ticketRowUpdateIdx = idx;
        if (cp.rest === "card.md" && ev.kind === "file.create") ticketCardCreateIdx = idx;
        if (cp.rest === "card.md" && ev.kind === "file.delete") {
          ticketCardDelete = ev;
          hasTicketRowOrCardDelete = true;
        }
        if (cp.rest === "row.toml" && ev.kind === "record.delete") hasTicketRowOrCardDelete = true;
        if (ev.kind === "record.delete" || ev.kind === "file.delete") hasTicketDelete = true;
      }
    }

    const src = group[indices[0]];

    // Archive: archive/<id>/{row.toml,card.md} created AND tickets/<id>/* deleted.
    if ((archiveRowCreate || archiveCardCreate) && hasTicketDelete) {
      const title = asString(archiveCardCreate?.heading) ?? asString(ticketCardDelete?.heading);
      out.push(withProvenance(src, "card.archive", { id, ...(title !== undefined ? { title } : {}) }));
      for (const idx of indices) consumed.add(idx);
      continue;
    }

    // Unarchive: tickets/<id>/row.toml created (or patched after a late edit) AND archive/<id>/* deleted.
    if ((ticketRowCreateIdx !== null || ticketRowUpdateIdx !== null) && hasArchiveDelete) {
      const rowEv = group[ticketRowCreateIdx ?? ticketRowUpdateIdx!];
      const to =
        ticketRowCreateIdx !== null
          ? (asString(asRecord(rowEv.fields)?.column) ?? "?")
          : (asString(asRecord(asRecord(rowEv.set)?.column)?.to) ?? "?");
      const cardEv = ticketCardCreateIdx !== null ? group[ticketCardCreateIdx] : null;
      const title = asString(cardEv?.heading) ?? asString(archiveCardDelete?.heading);
      out.push(withProvenance(src, "card.unarchive", { id, ...(title !== undefined ? { title } : {}), to }));
      for (const idx of indices) consumed.add(idx);
      continue;
    }

    // Card create: tickets/<id>/row.toml created (without archive delete).
    if (ticketRowCreateIdx !== null) {
      const rowEv = group[ticketRowCreateIdx];
      const { column, tags, assignee } = extractRowCreateFields(asRecord(rowEv.fields));
      const cardEv = ticketCardCreateIdx !== null ? group[ticketCardCreateIdx] : null;
      const title = asString(cardEv?.heading);
      out.push(
        withProvenance(src, "card.create", {
          id,
          column,
          ...(title !== undefined ? { title } : {}),
          ...(tags.length > 0 ? { tags } : {}),
          ...(assignee !== undefined ? { assignee } : {}),
        }),
      );
      consumed.add(ticketRowCreateIdx);
      if (ticketCardCreateIdx !== null) consumed.add(ticketCardCreateIdx);
      continue;
    }

    // Card delete: tickets/<id>/{row.toml,card.md} deleted (without archive create).
    if (hasTicketRowOrCardDelete) {
      const title = asString(ticketCardDelete?.heading);
      out.push(withProvenance(src, "card.delete", { id, ...(title !== undefined ? { title } : {}) }));
      for (const idx of indices) consumed.add(idx);
      continue;
    }
  }

  // 4. Remaining unconsumed events in original batch order.
  for (let i = 0; i < group.length; i++) {
    if (consumed.has(i)) continue;
    out.push(...projectSingleEvent(group[i]));
  }

  return out;
}

function batchIdOf(e: HistoryEvent): string | null {
  return typeof e.batch === "string" && e.batch !== "" ? e.batch : null;
}

function tryMergeUnbatchedCardCreate(a: HistoryEvent, b: HistoryEvent): HistoryEvent | null {
  if (!isAutoCaptureEvent(a) || !isAutoCaptureEvent(b)) return null;
  if (batchIdOf(a) !== null || batchIdOf(b) !== null) return null;
  if (a.device !== b.device) return null;
  const ta = Date.parse(a.ts);
  const tb = Date.parse(b.ts);
  if (Number.isNaN(ta) || Number.isNaN(tb) || Math.abs(tb - ta) > UNBATCHED_CREATE_WINDOW_MS) return null;

  const pa = asString(a.path);
  const pb = asString(b.path);
  if (!pa || !pb) return null;
  const ca = pathCardId(pa);
  const cb = pathCardId(pb);
  if (!ca || !cb || ca.area !== "tickets" || cb.area !== "tickets" || ca.id !== cb.id) return null;

  let rowEv: HistoryEvent | null = null;
  let cardEv: HistoryEvent | null = null;
  if (ca.rest === "row.toml" && a.kind === "record.create" && cb.rest === "card.md" && b.kind === "file.create") {
    rowEv = a;
    cardEv = b;
  } else if (ca.rest === "card.md" && a.kind === "file.create" && cb.rest === "row.toml" && b.kind === "record.create") {
    cardEv = a;
    rowEv = b;
  }
  if (!rowEv || !cardEv) return null;

  const { column, tags, assignee } = extractRowCreateFields(asRecord(rowEv.fields));
  const title = asString(cardEv.heading);
  return withProvenance(a, "card.create", {
    id: ca.id,
    column,
    ...(title !== undefined ? { title } : {}),
    ...(tags.length > 0 ? { tags } : {}),
    ...(assignee !== undefined ? { assignee } : {}),
  });
}

/** Project a chronological stream of mixed legacy + auto-captured events into canonical semantic events. */
export function projectEvents(raw: readonly HistoryEvent[]): HistoryEvent[] {
  // Fast path: if no event is auto-captured, return a shallow copy unchanged.
  let hasAuto = false;
  for (let i = 0; i < raw.length; i++) {
    if (isAutoCaptureEvent(raw[i])) {
      hasAuto = true;
      break;
    }
  }
  if (!hasAuto) return raw.slice();

  const out: HistoryEvent[] = [];
  const consumed = new Set<number>();

  for (let i = 0; i < raw.length; i++) {
    if (consumed.has(i)) continue;
    const e = raw[i];

    if (!isAutoCaptureEvent(e)) {
      out.push(e);
      continue;
    }

    const batch = batchIdOf(e);
    if (batch !== null) {
      // Collect contiguous events from the same (device, batch), preserving first-appearance position.
      // Because CaptureCoalescer restarts batch counters ("b1", "b2", ...) per process/session,
      // break when the same device emits a different/unbatched event, repeats a path, or gaps > 2s.
      const group: HistoryEvent[] = [e];
      const seenPaths = new Set<string>();
      const firstPath = asString(e.path);
      if (firstPath !== undefined) seenPaths.add(firstPath);
      let lastTs = Date.parse(e.ts);
      consumed.add(i);
      for (let j = i + 1; j < raw.length; j++) {
        if (consumed.has(j)) continue;
        const other = raw[j];
        if (other.device !== e.device) continue;
        if (!isAutoCaptureEvent(other) || batchIdOf(other) !== batch) break;
        const otherTs = Date.parse(other.ts);
        if (!Number.isNaN(lastTs) && !Number.isNaN(otherTs) && Math.abs(otherTs - lastTs) > UNBATCHED_CREATE_WINDOW_MS) {
          break;
        }
        const otherPath = asString(other.path);
        if (otherPath !== undefined && seenPaths.has(otherPath)) break;
        if (otherPath !== undefined) seenPaths.add(otherPath);
        if (!Number.isNaN(otherTs)) lastTs = otherTs;
        group.push(other);
        consumed.add(j);
      }
      out.push(...projectBatch(group));
      continue;
    }

    // Unbatched temporal fallback for adjacent card.md + row.toml creates.
    if (i + 1 < raw.length && !consumed.has(i + 1)) {
      const merged = tryMergeUnbatchedCardCreate(e, raw[i + 1]);
      if (merged) {
        consumed.add(i + 1);
        out.push(merged);
        continue;
      }
    }

    out.push(...projectSingleEvent(e));
  }

  return out;
}
