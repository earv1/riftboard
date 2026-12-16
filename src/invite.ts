// Expiring invite links (riftpipe `core::invite`, docs/planned/invite-links.md there): the shapes the lib's
// invite calls return, and the words the app shows for them. Pure, no I/O (unit-tested in invite.test.ts).

/** One of the open board's active invites (`boardInvites()`): `by` is the maker's device id, `byName` its signed
 *  name ("" when unlabelled), `target` what it opens (a card id; null = the board), `title` that card's title. */
export type BoardInvite = {
  id: string; by: string; byName: string; mine: boolean; mayRevoke: boolean;
  createdMs: number; expiresMs: number; target: string | null; title: string;
};

/** A request waiting on one of the open board's invites (`inviteRequests()`): the requester's device id, its
 *  signed name, and the safety code its own page shows. */
export type InviteRequest = { device: string; name: string; safety: string };

/** What an invite link names (`parseInviteLink()`): the board's public id (32 hex) and when the invite ends. */
export type InviteTarget = { id: string; board: string; expiresMs: number };

/** The Share dialog's hint under the invite link. */
export const SHARE_INVITE_HINT =
  "Each time you open Share you get a new link. It starts working when you copy it, works for 24 hours, and needs your approval when used. The link in the address bar opens the board only on your own devices.";

/** How long a request waits with no owner device on its channel before the page says the link may not be active. */
export const INVITE_UNANSWERED_HINT_MS = 120_000;

/** What an active invite opens, for the Share list: "Board", `Card “<title>”`, or "Invite link" (unlabelled). */
export function inviteOpensText(inv: Pick<BoardInvite, "target" | "title">): string {
  if (inv.target === null) return inv.title === "" ? "Invite link" : "Board";
  return `Card “${inv.title || inv.target}”`;
}

/** Who made an invite: "You", `<name> (Device <8 hex>…)`, or `Device <8 hex>…`. */
export function inviteMakerText(inv: Pick<BoardInvite, "mine" | "byName" | "by">): string {
  if (inv.mine) return "You";
  const id = `Device ${inv.by.slice(0, 8)}…`;
  return inv.byName ? `${inv.byName} (${id})` : id;
}

/** The waiting requester's hint, or null: once `INVITE_UNANSWERED_HINT_MS` passed since `sinceMs` with no peer. */
export function inviteUnansweredText(peers: number, sinceMs: number, now: number): string | null {
  return peers === 0 && now - sinceMs >= INVITE_UNANSWERED_HINT_MS
    ? "No owner device has picked up this link yet. If the owner has the board open, the link may not be active — ask them to copy a new one."
    : null;
}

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

/** The message for a request that ended without an approval; null while it waits, or once approved. */
export function inviteEndedText(ask: { state: string; by?: string }): string | null {
  switch (ask.state) {
    case "expired":
      return "This invite has expired — ask the owner for a new one";
    case "revoked":
      return "This invite was revoked — ask the owner for a new one";
    case "denied":
      return `${ask.by || "The owner"} declined your request — ask the owner if that was a mistake`;
    default:
      return null;
  }
}

/** The Share dialog's invite: being drafted (call `seq`), a draft not yet active (`draft`), copied and so recorded
 *  (`active`), refused (`error`), or revoked from the list. Only the latest draft's result lands. */
export type ShareInvite =
  | { kind: "making"; seq: number }
  | { kind: "draft" | "active"; link: string; id: string; expiresMs: number }
  | { kind: "error"; error: string }
  | { kind: "revoked" };

/** Make call `seq`'s result: it replaces `shown` only while `shown` still waits on that call (not a later
 *  make, nor a revoke that came first). */
export function shareInviteResult(shown: ShareInvite, seq: number, result: ShareInvite): ShareInvite {
  return shown.kind === "making" && shown.seq === seq ? result : shown;
}

/** Invite `id` was activated: the shown draft becomes active if it is that one. */
export function shareInviteActivated(shown: ShareInvite, id: string): ShareInvite {
  return shown.kind === "draft" && shown.id === id ? { ...shown, kind: "active" } : shown;
}

/** Invite `id` was revoked: the shown invite is gone if it was that one. */
export function shareInviteRevoked(shown: ShareInvite, id: string): ShareInvite {
  return (shown.kind === "draft" || shown.kind === "active") && shown.id === id ? { kind: "revoked" } : shown;
}
