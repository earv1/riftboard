import { decodeTicket, ticketSecretPrefix } from "./boards.mjs";
// Shared leak checks for the card-link smoke specs. Never print a captured URL or clipboard value.
const HISTORY_KEY = "__cardLinkHistory";
/** An expiring invite's fragment, `inv1.<board id>.<invite key>.<expiry>` (riftpipe `core::invite`): its key lets
 *  whoever holds it ask for the board, so only the Share dialog, Copy link and the clipboard may hold one. */
const INVITE_FRAGMENT = /inv1\.[0-9a-f]+\.[0-9a-f]{32}/i;

export function recordCardLinkHistory(context) {
  return context.addInitScript((key) => {
    for (const method of ["pushState", "replaceState"]) {
      const original = history[method].bind(history);
      history[method] = (...args) => {
        original(...args);
        const writes = JSON.parse(sessionStorage.getItem(key) ?? "[]");
        writes.push(location.href);
        sessionStorage.setItem(key, JSON.stringify(writes));
      };
    }
  }, HISTORY_KEY);
}

/** Capture startup logs too, before the test has read the fixture's credentials. Never echo a log. */
export function recordCardLinkConsole(context) {
  const messages = [];
  context.on("console", (message) => messages.push(message.text()));
  return (boards, inviteKeys = []) => {
    for (const message of messages) {
      assertNoBoardLinkSecrets(message, "the browser console", boards);
      assertNoInviteKeys(message, "the browser console", inviteKeys);
    }
  };
}

/** Read the fixture's full topic from OPFS, not from the URL or the clipboard under test. */
export async function cardLinkSecrets(page) {
  const { ticket, topics } = await page.evaluate(async () => {
    const ticket = globalThis.riftpipe.boardLink();
    const fp = globalThis.riftpipe.boardFingerprint();
    const root = await navigator.storage.getDirectory();
    const boards = await root.getDirectoryHandle(".boards");
    const topics = [];
    for await (const [name, handle] of boards.entries()) {
      if (handle.kind === "directory" && fp && name.startsWith(fp) && /^[0-9a-f]{64}$/.test(name)) topics.push(name);
    }
    return { ticket, topics };
  });
  if (!decodeTicket(ticket) || topics.length !== 1) throw new Error("could not read the fixture ticket and full topic");
  return { ticket, topic: topics[0], secret: ticketSecretPrefix(ticket) };
}

const decoded = (value) => value.replace(/%([0-9a-f]{2})/gi, (_, byte) => String.fromCharCode(parseInt(byte, 16))).toLowerCase();

export function assertNoBoardLinkSecrets(value, surface, boards) {
  const text = decoded(value);
  for (const { ticket, topic, secret } of boards) {
    if (ticket && text.includes(ticket.toLowerCase())) throw new Error(`${surface} contains a board ticket (redacted)`);
    if (topic && text.includes(topic.toLowerCase())) throw new Error(`${surface} contains a full board topic (redacted)`);
    if (secret && text.includes(secret.toLowerCase())) throw new Error(`${surface} contains a board secret (redacted)`);
  }
}

/** `value` holds no invite fragment (`inv1.…`), nor any of `inviteKeys` (the 32-hex keys of invites the test made). */
export function assertNoInviteKeys(value, surface, inviteKeys = []) {
  const text = decoded(value);
  if (INVITE_FRAGMENT.test(text)) throw new Error(`${surface} contains an invite link (redacted)`);
  for (const key of inviteKeys) if (text.includes(key)) throw new Error(`${surface} contains an invite key (redacted)`);
}

/** The key of invite link `link` (`…#inv1.<board id>.<key>.<expiry>`), for `assertNoInviteKeys`. */
export function inviteKeyOf(link) {
  const key = link.split("#")[1]?.split(".")[2] ?? "";
  if (!/^[0-9a-f]{32}$/.test(key)) throw new Error("not an invite link (redacted)");
  return key;
}

export async function assertCleanCardLinkHistory(page, boards, inviteKeys = []) {
  const writes = await page.evaluate((key) => JSON.parse(sessionStorage.getItem(key) ?? "[]"), HISTORY_KEY);
  for (const url of writes) {
    assertNoBoardLinkSecrets(url, "a history write", boards);
    assertNoInviteKeys(url, "a history write", inviteKeys);
  }
}

export async function assertCleanCardLinkUrl(page, boards, inviteKeys = []) {
  const url = page.url();
  assertNoBoardLinkSecrets(url, "the address bar", boards);
  if (new URL(url).hash) throw new Error("the address bar kept a fragment (redacted)");
  await assertCleanCardLinkHistory(page, boards, inviteKeys);
}

/** Playwright itself may include an invite URL in a navigation failure: board links and invite fragments. */
export function redactCardLinkError(error) {
  const message = error instanceof Error ? error.message : String(error);
  return message
    .replace(/inv1(?:\.|%2e)[0-9a-f]+(?:\.|%2e)[0-9a-f]{32}(?:(?:\.|%2e)\d+)?/gi, "inv1.<redacted>")
    .replace(/t2(?:\.|%2e)(?:[A-Za-z0-9_-]|%(?:2d|5f|3[0-9]|[46][1-9a-f]|[57][0-9a])){40,}/gi, "t2.<redacted>")
    .replace(/(?:[0-9a-f]|%(?:3[0-9]|[46][1-6])){64,}/gi, "<redacted>");
}
