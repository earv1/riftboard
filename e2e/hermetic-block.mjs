// Under deploy/ci/hermetic-net.sh, a page from boards.mjs launchBrowser still loads the local preview, but a request
// and a WebSocket to another host (a name, and an IP literal) fail at the harness's dead proxy, and each prints
// `[hermetic] blocked <url>`.
import assert from "node:assert/strict";
import { launchBrowser } from "./boards.mjs";

const PORT = process.env.PORT || "8195";
const base = `http://127.0.0.1:${PORT}/`;
const offHosts = ["https://example.com/", "http://192.0.2.1/"];
const offSocket = "wss://example.com/socket";

assert.ok(process.env.RIFTPIPE_IROH_RELAY, "run under deploy/ci/hermetic-net.sh (no RIFTPIPE_IROH_RELAY)");
const printed = [];
const log = console.log;
console.log = (...args) => {
  printed.push(args.join(" "));
  log(...args);
};

const browser = await launchBrowser();
let code = 1;
try {
  const ctx = await browser.newContext();
  const failures = new Map();
  ctx.on("requestfailed", (r) => failures.set(r.url(), r.failure()?.errorText));
  const page = await ctx.newPage();
  await page.goto(base, { waitUntil: "load" });
  assert.equal(await page.evaluate(() => typeof globalThis.riftpipeIrohNet?.relay), "string", "the page has the local relays");

  const fetched = await page.evaluate(async (urls) => {
    const out = [];
    for (const url of urls) {
      try {
        await fetch(url, { mode: "no-cors" });
        out.push("reached");
      } catch {
        out.push("failed");
      }
    }
    return out;
  }, offHosts);
  assert.deepEqual(fetched, offHosts.map(() => "failed"), "fetches to other hosts fail");
  for (const url of offHosts) {
    assert.equal(failures.get(url), "net::ERR_PROXY_CONNECTION_FAILED", `${url} failed at the hermetic proxy`);
  }

  const socket = await page.evaluate((url) => new Promise((resolve) => {
    const ws = new WebSocket(url);
    ws.onopen = () => resolve("open");
    ws.onerror = () => resolve("error");
  }), offSocket);
  assert.equal(socket, "error", "a WebSocket to another host fails");

  for (const url of [...offHosts, offSocket]) {
    assert.ok(printed.includes(`[hermetic] blocked ${url}`), `printed [hermetic] blocked ${url}`);
  }
  log("PASS: hermetic block — other hosts fail at the proxy and are printed; the local page loads");
  code = 0;
} catch (e) {
  log("FAIL:", e.message);
} finally {
  await browser.close();
}
process.exit(code);
