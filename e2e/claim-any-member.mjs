// A joined board's claim wait ends on catch-up with any member, not only the link's host (riftpipe tk_6c0785de).
// Owner A hosts an unclaimed board with card c1. Member M opens A's ticket link and, once caught up with A, is
// offered Claim; it doesn't claim. A closes for good. Fresh profile F opens A's (now dead) ticket link: it finds M
// through the board record (`?discovery=dht` on the run's local pkarr relay), says Syncing… while it catches up, and
// then, caught up with M (which holds the board's full auth log), is offered Claim and claims the board. M takes
// F's claim: the first claim it hears. With nobody online, the wait goes on (invite-link.mjs step 11).
// Run: under deploy/ci/hermetic-net.sh (it sets RIFTPIPE_IROH_PKARR), node e2e/claim-any-member.mjs (needs the app on
// PORT, default 8194).
import { launchBrowser, openBoard } from "./boards.mjs";

const PORT = process.env.PORT || "8194";
const PKARR = process.env.RIFTPIPE_IROH_PKARR;
if (!PKARR) throw new Error("usage: run under deploy/ci/hermetic-net.sh, which sets RIFTPIPE_IROH_PKARR");
const base = `http://127.0.0.1:${PORT}/?discovery=dht&pkarr=${encodeURIComponent(PKARR)}`;
const TIMEOUT = 20000;
const FIND_TIMEOUT = 90000;

const step = async (name, fn) => {
  try {
    await fn();
    console.log(`ok ${name}`);
  } catch (err) {
    console.error(`FAIL ${name}: ${err instanceof Error ? err.message : String(err)}`);
    process.exitCode = 1;
    throw err;
  }
};
const hasTitle = (page, title, timeout = TIMEOUT) =>
  page.waitForFunction(
    (t) => [...document.querySelectorAll(".card .title")].some((e) => e.textContent?.trim() === t),
    title,
    { timeout, polling: 250 },
  );

