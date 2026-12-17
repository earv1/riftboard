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
