// A board this device joined by a link — a ticket, or an invite's approval — waits for its auth log before
// it offers Claim (riftpipe tk_1c659a4f). Until the owner's trust log arrives the lib reports such a board as
// unclaimed, and a Claim then forks this device off the owner's board for good: riftpipe keeps the first genesis
// each device applies. The wait ends once the board shows as claimed, or the mesh caught up with the link's host or
// another member holding the board's full auth log (its auth log came first: an unclaimed board; riftpipe
// tk_6c0785de). Kept per board in localStorage, so a reload mid-wait still
// waits; a board joined before this existed, or this device's own, never waits. The app holds each tab's wait in
// memory too (App.tsx `waitingHere`), and only that tab's own auth state ends it there.

/** The localStorage key prefix; a board's key is `riftboard:auth-wait:<board topic>` (`authWaitKey`). */
const AUTH_WAIT_KEY_PREFIX = "riftboard:auth-wait:";
export const authWaitKey = (topic: string): string => AUTH_WAIT_KEY_PREFIX + topic;

/** Board `topic` was just joined by a link: it waits for its auth log. A storage error is ignored. */
export function startAuthWait(kv: Pick<Storage, "setItem">, topic: string): void {
  try {
    kv.setItem(authWaitKey(topic), "1");
  } catch { /* no storage, or full */ }
}

/** Whether board `topic` still waits for its auth log. No storage: no wait. */
export function isAuthWaiting(kv: Pick<Storage, "getItem">, topic: string): boolean {
  try {
    return kv.getItem(authWaitKey(topic)) !== null;
  } catch {
    return false;
  }
}

/** Board `topic`'s auth log arrived, or this device hosts it: it no longer waits. */
export function endAuthWait(kv: Pick<Storage, "removeItem">, topic: string): void {
  try {
    kv.removeItem(authWaitKey(topic));
  } catch { /* no storage */ }
}

/** Whether a wait for board `topic`'s auth log is over: it shows as claimed, or the mesh caught up with the
 *  link's host or another member holding the board's full auth log (`caughtUpTopic`, the lib's
 *  `meshCaughtUpTopic()`). */
export function authLogSeen(topic: string, locked: boolean, caughtUpTopic: string | null | undefined): boolean {
  return locked || caughtUpTopic === topic;
}
