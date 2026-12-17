import { randomBytes } from "node:crypto";
import { chromium } from "playwright";

/** The local iroh relay and pkarr relay this run uses instead of n0's relays and DNS
 *  (deploy/ci/hermetic-net.sh; the gate's smoke lane runs under it), or null. */
const IROH_NET = process.env.RIFTPIPE_IROH_RELAY
  ? { relay: process.env.RIFTPIPE_IROH_RELAY, pkarr: process.env.RIFTPIPE_IROH_PKARR || "" }
  : null;
const LOCAL_HOSTS = new Set(["127.0.0.1", "localhost", "[::1]"]);
const offMachine = (url) => /^(https?|wss?):$/.test(url.protocol) && !LOCAL_HOSTS.has(url.hostname);

/** Under hermetic-net, Chromium's proxy for every host but this machine: nothing listens on port 9 (discard), so a
 *  request or WebSocket to another host fails at once with net::ERR_PROXY_CONNECTION_FAILED. Naming the loopback
 *  hosts in `bypass` also stops Playwright from proxying loopback, which it otherwise forces. */
const HERMETIC_PROXY = { server: "http://127.0.0.1:9", bypass: "127.0.0.1,localhost,[::1]" };

/** Launch Chromium for a spec. Under deploy/ci/hermetic-net.sh, every context the spec makes with
 *  `browser.newContext()` gets the local relays (`globalThis.riftpipeIrohNet`, read by the app's
 *  connectPeer), and each request and WebSocket to another host fails at HERMETIC_PROXY, printing
 *  `[hermetic] blocked <url>`. Otherwise this is `chromium.launch(opts)`. Make pages with
 *  `browser.newContext()`, not `browser.newPage()`.
 *  The block isn't a Playwright route: any route makes Playwright pause every request of the context, local ones
 *  included, round-trip it through Node and turn the HTTP cache off. Under load on hal that delayed a page's first
 *  byte by 2–11 s and Playwright's sight of the page by 2–17 s, past the 20 s board-open wait (tk_2bf1dadd). */
export async function launchBrowser(opts = {}) {
  if (!IROH_NET) return await chromium.launch(opts);
  const browser = await chromium.launch({ ...opts, proxy: HERMETIC_PROXY });
  const newContext = browser.newContext.bind(browser);
  browser.newContext = async (options) => {
    const ctx = await newContext(options);
    await ctx.addInitScript((net) => {
      globalThis.riftpipeIrohNet = net;
    }, IROH_NET);
    ctx.on("requestfailed", (request) => {
      if (offMachine(new URL(request.url()))) console.log(`[hermetic] blocked ${request.url()}`);
    });
    ctx.on("page", (page) => page.on("websocket", (ws) => {
      if (offMachine(new URL(ws.url()))) console.log(`[hermetic] blocked ${ws.url()}`);
    }));
    return ctx;
  };
  return browser;
}

// Shared e2e helpers: one board per tree. A browser with no board yet shows the first-board form;
// a test names its first board "My Board" (slug "my-board") before it touches cards.

/** The local slug of the board every single-board e2e works in (named "My Board"). */
export const BOARD = "my-board";

/** A path inside the live board's OPFS tree: the board is the tree root, so no slug prefix. */
export const boardPath = (...parts) => parts.join("/");

/** Wait until the live board's file `path` (`riftpipe.readFile`) exists and `ok(text)` holds; resolves to that
 *  text. It polls from Node because `page.waitForFunction` can't wait on a read: it takes the promise an async
 *  predicate returns as truthy and returns at once. Throws `what` and the last text read on timeout. */
export async function waitForFile(page, path, ok, what, { timeout = 8000 } = {}) {
  const end = Date.now() + timeout;
  for (;;) {
    const text = await page.evaluate((p) => window.riftpipe.readFile(p), path);
    if (text !== null && ok(text)) return text;
    if (Date.now() > end) throw new Error(`${what}: ${path} = ${JSON.stringify(text)} after ${timeout} ms`);
    await page.waitForTimeout(50);
  }
}

/** The column an add from the board's first add input lands in: the `data-column` of the column holding the
 *  first `.add-card input`, which is what a test types into. The Unknown column has no add input, so this skips
 *  it when it shows (first) while a card's row is still in flight. */
export const addColumn = (page) =>
  page.locator(".add-card input").first().evaluate((input) => input.closest("section.column")?.dataset.column ?? null);

/** Wait until `page` shows a board's columns. On a browser with no board yet (the first-board
 *  form, `.first-board`), submit it with its default name "My Board" first. A page opened on a
 *  board link joins that board and never shows the form. */
export async function openBoard(page, { timeout = 20000 } = {}) {
  await page.waitForSelector(".add-card input, .first-board", { timeout });
  if (!(await page.locator(".add-card input").count()) && (await page.locator(".first-board").count())) {
    await page.locator(".first-board button[type=submit]").click();
  }
  await page.waitForSelector(".add-card input", { timeout });
}

function readVarint(bytes, pos) {
  let value = 0;
  let shift = 0;
  while (pos < bytes.length) {
    const byte = bytes[pos++];
    value |= (byte & 0x7f) << shift;
    if ((byte & 0x80) === 0) return [value, pos];
    shift += 7;
    if (shift > 28) return null;
  }
  return null;
}

function writeVarint(out, value) {
  let v = value >>> 0;
  while (v >= 0x80) {
    out.push((v & 0x7f) | 0x80);
    v >>>= 7;
  }
  out.push(v);
}

