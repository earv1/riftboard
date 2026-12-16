// Expiring invite links (riftpipe `core::invite`, docs/planned/invite-links.md there): the shapes the lib's
// invite calls return, and the words the app shows for them. Pure, no I/O (unit-tested in invite.test.ts).

/** One of the open board's live invites (`boardInvites()`): `by` is the maker's device id. */
export type BoardInvite = { id: string; by: string; mine: boolean; createdMs: number; expiresMs: number };

/** A request waiting on one of the open board's invites (`inviteRequests()`): the requester's device id, its
 *  signed name, and the safety code its own page shows. */
export type InviteRequest = { device: string; name: string; safety: string };

/** What an invite link names (`parseInviteLink()`): the board's public id (32 hex) and when the invite ends. */
export type InviteTarget = { board: string; expiresMs: number };

/** Where this page's own request through an invite stands (`inviteState()`). `link` (the board's link) once
 *  approved; `by` names the device that approved or declined it. */
export type InviteAskState =
  | { state: "idle" }
  | {
    state: "waiting" | "approved" | "denied" | "revoked" | "expired";
    board: string;
    expiresMs: number;
    safety: string;
    peers: number;
    link?: string;
    by?: string;
  };

const MINUTE_MS = 60_000;
const HOUR_MS = 60 * MINUTE_MS;

/** How long an invite ending at `expiresMs` has left at `now`: "23 h left", "45 min left", or "expiring" in its
 *  last minute (and after). */
export function inviteTimeLeft(expiresMs: number, now: number): string {
  const left = expiresMs - now;
  if (left >= HOUR_MS) return `${Math.floor(left / HOUR_MS)} h left`;
  if (left >= MINUTE_MS) return `${Math.floor(left / MINUTE_MS)} min left`;
  return "expiring";
}

/** The longest name `shownName` shows, in characters (the request form's own limit). */
const NAME_MAX = 64;
/** Control characters and the bidi formatting ones (LRM/RLM/ALM, embeddings, overrides, isolates). */
const HIDDEN_CHARS = /[\p{Cc}\u061c\u200e\u200f\u202a-\u202e\u2066-\u2069]/gu;

/** A self-asserted name (a requester's, or the device that answered) as the app shows it next to a safety
 *  code: no control or bidi formatting characters (an override would reorder the code beside it), whitespace
 *  runs as one space, at most NAME_MAX characters, and `fallback` when nothing is left. */
export function shownName(name: string | undefined, fallback: string): string {
  const clean = (name ?? "").replace(/\s+/g, " ").replace(HIDDEN_CHARS, "").trim();
  const chars = [...clean];
  if (chars.length === 0) return fallback;
  return chars.length > NAME_MAX ? `${chars.slice(0, NAME_MAX - 1).join("").trimEnd()}…` : clean;
}

/** The message for a request that ended without an approval; null while it waits, or once approved. */
export function inviteEndedText(ask: { state: string; by?: string }): string | null {
  switch (ask.state) {
    case "expired":
      return "This invite has expired — ask the owner for a new one";
    case "revoked":
      return "This invite was revoked — ask the owner for a new one";
    case "denied":
      return `${shownName(ask.by, "The owner")} declined your request — ask the owner if that was a mistake`;
    default:
      return null;
  }
}

/** The Share dialog's invite: being made (call `seq`), made (`link`), refused (`error`), or revoked from the
 *  list. Only the latest make's result lands (`shareInviteResult`). */
export type ShareInvite =
  | { kind: "making"; seq: number }
  | { kind: "made"; link: string; expiresMs: number }
  | { kind: "error"; error: string }
  | { kind: "revoked" };

/** Make call `seq`'s result: it replaces `shown` only while `shown` still waits on that call (not a later
 *  make, nor a revoke that came first). */
export function shareInviteResult(shown: ShareInvite, seq: number, result: ShareInvite): ShareInvite {
  return shown.kind === "making" && shown.seq === seq ? result : shown;
}

/** This device's invite ending at `expiresMs` was revoked: the shown invite is gone if it was that one, or
 *  still being made (the make may return that very invite, which it reuses while it lasts). */
export function shareInviteRevoked(shown: ShareInvite, expiresMs: number): ShareInvite {
  if (shown.kind === "making" || (shown.kind === "made" && shown.expiresMs === expiresMs)) return { kind: "revoked" };
  return shown;
}
