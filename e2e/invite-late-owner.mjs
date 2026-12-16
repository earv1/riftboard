// An invite opened while the owner is away (riftpipe tk_a083285c). Owner A claims board Alpha, copies an invite link
// and closes the board. Fresh profile B opens the link and waits. A opens the board again 20 s later: B's request
// shows on A within LATE_OWNER_MS, not after the minutes a backed-off channel rendezvous took. A approves, and B lands
// on the board.
// Run: node e2e/invite-late-owner.mjs (needs the app on PORT, default 8194).
// BASE=<url> points at an already-served build instead (e.g. a staging deploy) for a measurement against the
// real public relays, the way shot-unknown-column.mjs does. LATE_OWNER_MS raises the step-3 timeout for such a
// run, so a slower-than-usual resolve is measured rather than failing the step before it can be timed.
import { launchBrowser } from "./boards.mjs";

const PORT = process.env.PORT || "8194";
const base = process.env.BASE || `http://127.0.0.1:${PORT}/`;
const TIMEOUT = 20000;
// From A starting to open the board to B's request in A's banner: the board opens, and B's next channel resolve
// (at most 10 s apart while it has no peers) finds A.
const LATE_OWNER_MS = process.env.LATE_OWNER_MS ? Number(process.env.LATE_OWNER_MS) : 30000;
const AWAY_MS = process.env.AWAY_MS ? Number(process.env.AWAY_MS) : 20000;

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
const until = (page, fn, arg, timeout = TIMEOUT) => page.waitForFunction(fn, arg, { timeout, polling: 250 });

const browser = await launchBrowser({ headless: true });
try {
  const owner = await browser.newContext({ permissions: ["clipboard-read", "clipboard-write"] });
  // A join-only deploy (src/siteConfig.ts) has no "claim a new board" form; A's browser skips its config.json, the
  // way any browser serving its own copy of the bundle would (siteConfig.ts: "UX, not a security boundary"), so a
  // measurement run against one (BASE=<join-only deploy>) can still claim a fresh board.
  await owner.route("**/config.json", (route) => route.fulfill({ status: 404, body: "" }));
  let a = await owner.newPage();
  const b = await (await browser.newContext()).newPage();
  let invite = "", code = "";

  await step("1 owner A starts and claims board Alpha, copies an invite link, and closes the board", async () => {
    await a.goto(base, { waitUntil: "load" });
    await a.waitForSelector(".first-board input[name=board-name]", { timeout: TIMEOUT });
    await a.locator(".first-board input[name=board-name]").fill("Alpha");
    await a.locator(".first-board button[type=submit]").click();
    await a.waitForSelector(".add-card input", { timeout: TIMEOUT });
    await a.locator(".lock-btn").click();
    await until(a, () => {
      const s = globalThis.riftpipe.authState();
      return s.isAuthor && s.epoch >= 1 && s.access === "restricted";
    });
    // The approval sends the board's link, which must carry A's relay address (`riftpipe:host-ticket`).
    await until(a, () => parseInt(globalThis.riftpipe?.boardLink?.()?.slice(128, 130) ?? "0", 16) > 0, null, 40000);
    await a.locator(".share-btn").click();
    await until(a, () => document.querySelector(".share-link-input")?.value.includes("#inv1."));
    invite = await a.locator(".share-link-input").inputValue();
    await a.locator(".copy-link-btn").click();
    await a.locator(".share-invites .share-invite").waitFor({ timeout: TIMEOUT });
    await a.locator(".share-close").click();
    await a.close();
  });

  await step(`2 fresh profile B opens the invite and is still waiting ${AWAY_MS / 1000} s later`, async () => {
    await b.goto(invite, { waitUntil: "load" });
    await b.waitForSelector(".invite-ask .invite-ask-wait", { timeout: TIMEOUT });
    await until(b, () => /^[0-9a-f]{4} [0-9a-f]{4}$/.test(document.querySelector(".invite-ask .safety")?.textContent ?? ""));
    code = (await b.locator(".invite-ask .safety").textContent())?.trim() ?? "";
    await b.waitForTimeout(AWAY_MS);
    const state = await b.evaluate(() => globalThis.riftpipe.inviteState());
    if (state.state !== "waiting" || state.peers !== 0) throw new Error(`B's request isn't waiting alone: ${JSON.stringify(state)}`);
  });

  await step(`3 A opens the board again: B's request shows within ${LATE_OWNER_MS / 1000} s; A approves, B lands on the board`, async () => {
    a = await owner.newPage();
    const t0 = Date.now();
    await a.goto(`${base}?b=alpha`, { waitUntil: "load" });
    await a.waitForSelector(".add-card input", { timeout: TIMEOUT });
    const row = a.locator(".invite-request", { has: a.locator(".safety", { hasText: code }) });
    await row.waitFor({ timeout: Math.max(1, LATE_OWNER_MS - (Date.now() - t0)) });
    console.log(`  B's request showed ${((Date.now() - t0) / 1000).toFixed(1)} s after A started opening the board`);
    await row.getByRole("button", { name: "Approve" }).click();
    await b.waitForSelector(".auth-status.editor", { timeout: 40000 });
    if (new URL(b.url()).searchParams.get("b") !== "alpha") throw new Error(`B's address bar ${b.url()}`);
  });

  console.log("invite-late-owner: ok");
} finally {
  await browser.close();
}