/** Decode either a v1 bare-hex ticket or a v2 `t2.<base64url>` postcard `TicketV2` (riftpipe `core::ticket`). */
export function decodeTicket(ticket) {
  if (typeof ticket !== "string" || !ticket) return null;
  if (ticket.startsWith("t2.")) {
    const body = ticket.slice(3);
    if (body.length < 44 || !/^[A-Za-z0-9_-]+$/.test(body)) return null;
    const bytes = Buffer.from(body, "base64url");
    if (bytes.toString("base64url") !== body) return null;
    const v = readVarint(bytes, 0);
    if (!v) return null;
    const [variant, afterVariant] = v;
    const kind = variant === 0 ? "legacy" : variant === 1 ? "creator-bound" : null;
    if (!kind) return null;
    const boardEnd = afterVariant + (variant === 0 ? 32 : 64);
    if (boardEnd > bytes.length) return null;
    const boardBytes = bytes.subarray(0, boardEnd);
    const hl = readVarint(bytes, boardEnd);
    if (!hl) return null;
    const [hostLen, hostStart] = hl;
    if (hostLen === 0 || hostStart + hostLen > bytes.length) return null;
    const host = bytes.subarray(hostStart, hostStart + hostLen);
    const ec = readVarint(bytes, hostStart + hostLen);
    if (!ec) return null;
    let [extCount, pos] = ec;
    const exts = [];
    for (let i = 0; i < extCount; i++) {
      if (pos >= bytes.length) return null;
      const tag = bytes[pos++];
      const vl = readVarint(bytes, pos);
      if (!vl) return null;
      const [valLen, valStart] = vl;
      if (valStart + valLen > bytes.length) return null;
      exts.push([tag, bytes.subarray(valStart, valStart + valLen)]);
      pos = valStart + valLen;
    }
    if (pos !== bytes.length) return null;
    return { version: 2, kind, boardBytes, host, exts };
  }
  if (!/^[0-9a-f]{130,}$/.test(ticket) || ticket.length % 2 !== 0) return null;
  const bytes = Buffer.from(ticket, "hex");
  return { version: 1, kind: "legacy", boardBytes: bytes.subarray(0, 32), host: bytes.subarray(32), exts: [] };
}

/** Encode a decoded ticket back to its v1 bare-hex or `t2.` base64url wire form. */
export function encodeTicket({ version, boardBytes, host, exts = [] }) {
  if (version === 1) return Buffer.concat([boardBytes, host]).toString("hex");
  const out = [...boardBytes];
  writeVarint(out, host.length);
  for (const b of host) out.push(b);
  writeVarint(out, exts.length);
  for (const [tag, val] of exts) {
    out.push(tag & 0xff);
    writeVarint(out, val.length);
    for (const b of val) out.push(b);
  }
  return "t2." + Buffer.from(out).toString("base64url");
}

/** Whether `ticket` carries at least one host relay/transport address (`EndpointAddr.addrs` non-empty). */
export function ticketHasAddress(ticket) {
  const t = decodeTicket(ticket);
  return t !== null && t.host.length > 33 && t.host[32] > 0;
}

/** Wait until the live hosted board's link carries its relay address (`riftpipe:host-ticket`). */
export async function waitForHostTicket(page, { timeout = 40000 } = {}) {
  const end = Date.now() + timeout;
  for (;;) {
    const link = await page.evaluate(() => globalThis.riftpipe?.boardLink?.() ?? "");
    if (ticketHasAddress(link)) return link;
    if (Date.now() > end) throw new Error(`host ticket never acquired a relay address after ${timeout} ms`);
    await page.waitForTimeout(100);
  }
}

/** Full hex board-secret bytes from a v1 or `t2.` ticket (invariant across host restarts and relay addresses). */
export function ticketBoardId(ticket) {
  const t = decodeTicket(ticket);
  if (!t) throw new Error("invalid board ticket");
  return Buffer.from(t.boardBytes).toString("hex");
}

/** Board-secret + host EndpointId identity (ignores relay/transport addresses). */
export function ticketIdentity(ticket) {
  const t = decodeTicket(ticket);
  if (!t || t.host.length < 32) throw new Error("invalid board ticket");
  return `${Buffer.from(t.boardBytes).toString("hex")}:${Buffer.from(t.host.subarray(0, 32)).toString("hex")}`;
}

/** Longest invariant string prefix of `ticket`'s board secret in the encoded ticket (for leak checks). */
export function ticketSecretPrefix(ticket) {
  const t = decodeTicket(ticket);
  if (!t) throw new Error("invalid board ticket");
  if (t.version === 1) return ticket.slice(0, 64);
  return ticket.slice(0, t.kind === "creator-bound" ? 89 : 47);
}

/** Same board and host EndpointId as `ticket`, with no relay/transport addresses (`addrs` empty). */
export function stripTicketAddresses(ticket) {
  const t = decodeTicket(ticket);
  if (!t || t.host.length < 32) throw new Error("invalid board ticket");
  const host = Buffer.concat([t.host.subarray(0, 32), Buffer.from([0])]);
  return encodeTicket({ ...t, host });
}

/** A valid ticket with a fresh random board secret (same version/kind) and `ticket`'s host EndpointId (no addresses). */
export function randomizeTicketSecret(ticket) {
  const t = decodeTicket(ticket);
  if (!t || t.host.length < 32) throw new Error("invalid board ticket");
  const boardBytes =
    t.version === 1
      ? randomBytes(32)
      : t.kind === "creator-bound"
        ? Buffer.concat([Buffer.from([1]), randomBytes(64)])
        : Buffer.concat([Buffer.from([0]), randomBytes(32)]);
  const host = Buffer.concat([t.host.subarray(0, 32), Buffer.from([0])]);
  return encodeTicket({ ...t, boardBytes, host, exts: [] });
}
