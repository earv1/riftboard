// CLI-to-browser creator-bound claim delegation (riftpipe tk_4ccb7365):
// 1. Open v2 CLI host (`riftpipe connect --accept <dir>`) hosts a creator-bound `t2.` board with card `cli-seed`.
//    Browser B joins the `t2.` link: verifies `canClaim === false`, no Claim button shown, `"Unclaimed · created on
//    another device"` and `"Claim from creator…"` appear, device ID is copyable, and invalid `d1.` tokens show an
//    inline error.
// 2. Live delegation: CLI runs `riftpipe delegate-claim <dir> <B-device-id>` while hosting. Browser B receives
//    `MeshMsg::ClaimDelegation` live over gossip (without pasting), `canClaim` & `delegated` flip to `true`,
//    Claim + passkey Claim + delegated hint appear, B clicks Claim and becomes founder, and the CLI host persists
//    B as founder in `.riftpipe-auth.json` / `auth.state`.
// 3. Host restart persistence: B closes and the CLI host restarts on the same dir (same `t2.` board identity).
//    The restarted CLI host still reports B as founder, rejects a second `delegate-claim` ("board is already
//    claimed"), and serves B's claim to a fresh profile E even while B is offline.
// 4. Offline `d1.` token paste: a second open v2 CLI host serves `offline-seed`; browser C joins and catches up,
//    then the CLI host stops (offline). C reloads offline, CLI issues `delegate-claim <dir2> <C-device-id>` offline,
//    C rejects a wrong-board token (`tokenB`), pastes `tokenC` into `"Claim from creator…"`, immediately gets
//    `canClaim === true` + `delegated === true` (persisted across another offline reload), claims offline, and
//    the restarted CLI host accepts and persists C as founder.
// Run: node e2e/delegate-claim.mjs (needs the app on PORT, default 8195, and RIFTPIPE_BIN / BIN / riftpipe).
import { execFileSync, spawn } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";
import { decodeTicket, launchBrowser, ticketBoardId } from "./boards.mjs";

const PORT = process.env.PORT || "8195";
const BIN = process.env.BIN || process.env.RIFTPIPE_BIN || "riftpipe";
// Use `localhost` so WebAuthn `rpSupported()` is true and `.passkey-claim-btn` renders when `canClaim` flips on.
const base = `http://localhost:${PORT}/`;
const TIMEOUT = 30000;
const SYNC_TIMEOUT = 60000;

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

const hasTitle = (page, title, timeout = SYNC_TIMEOUT) =>
  page.waitForFunction(
    (t) => [...document.querySelectorAll(".card .title")].some((e) => e.textContent?.trim() === t),
    title,
    { timeout, polling: 250 },
  );

const seedBoard = (dir, id, title) => {
  mkdirSync(join(dir, "tickets", id), { recursive: true });
  writeFileSync(join(dir, "tickets", id, "card.md"), `# ${title}\n`);
  writeFileSync(join(dir, "tickets", id, "row.toml"), 'column = "Todo"\ndone = false\nposition = 1\n');
};

const activeProcs = new Set();
const tempDirs = [];
const tempTickets = [];

async function startCliHost(dir, tag) {
  const ticketFile = `${realpathSync(dir)}.ticket`;
  tempTickets.push(ticketFile);
  rmSync(ticketFile, { force: true });
  const proc = spawn(BIN, ["connect", "--accept", dir], { stdio: ["ignore", "ignore", "pipe"] });
  activeProcs.add(proc);
  let err = "";
  proc.stderr.on("data", (d) => { err += d.toString(); });
  proc.on("exit", () => activeProcs.delete(proc));
  let id = "";
  for (let i = 0; i < 300 && !id; i++) {
    const m = err.match(/\[mesh\] host id (\S+)/);
    if (m) id = m[1];
    else await sleep(200);
  }
  if (!id) throw new Error(`CLI ${tag} never printed its host id\n${err.slice(-600)}`);
  let ticket = "";
  for (let i = 0; i < 150 && !ticket; i++) {
    if (existsSync(ticketFile)) ticket = readFileSync(ticketFile, "utf8").trim();
    if (!ticket) await sleep(200);
  }
  if (!ticket) throw new Error(`CLI ${tag} never wrote ${ticketFile}\n${err.slice(-600)}`);
  return { proc, id, ticket, stderr: () => err };
}