const browser = await launchBrowser({ headless: true });
try {
  /** A fresh profile: its context, its page, its console lines, and whether it said Syncing… (`syncingShown`). */
  const profile = async (tag) => {
    const ctx = await browser.newContext();
    await ctx.addInitScript(() => {
      globalThis.syncingShown = false;
      new MutationObserver(() => {
        if (document.querySelector(".auth-bar .auth-status.syncing")) globalThis.syncingShown = true;
      }).observe(document, { childList: true, subtree: true });
    });
    const page = await ctx.newPage();
    const lines = [];
    page.on("console", (msg) => lines.push(msg.text()));
    page.on("pageerror", (e) => console.log(`${tag} pageerror: ${e.message}`));
    return { ctx, page, lines };
  };
  /** Wait until `who` logged a line holding `text`. */
  const logged = async (who, text, what) => {
    const deadline = Date.now() + FIND_TIMEOUT;
    while (!who.lines.some((l) => l.includes(text))) {
      if (Date.now() > deadline) throw new Error(what);
      await who.page.waitForTimeout(250);
    }
  };
  /** On a failure: what `who` knows about the mesh and the board's auth, and its last mesh log lines. With `tryLock`,
   *  what `lockBoard()` says too (it claims the board if it may). */
  const dump = async (tag, who, tryLock) => {
    const state = await who.page.evaluate(async (tryLock) => {
      const r = globalThis.riftpipe;
      let lock = null;
      try {
        if (tryLock) lock = await r.lockBoard();
      } catch (e) {
        lock = `rejected: ${e}`;
      }
      return {
        auth: r.authState(), caughtUp: r.meshCaughtUpTopic() ?? null, status: r.meshStatus(), peers: r.connectedPeers(),
        stats: r.meshStats(), lockBoard: lock,
      };
    }, tryLock).catch((e) => `unavailable: ${e}`);
    console.log(`${tag}: ${JSON.stringify(state)}`);
    for (const l of who.lines.filter((l) => /\[(mesh|rendezvous|discovery)\]/.test(l)).slice(-30)) console.log(`${tag} | ${l}`);
  };
  const a = await profile("A");
  const m = await profile("M");
  const f = await profile("F");
  let ticket = "";

  await step("1 owner A hosts an unclaimed board with card c1", async () => {
    await a.page.goto(base, { waitUntil: "load" });
    await openBoard(a.page, { timeout: TIMEOUT });
    const input = a.page.locator(".add-card input").first();
    await input.fill("c1");
    await input.press("Enter");
    await hasTitle(a.page, "c1");
    // The ticket must carry the host's relay address (card-links.mjs step 1).
    await a.page.waitForFunction(() => parseInt(globalThis.riftpipe?.boardLink?.()?.slice(128, 130) ?? "0", 16) > 0, null, {
      timeout: 40000,
    });
    ticket = await a.page.evaluate(() => globalThis.riftpipe.ticketLink());
    const url = new URL(ticket);
    if (url.searchParams.get("discovery") !== "dht" || url.searchParams.get("pkarr") !== PKARR) {
      throw new Error("the ticket link lost ?discovery=dht&pkarr=");
    }
  });

  await step("2 member M opens A's ticket link: Syncing…, then Claim once caught up with A; it publishes itself in the board record", async () => {
    await m.page.goto(ticket, { waitUntil: "load" });
    await hasTitle(m.page, "c1");
    await m.page.locator(".auth-bar .lock-btn").waitFor({ timeout: TIMEOUT });
    if (!(await m.page.evaluate(() => globalThis.syncingShown))) throw new Error("M never said Syncing… before it offered Claim");
    if (!(await m.page.evaluate(() => globalThis.riftpipe.meshCaughtUpTopic()))) throw new Error("M offers Claim but hasn't caught up");
    await logged(m, "[rendezvous] published board record", "M never published the board record");
  });

  await step("3 A closes for good; fresh F opens A's ticket link, finds M, says Syncing…, then offers Claim once caught up with M", async () => {
    await a.ctx.close();
    await f.page.goto(ticket, { waitUntil: "load" });
    await hasTitle(f.page, "c1", FIND_TIMEOUT);
    await f.page.locator(".auth-bar .lock-btn").waitFor({ timeout: FIND_TIMEOUT }).catch(async (err) => {
      await dump("M", m, false);
      await dump("F", f, true);
      throw err;
    });
    if (!(await f.page.evaluate(() => globalThis.syncingShown))) throw new Error("F never said Syncing… before it offered Claim");
    if (!f.lines.some((l) => l.includes("[rendezvous] found"))) throw new Error("F never resolved the board record");
    if (!(await f.page.evaluate(() => globalThis.riftpipe.meshCaughtUpTopic()))) throw new Error("F offers Claim but hasn't caught up");
    if ((await f.page.evaluate(() => globalThis.riftpipe.authState())).locked) throw new Error("F sees the board as claimed");
  });

  await step("4 F claims the board; M takes F's claim", async () => {
    await f.page.locator(".auth-bar .lock-btn").click();
    await f.page.waitForSelector(".auth-bar .auth-status.owner", { timeout: TIMEOUT });
    const owner = await f.page.evaluate(() => globalThis.riftpipe.authState());
    if (!owner.locked || !owner.isAuthor) throw new Error(`F isn't the owner: ${JSON.stringify(owner)}`);
    await m.page.waitForFunction(() => globalThis.riftpipe.authState().locked, null, { timeout: TIMEOUT, polling: 250 });
    await m.page.locator(".auth-bar .lock-btn").waitFor({ state: "detached", timeout: TIMEOUT });
    const taken = await m.page.evaluate(() => globalThis.riftpipe.authState());
    if (taken.author !== owner.device) throw new Error(`M follows another claim: ${JSON.stringify(taken)}`);
  });

  console.log("claim-any-member: ok");
} finally {
  await browser.close();
}
