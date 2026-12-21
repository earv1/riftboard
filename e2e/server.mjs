// End-to-end test for Share -> Add server, epoch-keyed head status (zero second wake),
// offline-host joiner catch-up + join request via ServerHint, and Remove server
// (epoch rotation + member revocation + DELETE /admin/boards/{topic}).
//
// Run via: bash e2e/run-server.sh
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { chromium } from "playwright";
import { decodeTicket, launchBrowser, openBoard, waitForHostTicket } from "./boards.mjs";

const PORT = process.env.PORT || "8145";
const SERVER_WAKE_URL = process.env.SERVER_WAKE_URL;
const SERVER_ADMIN_TOKEN = process.env.SERVER_ADMIN_TOKEN;
const HEAD_BASE_URL = process.env.HEAD_BASE_URL;
if (!SERVER_WAKE_URL || !SERVER_ADMIN_TOKEN || !HEAD_BASE_URL) {
  throw new Error("SERVER_WAKE_URL, SERVER_ADMIN_TOKEN, and HEAD_BASE_URL are required (run via e2e/run-server.sh)");
}

const base = `http://127.0.0.1:${PORT}/`;
const IROH_NET = process.env.RIFTPIPE_IROH_RELAY
  ? { relay: process.env.RIFTPIPE_IROH_RELAY, pkarr: process.env.RIFTPIPE_IROH_PKARR || "" }
  : null;
const HERMETIC_PROXY = { server: "http://127.0.0.1:9", bypass: "127.0.0.1,localhost,[::1]" };

const fail = (m) => {
  console.error("FAIL:", m);
  process.exitCode = 1;
  throw new Error(m);
};
const wait = (ms) => new Promise((r) => setTimeout(r, ms));

async function hasCard(page, title) {
  return page.evaluate(
    (t) => Array.from(document.querySelectorAll(".card .title")).some((e) => e.textContent?.trim() === t),
    title,
  );
}
async function waitCard(page, title, ms = 15000) {
  const end = Date.now() + ms;
  while (Date.now() < end) {
    if (await hasCard(page, title)) return true;
    await wait(200);
  }
  return false;
}
async function addCard(page, title) {
  const input = page.locator(".add-card input").first();
  await input.fill(title);
  await input.press("Enter");
}
const authState = (page) => page.evaluate(() => window.riftpipe.authState());
const boardMembers = (page) => page.evaluate(() => window.riftpipe.boardMembers());

async function openPersistentHost(profileDir) {
  const opts = IROH_NET ? { headless: true, proxy: HERMETIC_PROXY } : { headless: true };
  const ctx = await chromium.launchPersistentContext(profileDir, opts);
  if (IROH_NET) {
    await ctx.addInitScript((net) => {
      globalThis.riftpipeIrohNet = net;
    }, IROH_NET);
  }
  const page = ctx.pages()[0] || (await ctx.newPage());
  return { ctx, page };
}

const profileDirA = mkdtempSync(join(tmpdir(), "riftboard-server-a-"));
let ctxA = null;
let browserB = null;