async function stopCliHost(host) {
  if (!host?.proc || host.proc.exitCode !== null) return;
  const exited = new Promise((res) => host.proc.once("exit", res));
  host.proc.kill("SIGTERM");
  await exited;
}

function readAuthJson(dir) {
  const p = join(dir, ".riftpipe-auth.json");
  if (!existsSync(p)) return null;
  try {
    return JSON.parse(readFileSync(p, "utf8"));
  } catch {
    return null;
  }
}

async function waitForCliFounder(dir, expectedDevice, timeout = SYNC_TIMEOUT) {
  const deadline = Date.now() + timeout;
  while (Date.now() < deadline) {
    const state = readAuthJson(dir);
    if (state?.founder === expectedDevice && Array.isArray(state.members) &&
        state.members.some((m) => m.device === expectedDevice && m.founder === true)) {
      return state;
    }
    await sleep(200);
  }
  throw new Error(`CLI never persisted founder ${expectedDevice} in ${dir} (last: ${JSON.stringify(readAuthJson(dir))})`);
}

function runDelegateClaim(dir, deviceId, { expectFail = false } = {}) {
  try {
    const stdout = execFileSync(BIN, ["delegate-claim", dir, deviceId], {
      encoding: "utf8",
      stdio: ["ignore", "pipe", "pipe"],
    }).trim();
    if (expectFail) throw new Error(`expected delegate-claim to fail, but succeeded with ${stdout.slice(0, 24)}`);
    return stdout;
  } catch (err) {
    if (!expectFail) {
      const stderr = err?.stderr ? String(err.stderr).trim() : String(err);
      throw new Error(`delegate-claim failed: ${stderr}`);
    }
    return String(err?.stderr ?? err?.message ?? err).trim();
  }
}

