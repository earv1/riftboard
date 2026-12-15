// The Unknown column's grace for "row.toml missing" (tk_74f166da). A card a peer creates can sync its
// card.md before its row.toml, so for a moment it reads as row-missing (boardFormat.ts rowProblem). Such a
// card waits ROW_MISSING_GRACE_MS before it shows in the Unknown column; every other row problem shows at
// once. A card that is row-missing on a board's first paint while no peer is connected shows at once: no
// sync can bring its row.

/** How long a card with no row.toml stays off the board before it shows in the Unknown column. */
export const ROW_MISSING_GRACE_MS = 5_000;

/** Since when each card (by key) has read as row-missing; a card shown at once has `-Infinity`. */
export type RowMissingSince = ReadonlyMap<string, number>;

/** `since` for the cards now row-missing (`missing`, by key) at `now`: a card already tracked keeps its
 *  time, a new one starts its grace now (or has none when `immediate`), and a card no longer row-missing
 *  is dropped, so its grace starts over if its row goes missing again. */
export function trackRowMissing(since: RowMissingSince, missing: Iterable<string>, now: number, immediate: boolean): Map<string, number> {
  const next = new Map<string, number>();
  for (const key of missing) next.set(key, since.get(key) ?? (immediate ? -Infinity : now));
  return next;
}

/** Whether row-missing card `key` shows in the Unknown column at `now`: its grace is over. A card not
 *  tracked yet (painted before `trackRowMissing` ran) waits. */
export function rowMissingShown(since: RowMissingSince, key: string, now: number): boolean {
  const t = since.get(key);
  return t !== undefined && now - t >= ROW_MISSING_GRACE_MS;
}

/** Milliseconds from `now` until the next tracked card's grace ends, or null when none is waiting. */
export function nextRowMissingDue(since: RowMissingSince, now: number): number | null {
  let next: number | null = null;
  for (const t of since.values()) {
    const left = t + ROW_MISSING_GRACE_MS - now;
    if (left > 0 && (next === null || left < next)) next = left;
  }
  return next;
}
