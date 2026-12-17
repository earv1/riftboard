// Creator-bound claim gating + legacy catch-up-from-any-member (riftpipe tk_4ccb7365, tk_6c0785de).
// Part 1 (v2 `t2.` creator-bound board): Owner A hosts an unclaimed board with card c1. Non-creator M opens A's
// `t2.` link, says Syncing… while catching up, and settles to "Unclaimed · created on another device" with
// `canClaim === false`, never offered `.lock-btn`, `.passkey-claim-btn`, or `.share-claim-btn`; both `lockBoard()`
// and `claimWithPasskey()` reject with the creator-only error. A closes for good; fresh profile F finds M via
// pkarr (`?discovery=dht`), catches up with M, and hits the same creator-only gating.
// Part 2 (legacy v1 `.riftpipe-host` fixture): A legacy v1 CLI host serves card legacy-c1. Member LM catches up
// with it, says Syncing…, is offered Claim (doesn't claim), and publishes itself in the board record. The legacy
// host stops for good; fresh profile LF finds LM via pkarr, catches up with LM, says Syncing…, is offered Claim,
// and claims the board; LM takes LF's claim.
// Run: under deploy/ci/hermetic-net.sh (it sets RIFTPIPE_IROH_PKARR), node e2e/claim-any-member.mjs (needs the app on
// PORT, default 8194, and RIFTPIPE_BIN / BIN / riftpipe on PATH).
import { spawn } from "node:child_process";
import { randomBytes } from "node:crypto";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";
import { decodeTicket, launchBrowser, openBoard, waitForHostTicket } from "./boards.mjs";

const PORT = process.env.PORT || "8194";
const PKARR = process.env.RIFTPIPE_IROH_PKARR;
const BIN = process.env.BIN || process.env.RIFTPIPE_BIN || "riftpipe";
if (!PKARR) throw new Error("usage: run under deploy/ci/hermetic-net.sh, which sets RIFTPIPE_IROH_PKARR");
// Use `localhost` (a valid WebAuthn RP ID, unlike 127.0.0.1) so `claimWithPasskey()` runs through
// `active_claim_ready()` and exercises `.passkey-claim-btn` gating.
const base = `http://localhost:${PORT}/?discovery=dht&pkarr=${encodeURIComponent(PKARR)}`;
const TIMEOUT = 20000;
const FIND_TIMEOUT = 90000;
const CREATOR_ONLY_RE = /Only the board's creator/i;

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

const expectRejectedCreatorOnly = async (who, label, fnName) => {
  const res = await who.page.evaluate(async (name) => {
    try {
      const val = await globalThis.riftpipe[name]();
      return { rejected: false, val };
    } catch (e) {
      return { rejected: true, msg: e instanceof Error ? e.message : String(e) };
    }
  }, fnName);
  if (!res.rejected || !CREATOR_ONLY_RE.test(res.msg)) {
    throw new Error(`${label} ${fnName}() should reject with creator-only error, got ${JSON.stringify(res)}`);
  }
};