const browser = await launchBrowser({ headless: true });
try {
  const dir1 = mkdtempSync(join(tmpdir(), "riftboard-delegate-live-"));
  const dir2 = mkdtempSync(join(tmpdir(), "riftboard-delegate-offline-"));
  tempDirs.push(dir1, dir2);
  seedBoard(dir1, "tk_seed0001", "cli-seed");
  seedBoard(dir2, "tk_seed0002", "offline-seed");

  let host1 = null;
  let bCtx = null;
  let b = null;
  let bDevice = "";
  let tokenB = "";

  await step("1 open v2 CLI host + browser B joins t2.: creator-only gated, device ID copyable, bad token rejected", async () => {
    host1 = await startCliHost(dir1, "live-1");
    const decoded = decodeTicket(host1.ticket);
    if (!decoded || decoded.version !== 2 || decoded.kind !== "creator-bound") {
      throw new Error(`expected v2 creator-bound ticket from CLI host, got ${JSON.stringify(decoded)}`);
    }

    bCtx = await browser.newContext({ permissions: ["clipboard-read", "clipboard-write"] });
    b = await bCtx.newPage();
    b.on("pageerror", (e) => console.log(`B pageerror: ${e.message}`));
    await b.goto(`${base}#${host1.ticket}`, { waitUntil: "load" });
    await hasTitle(b, "cli-seed");
    await b.locator(".auth-bar .awaiting-delegation").waitFor({ timeout: TIMEOUT });

    const st = await b.evaluate(() => globalThis.riftpipe.authState());
    if (st.locked || st.canClaim || st.delegated || !/^[0-9a-f]{64}$/.test(st.creator) || !/^[0-9a-f]{64}$/.test(st.device)) {
      throw new Error(`unexpected authState on non-creator B: ${JSON.stringify(st)}`);
    }
    bDevice = st.device;
    if (await b.locator(".lock-btn, .passkey-claim-btn, .share-claim-btn").count()) {
      throw new Error("non-creator B was offered a Claim control");
    }

    await b.locator(".auth-bar .claim-delegation-toggle").click();
    const shownId = (await b.locator(".auth-bar .claim-delegation-device").textContent())?.trim();
    if (shownId !== bDevice) throw new Error(`shown device id ${shownId} !== ${bDevice}`);
    await b.locator(".auth-bar .copy-device-id-btn").click();
    const copied = await b.evaluate(() => navigator.clipboard.readText());
    if (copied !== bDevice) throw new Error(`copied device id ${copied} !== ${bDevice}`);
    const cmdText = (await b.locator(".auth-bar .claim-delegation-cmd").textContent())?.trim();
    if (cmdText !== `riftpipe delegate-claim <board> ${bDevice}`) {
      throw new Error(`unexpected delegate-claim command hint: ${JSON.stringify(cmdText)}`);
    }

    await b.locator(".auth-bar .delegation-token-input").fill("d1.not-a-valid-token");
    await b.locator(".auth-bar .delegation-apply-btn").click();
    const errText = (await b.locator(".auth-bar .delegation-error").textContent())?.trim();
    if (errText !== "Invalid delegation token for this board and device") {
      throw new Error(`unexpected invalid-token error: ${JSON.stringify(errText)}`);
    }
  });

  await step("2 live CLI delegate-claim: B receives ClaimDelegation over gossip, claims, CLI persists B as founder", async () => {
    tokenB = runDelegateClaim(dir1, bDevice);
    if (!tokenB.startsWith("d1.")) throw new Error(`expected d1. token, got ${tokenB.slice(0, 20)}`);

    // Live gossip delivery: B does NOT paste tokenB — Claim and delegated hint appear automatically.
    await b.locator(".auth-bar .lock-btn").waitFor({ timeout: TIMEOUT });
    await b.locator(".auth-bar .passkey-claim-btn").waitFor({ timeout: TIMEOUT });
    await b.locator(".auth-bar .delegated-hint").waitFor({ timeout: TIMEOUT });
    if (await b.locator(".auth-bar .awaiting-delegation").count()) {
      throw new Error("awaiting-delegation stayed visible after live delegation arrived");
    }
    const pre = await b.evaluate(() => globalThis.riftpipe.authState());
    if (pre.locked || !pre.canClaim || !pre.delegated) {
      throw new Error(`expected canClaim && delegated on B after live delegation, got ${JSON.stringify(pre)}`);
    }

    await b.locator(".auth-bar .lock-btn").click();
    await b.locator(".auth-bar .auth-status.owner").waitFor({ timeout: TIMEOUT });
    const owned = await b.evaluate(() => globalThis.riftpipe.authState());
    if (!owned.locked || !owned.isAuthor || owned.author !== bDevice) {
      throw new Error(`B did not become founder after Claim: ${JSON.stringify(owned)}`);
    }

    await waitForCliFounder(dir1, bDevice);
  });

  await step("3 host restart persistence: restarted CLI keeps B as founder and serves B's claim with B offline", async () => {
    const firstBoardId = ticketBoardId(host1.ticket);
    await bCtx.close();
    bCtx = null;
    await stopCliHost(host1);
    host1 = null;

    host1 = await startCliHost(dir1, "live-2");
    if (ticketBoardId(host1.ticket) !== firstBoardId) {
      throw new Error("restarted CLI host changed board identity");
    }
    await waitForCliFounder(dir1, bDevice);

    const errMsg = runDelegateClaim(dir1, "11".repeat(32), { expectFail: true });
    if (!/already claimed/i.test(errMsg)) {
      throw new Error(`restarted CLI should reject delegate-claim on claimed board, got: ${errMsg}`);
    }

    // With founder B completely closed, a fresh profile E joins the restarted CLI host and receives B's claim.
    const eCtx = await browser.newContext();
    try {
      const e = await eCtx.newPage();
      e.on("pageerror", (err) => console.log(`E pageerror: ${err.message}`));
      await e.goto(`${base}#${host1.ticket}`, { waitUntil: "load" });
      await e.locator(".auth-bar .auth-status.no-access").waitFor({ timeout: SYNC_TIMEOUT });
      const st = await e.evaluate(() => globalThis.riftpipe.authState());
      if (!st.locked || st.author !== bDevice || st.canRead || st.canClaim) {
        throw new Error(`fresh profile E did not receive persisted founder B from restarted CLI: ${JSON.stringify(st)}`);
      }
    } finally {
      await eCtx.close();
    }
    await stopCliHost(host1);
    host1 = null;
  });

  await step("4 offline d1. token paste + reload persistence + CLI accepts offline delegated claim on restart", async () => {
    let host2 = await startCliHost(dir2, "offline-1");
    const cCtx = await browser.newContext();
    try {
      const c = await cCtx.newPage();
      c.on("pageerror", (e) => console.log(`C pageerror: ${e.message}`));
      await c.goto(`${base}#${host2.ticket}`, { waitUntil: "load" });
      await hasTitle(c, "offline-seed");
      await c.locator(".auth-bar .awaiting-delegation").waitFor({ timeout: TIMEOUT });
      const cDevice = await c.evaluate(() => globalThis.riftpipe.authState().device);
      if (!/^[0-9a-f]{64}$/.test(cDevice)) throw new Error(`unexpected C device id: ${cDevice}`);

      // Take CLI host completely offline before delegating.
      await stopCliHost(host2);
      host2 = null;

      // Reload C while CLI host is offline: awaitingDelegation + controls remain available.
      await c.reload({ waitUntil: "load" });
      await c.locator(".auth-bar .awaiting-delegation").waitFor({ timeout: TIMEOUT });

      // Issue d1. delegation token offline on dir2.
      const tokenC = runDelegateClaim(dir2, cDevice);
      if (!tokenC.startsWith("d1.")) throw new Error(`expected d1. token on dir2, got ${tokenC.slice(0, 20)}`);

      // Reject a valid token from the wrong board/device (tokenB).
      await c.locator(".auth-bar .claim-delegation-toggle").click();
      await c.locator(".auth-bar .delegation-token-input").fill(tokenB);
      await c.locator(".auth-bar .delegation-apply-btn").click();
      const wrongErr = (await c.locator(".auth-bar .delegation-error").textContent())?.trim();
      if (wrongErr !== "Invalid delegation token for this board and device") {
        throw new Error(`wrong-board token did not show inline error: ${JSON.stringify(wrongErr)}`);
      }

      // Paste the matching offline tokenC -> Claim appears immediately while CLI is still offline.
      await c.locator(".auth-bar .delegation-token-input").fill(tokenC);
      await c.locator(".auth-bar .delegation-apply-btn").click();
      await c.locator(".auth-bar .lock-btn").waitFor({ timeout: TIMEOUT });
      await c.locator(".auth-bar .delegated-hint").waitFor({ timeout: TIMEOUT });
      const afterPaste = await c.evaluate(() => globalThis.riftpipe.authState());
      if (afterPaste.locked || !afterPaste.canClaim || !afterPaste.delegated) {
        throw new Error(`unexpected authState on C after pasting tokenC: ${JSON.stringify(afterPaste)}`);
      }

      // Reload C again while offline: cached delegation survives reload.
      await c.reload({ waitUntil: "load" });
      await c.locator(".auth-bar .lock-btn").waitFor({ timeout: TIMEOUT });
      await c.locator(".auth-bar .delegated-hint").waitFor({ timeout: TIMEOUT });
      const afterReload = await c.evaluate(() => globalThis.riftpipe.authState());
      if (afterReload.locked || !afterReload.canClaim || !afterReload.delegated) {
        throw new Error(`delegation did not persist across reload on C: ${JSON.stringify(afterReload)}`);
      }

      // Claim offline while CLI is stopped.
      await c.locator(".auth-bar .lock-btn").click();
      await c.locator(".auth-bar .auth-status.owner").waitFor({ timeout: TIMEOUT });
      const cOwned = await c.evaluate(() => globalThis.riftpipe.authState());
      if (!cOwned.locked || !cOwned.isAuthor || cOwned.author !== cDevice) {
        throw new Error(`C did not become founder offline: ${JSON.stringify(cOwned)}`);
      }

      // Restart CLI host on dir2: C's offline delegated claim syncs to it and persists.
      host2 = await startCliHost(dir2, "offline-2");
      await waitForCliFounder(dir2, cDevice);
      const errMsg = runDelegateClaim(dir2, "22".repeat(32), { expectFail: true });
      if (!/already claimed/i.test(errMsg)) {
        throw new Error(`restarted CLI host2 should reject delegate-claim after C's offline claim, got: ${errMsg}`);
      }
    } finally {
      await stopCliHost(host2);
      await cCtx.close();
    }
  });

  console.log("delegate-claim: ok");
} finally {
  for (const proc of [...activeProcs]) {
    try { proc.kill("SIGTERM"); } catch {}
  }
  await browser.close();
  for (const t of tempTickets) rmSync(t, { force: true });
  for (const d of tempDirs) rmSync(d, { recursive: true, force: true });
}