try {
  // 1. Browser A hosts a Restricted board and adds a card before adding the server.
  let pageA;
  ({ ctx: ctxA, page: pageA } = await openPersistentHost(profileDirA));
  let aWakePosts = 0;
  let aHeadGets = 0;
  pageA.on("request", (req) => {
    const url = req.url();
    if (req.method() === "POST" && url === SERVER_WAKE_URL) aWakePosts++;
    if (req.method() === "GET" && url.startsWith(HEAD_BASE_URL + "/")) aHeadGets++;
  });

  await pageA.goto(base, { waitUntil: "load" });
  await openBoard(pageA, { timeout: 25000 });
  await waitForHostTicket(pageA, { timeout: 40000 });

  await addCard(pageA, "seeded-before-server");
  if (!(await waitCard(pageA, "seeded-before-server", 5000))) fail("A failed to create initial card");

  // Claim the board (Restricted mode by default).
  await pageA.locator(".lock-btn").click();
  await pageA.waitForFunction(() => window.riftpipe.authState().locked === true, { timeout: 10000 });
  const claimedState = await authState(pageA);
  if (!claimedState.locked || !claimedState.isAdmin || claimedState.access !== "restricted") {
    fail(`A should be claimed Restricted Admin, got ${JSON.stringify(claimedState)}`);
  }
  const epochBeforeServer = claimedState.epoch;
  console.log(`✓ A created Restricted board (epoch ${epochBeforeServer})`);

  // 2. Share -> Add server: enroll, seed wake, verify head status without second wake.
  await pageA.locator(".share-btn").click();
  await pageA.locator(".server-add-toggle").waitFor({ timeout: 5000 });
  await pageA.locator(".server-add-toggle").click();
  await pageA.locator(".server-url-input").fill(SERVER_WAKE_URL);
  await pageA.locator(".server-token-input").fill(SERVER_ADMIN_TOKEN);
  await pageA.locator(".server-add-submit").click();

  await pageA.locator(".server-configured").waitFor({ timeout: 30000 });
  await pageA.waitForFunction(
    () => (document.querySelector(".server-status-badge")?.textContent || "").includes("Server synced"),
    { timeout: 15000 },
  );
  const badgeText = await pageA.locator(".server-status-badge").textContent();
  console.log(`✓ A enrolled & seeded server (badge: ${badgeText?.trim()})`);

  const afterAddAuth = await authState(pageA);
  if (!afterAddAuth.server?.trusted || !afterAddAuth.server?.deviceId) {
    fail(`A authState().server should be trusted after add, got ${JSON.stringify(afterAddAuth.server)}`);
  }
  const serverDeviceId = afterAddAuth.server.deviceId;
  const membersAfterAdd = await boardMembers(pageA);
  if (!membersAfterAdd.some((m) => m.device === serverDeviceId && m.role === "member")) {
    fail(`server device ${serverDeviceId.slice(0, 8)} not in boardMembers: ${JSON.stringify(membersAfterAdd)}`);
  }

  // Verify boardLink() upgraded to a t2. ticket carrying ServerHint (TLV tag 1).
  const ticketWithHint = await pageA.evaluate(() => globalThis.riftpipe.boardLink());
  const decodedWithHint = decodeTicket(ticketWithHint);
  if (!decodedWithHint || decodedWithHint.version !== 2 || !decodedWithHint.exts.some(([tag]) => tag === 1)) {
    fail(`boardLink() did not upgrade to t2. ticket with ServerHint: ${ticketWithHint}`);
  }
  console.log("✓ A boardLink() carries ServerHint (t2. tag 1) and server is Member");

  // Verify local config saved in localStorage only (never written to synced board files).
  const savedLocal = await pageA.evaluate(() => localStorage.getItem("riftboard:server-config"));
  if (!savedLocal || !savedLocal.includes(SERVER_ADMIN_TOKEN)) {
    fail("localStorage riftboard:server-config did not store local server config");
  }
  const leakedInFiles = await pageA.evaluate(async (tok) => {
    const entries = await window.riftpipe.listDir("");
    for (const name of entries) {
      const txt = await window.riftpipe.readFile(name);
      if (txt && txt.includes(tok)) return name;
    }
    return null;
  }, SERVER_ADMIN_TOKEN);
  if (leakedInFiles) fail(`ADMIN_TOKEN leaked into synced file ${leakedInFiles}`);

  // Check status again via head object and verify ZERO additional POST /wake.
  const wakesBeforeCheck = aWakePosts;
  const headGetsBeforeCheck = aHeadGets;
  // Capture the actual head object URL fetched during Check status so we can verify DELETE removes it.
  let observedHeadUrl = null;
  pageA.on("request", (req) => {
    if (req.method() === "GET" && req.url().startsWith(HEAD_BASE_URL + "/")) {
      observedHeadUrl = req.url();
    }
  });
  await pageA.locator(".server-refresh-btn").click();
  await wait(800);
  const st = await pageA.evaluate(() => window.riftpipe.serverStatus());
  if (st.headCheck !== "up_to_date" || !st.lastServerSyncMs) {
    fail(`expected headCheck=up_to_date with lastServerSyncMs, got ${JSON.stringify(st)}`);
  }
  if (aHeadGets <= headGetsBeforeCheck || !observedHeadUrl) fail("Check status did not fetch head object");
  if (aWakePosts !== wakesBeforeCheck) {
    fail(`Check status woke server unexpectedly (${wakesBeforeCheck} -> ${aWakePosts})`);
  }
  console.log("✓ Head check confirmed up_to_date from epoch-keyed head object with zero second wake");

  // 3. Close Browser A (host offline); Browser B opens t2. link carrying ServerHint.
  await ctxA.close();
  ctxA = null;
  console.log("✓ Browser A closed (host offline)");

  browserB = await launchBrowser({ headless: true });
  const ctxB = await browserB.newContext();
  const pageB = await ctxB.newPage();
  let bWakePosts = 0;
  pageB.on("request", (req) => {
    if (req.method() === "POST" && req.url() === SERVER_WAKE_URL) bWakePosts++;
  });

  await pageB.goto(base + "#" + ticketWithHint, { waitUntil: "load" });
  await pageB.waitForSelector(".auth-status.no-access", { timeout: 30000 });
  const bState = await authState(pageB);
  if (!bState.locked || bState.authorized || bState.canRead) {
    fail(`B should observe locked Restricted board from server while A is offline, got ${JSON.stringify(bState)}`);
  }
  if (bWakePosts < 1) fail("B did not wake the server while A was offline");
  console.log(`✓ Browser B woke server (count=${bWakePosts}) and caught up to Restricted state while A offline`);

  // B asks to edit while A is still offline (deposits JoinRequest to server).
  await pageB.locator(".ask-name").fill("server-e2e-joiner");
  await pageB.locator(".ask-btn").click();
  await pageB.waitForSelector(".request-waiting .my-safety", { timeout: 10000 });
  const bId = bState.device;
  console.log(`✓ Browser B submitted join request (device ${bId.slice(0, 8)}…)`);

  // Give B's join request a moment to reach the server while A is offline.
  await wait(2500);

  // 4. Browser A returns, approves Browser B, verifies B reads seeded card, then removes server.
  ({ ctx: ctxA, page: pageA } = await openPersistentHost(profileDirA));
  await pageA.goto(base, { waitUntil: "load" });
  await openBoard(pageA, { timeout: 25000 });

  const approveBtn = pageA.locator(".req", { hasText: bId.slice(0, 8) }).locator(".approve-btn");
  await approveBtn.waitFor({ timeout: 25000 });
  await approveBtn.click();
  console.log("✓ Returning Browser A approved Browser B");

  await pageB.waitForSelector(".auth-status.editor", { timeout: 20000 });
  if (!(await waitCard(pageB, "seeded-before-server", 15000))) {
    fail("Approved Browser B did not receive seeded-before-server card");
  }
  console.log("✓ Approved Browser B reads seeded card");

  // 5. Browser A opens Share -> Remove server -> verify TrustEntry::Server cleared, epoch rotated, server revoked.
  const epochBeforeRemove = (await authState(pageA)).epoch;
  await pageA.locator(".share-btn").click();
  await pageA.locator(".server-remove-btn").waitFor({ timeout: 10000 });
  await pageA.locator(".server-remove-btn").click();
  await pageA.locator(".server-add-toggle:not([disabled])").waitFor({ timeout: 20000 });

  const afterRemoveAuth = await authState(pageA);
  if (afterRemoveAuth.server !== null) {
    fail(`authState().server should be null after Remove server, got ${JSON.stringify(afterRemoveAuth.server)}`);
  }
  if (afterRemoveAuth.epoch <= epochBeforeRemove) {
    fail(`epoch did not rotate on Remove server (${epochBeforeRemove} -> ${afterRemoveAuth.epoch})`);
  }
  const membersAfterRemove = await boardMembers(pageA);
  if (membersAfterRemove.some((m) => m.device === serverDeviceId)) {
    fail(`server device still in boardMembers after Remove server: ${JSON.stringify(membersAfterRemove)}`);
  }
  const ticketAfterRemove = await pageA.evaluate(() => globalThis.riftpipe.boardLink());
  const decodedAfterRemove = decodeTicket(ticketAfterRemove);
  if (!decodedAfterRemove || decodedAfterRemove.exts.some(([tag]) => tag === 1)) {
    fail(`boardLink() invalid or still carries ServerHint after Remove server: ${ticketAfterRemove}`);
  }
  const headAfterRemove = await fetch(observedHeadUrl);
  if (headAfterRemove.status !== 404) {
    fail(`expected head object ${observedHeadUrl} to be deleted (404), got ${headAfterRemove.status}`);
  }
  console.log(
    `✓ Remove server cleared TrustEntry::Server, rotated epoch (${epochBeforeRemove} -> ${afterRemoveAuth.epoch}), revoked server member, stripped ServerHint, and deleted head object`,
  );

  console.log("\nPASS — Share -> Add server, epoch-keyed head status, offline join via ServerHint, and Remove server work end to end");
} finally {
  if (browserB) await browserB.close().catch(() => {});
  if (ctxA) await ctxA.close().catch(() => {});
  rmSync(profileDirA, { recursive: true, force: true });
}