const browser = await launchBrowser({ headless: true });
let legacyCli = null;
let legacyDir = "";
let legacyTicketFile = "";
try {
  /** A fresh profile: its context, its page, its console lines, whether it said Syncing… (`syncingShown`),
   *  and whether it ever showed a Claim control (`claimOffered`). */
  const profile = async (tag) => {
    const ctx = await browser.newContext();
    await ctx.addInitScript(() => {
      globalThis.syncingShown = false;
      globalThis.claimOffered = "";
      new MutationObserver(() => {
        if (document.querySelector(".auth-bar .auth-status.syncing")) globalThis.syncingShown = true;
        if (!globalThis.claimOffered) {
          const claim = document.querySelector(".lock-btn, .passkey-claim-btn, .share-claim-btn");
          if (claim) globalThis.claimOffered = `${claim.className}: ${JSON.stringify(globalThis.riftpipe?.authState?.() ?? null)}`;
        }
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
  /** On a failure: what `who` knows about the mesh and the board's auth, and its last mesh log lines. */
  const dump = async (tag, who) => {
    const state = await who.page.evaluate(() => {
      const r = globalThis.riftpipe;
      return {
        auth: r.authState(), caughtUp: r.meshCaughtUpTopic() ?? null, status: r.meshStatus(), peers: r.connectedPeers(),
        stats: r.meshStats(),
      };
    }).catch((e) => `unavailable: ${e}`);
    console.log(`${tag}: ${JSON.stringify(state)}`);
    for (const l of who.lines.filter((l) => /\[(mesh|rendezvous|discovery)\]/.test(l)).slice(-30)) console.log(`${tag} | ${l}`);
  };

  // --- Part 1: Creator-bound (`t2.`) board ---
  const a = await profile("A");
  const m = await profile("M");
  const f = await profile("F");
  let ticket = "";
  let aDevice = "";

  await step("1 owner A hosts an unclaimed creator-bound (t2.) board with card c1", async () => {
    await a.page.goto(base, { waitUntil: "load" });
    await openBoard(a.page, { timeout: TIMEOUT });
    const input = a.page.locator(".add-card input").first();
    await input.fill("c1");
    await input.press("Enter");
    await hasTitle(a.page, "c1");
    await a.page.locator(".auth-bar .lock-btn").waitFor({ timeout: TIMEOUT });
    await a.page.locator(".auth-bar .passkey-claim-btn").waitFor({ timeout: TIMEOUT });
    const st = await a.page.evaluate(() => globalThis.riftpipe.authState());
    if (st.locked || !st.canClaim || !st.creator || st.creator !== st.device || st.delegated) {
      throw new Error(`unexpected creator authState on A: ${JSON.stringify(st)}`);
    }
    aDevice = st.device;
    await waitForHostTicket(a.page);
    ticket = await a.page.evaluate(() => globalThis.riftpipe.ticketLink());
    const url = new URL(ticket);
    if (url.searchParams.get("discovery") !== "dht" || url.searchParams.get("pkarr") !== PKARR) {
      throw new Error("the ticket link lost ?discovery=dht&pkarr=");
    }
    const decoded = decodeTicket(url.hash.slice(1));
    if (!decoded || decoded.version !== 2 || decoded.kind !== "creator-bound") {
      throw new Error(`expected creator-bound t2. ticket, got ${JSON.stringify(decoded)}`);
    }
  });

  await step("2 non-creator M opens A's t2. link: Syncing…, creator-only gated (no Claim UI, lockBoard & claimWithPasskey reject)", async () => {
    await m.page.goto(ticket, { waitUntil: "load" });
    await hasTitle(m.page, "c1");
    await m.page.locator(".auth-bar .awaiting-delegation").waitFor({ timeout: TIMEOUT });
    if (!(await m.page.evaluate(() => globalThis.syncingShown))) throw new Error("M never said Syncing… before settling");
    if (!(await m.page.evaluate(() => globalThis.riftpipe.meshCaughtUpTopic()))) throw new Error("M settled before catching up");
    const st = await m.page.evaluate(() => globalThis.riftpipe.authState());
    if (st.locked || st.canClaim || st.creator !== aDevice || st.delegated) {
      throw new Error(`unexpected non-creator authState on M: ${JSON.stringify(st)}`);
    }
    await m.page.locator(".share-btn").click();
    await m.page.locator(".share-dialog .awaiting-delegation").waitFor({ timeout: TIMEOUT });
    if (await m.page.locator(".share-dialog .share-claim-btn").count()) {
      throw new Error("Share dialog offered Claim to non-creator M");
    }
    await m.page.locator(".share-close").click();
    const offered = await m.page.evaluate(() => globalThis.claimOffered);
    if (offered) throw new Error(`M was offered Claim: ${offered}`);
    await expectRejectedCreatorOnly(m, "M", "lockBoard");
    await expectRejectedCreatorOnly(m, "M", "claimWithPasskey");
    if ((await m.page.evaluate(() => globalThis.riftpipe.authState())).locked) throw new Error("M unexpectedly locked the board");
    await logged(m, "[rendezvous] published board record", "M never published the board record");
  });

  await step("3 A closes for good; fresh non-creator F finds M via pkarr and is also creator-only gated", async () => {
    await a.ctx.close();
    await f.page.goto(ticket, { waitUntil: "load" });
    await hasTitle(f.page, "c1", FIND_TIMEOUT);
    await f.page.locator(".auth-bar .awaiting-delegation").waitFor({ timeout: FIND_TIMEOUT }).catch(async (err) => {
      await dump("M", m);
      await dump("F", f);
      throw err;
    });
    if (!(await f.page.evaluate(() => globalThis.syncingShown))) throw new Error("F never said Syncing… before settling");
    if (!f.lines.some((l) => l.includes("[rendezvous] found"))) throw new Error("F never resolved the board record");
    if (!(await f.page.evaluate(() => globalThis.riftpipe.meshCaughtUpTopic()))) throw new Error("F settled before catching up");
    const st = await f.page.evaluate(() => globalThis.riftpipe.authState());
    if (st.locked || st.canClaim || st.creator !== aDevice || st.delegated) {
      throw new Error(`unexpected non-creator authState on F: ${JSON.stringify(st)}`);
    }
    await f.page.locator(".share-btn").click();
    await f.page.locator(".share-dialog .awaiting-delegation").waitFor({ timeout: TIMEOUT });
    if (await f.page.locator(".share-dialog .share-claim-btn").count()) {
      throw new Error("Share dialog offered Claim to non-creator F");
    }
    await f.page.locator(".share-close").click();
    const offered = await f.page.evaluate(() => globalThis.claimOffered);
    if (offered) throw new Error(`F was offered Claim: ${offered}`);
    await expectRejectedCreatorOnly(f, "F", "lockBoard");
    await expectRejectedCreatorOnly(f, "F", "claimWithPasskey");
    if ((await f.page.evaluate(() => globalThis.riftpipe.authState())).locked) throw new Error("F unexpectedly locked the board");
    await m.ctx.close();
    await f.ctx.close();
  });

  // --- Part 2: Legacy v1 `.riftpipe-host` board (catch-up-from-any-member still lets a joiner claim) ---
  const lm = await profile("LM");
  const lf = await profile("LF");
  let legacyUrl = "";

  await step("4 legacy v1 .riftpipe-host fixture serves an unclaimed bare-hex board with legacy-c1", async () => {
    legacyDir = mkdtempSync(join(tmpdir(), "riftboard-legacy-claim-"));
    mkdirSync(join(legacyDir, "tickets", "tk_legacy01"), { recursive: true });
    writeFileSync(join(legacyDir, "tickets", "tk_legacy01", "card.md"), "# legacy-c1\n");
    writeFileSync(join(legacyDir, "tickets", "tk_legacy01", "row.toml"), 'column = "Todo"\ndone = false\nposition = 1\n');
    const hostFile = join(legacyDir, ".riftpipe-host");
    writeFileSync(hostFile, `${randomBytes(32).toString("hex")}\n${randomBytes(32).toString("hex")}\n`);
    chmodSync(hostFile, 0o600);
    legacyTicketFile = `${realpathSync(legacyDir)}.ticket`;
    rmSync(legacyTicketFile, { force: true });

    let stderr = "";
    legacyCli = spawn(BIN, ["connect", "--accept", legacyDir], { stdio: ["ignore", "ignore", "pipe"] });
    legacyCli.stderr.on("data", (d) => { stderr += d.toString(); });
    let rawTicket = "";
    for (let i = 0; i < 200 && !rawTicket; i++) {
      if (existsSync(legacyTicketFile)) rawTicket = readFileSync(legacyTicketFile, "utf8").trim();
      if (!rawTicket) await sleep(200);
    }
    if (!rawTicket) throw new Error(`legacy CLI never wrote ${legacyTicketFile}\n${stderr.slice(-500)}`);
    const decoded = decodeTicket(rawTicket);
    if (!decoded || decoded.version !== 1 || decoded.kind !== "legacy") {
      throw new Error(`expected v1 bare-hex ticket from .riftpipe-host, got ${JSON.stringify(decoded)}`);
    }
    legacyUrl = `${base}#${rawTicket}`;
  });

  await step("5 legacy member LM opens v1 link: Syncing…, then offered Claim once caught up; publishes board record", async () => {
    await lm.page.goto(legacyUrl, { waitUntil: "load" });
    await hasTitle(lm.page, "legacy-c1", FIND_TIMEOUT);
    await lm.page.locator(".auth-bar .lock-btn").waitFor({ timeout: TIMEOUT });
    if (!(await lm.page.evaluate(() => globalThis.syncingShown))) throw new Error("LM never said Syncing… before offering Claim");
    if (!(await lm.page.evaluate(() => globalThis.riftpipe.meshCaughtUpTopic()))) throw new Error("LM offers Claim before catching up");
    const st = await lm.page.evaluate(() => globalThis.riftpipe.authState());
    if (st.locked || !st.canClaim || st.creator !== "") {
      throw new Error(`unexpected legacy authState on LM: ${JSON.stringify(st)}`);
    }
    await logged(lm, "[rendezvous] published board record", "LM never published the board record");
  });

  await step("6 legacy host stops; fresh LF finds LM, catches up, says Syncing…, and claims; LM takes LF's claim", async () => {
    const exited = new Promise((res) => legacyCli.once("exit", res));
    legacyCli.kill("SIGTERM");
    await exited;
    legacyCli = null;

    await lf.page.goto(legacyUrl, { waitUntil: "load" });
    await hasTitle(lf.page, "legacy-c1", FIND_TIMEOUT);
    await lf.page.locator(".auth-bar .lock-btn").waitFor({ timeout: FIND_TIMEOUT }).catch(async (err) => {
      await dump("LM", lm);
      await dump("LF", lf);
      throw err;
    });
    if (!(await lf.page.evaluate(() => globalThis.syncingShown))) throw new Error("LF never said Syncing… before offering Claim");
    if (!lf.lines.some((l) => l.includes("[rendezvous] found"))) throw new Error("LF never resolved the board record");
    if (!(await lf.page.evaluate(() => globalThis.riftpipe.meshCaughtUpTopic()))) throw new Error("LF offers Claim before catching up");
    if ((await lf.page.evaluate(() => globalThis.riftpipe.authState())).locked) throw new Error("LF sees the board as claimed");

    await lf.page.locator(".auth-bar .lock-btn").click();
    await lf.page.waitForSelector(".auth-bar .auth-status.owner", { timeout: TIMEOUT });
    const owner = await lf.page.evaluate(() => globalThis.riftpipe.authState());
    if (!owner.locked || !owner.isAuthor) throw new Error(`LF isn't the owner: ${JSON.stringify(owner)}`);
    await lm.page.waitForFunction(() => globalThis.riftpipe.authState().locked, null, { timeout: TIMEOUT, polling: 250 });
    await lm.page.locator(".auth-bar .lock-btn").waitFor({ state: "detached", timeout: TIMEOUT });
    const taken = await lm.page.evaluate(() => globalThis.riftpipe.authState());
    if (taken.author !== owner.device) throw new Error(`LM follows another claim: ${JSON.stringify(taken)}`);
  });

  console.log("claim-any-member: ok");
} finally {
  if (legacyCli) {
    legacyCli.kill("SIGTERM");
    await new Promise((res) => legacyCli.once("exit", res));
  }
  if (legacyTicketFile) rmSync(legacyTicketFile, { force: true });
  if (legacyDir) rmSync(legacyDir, { recursive: true, force: true });
  await browser.close();
}
