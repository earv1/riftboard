// "Ask to edit", browser ↔ browser over the real sealed mesh, on both board types: a Restricted board
// (the joiner reads nothing yet) and an anyone-with-link Viewer board (the joiner reads, can't write).
// It is the only request (tk_1196e468): one "Ask to edit" button, one inbox entry, one approval, after
// which the joiner reads and edits. Owner A claims a board and writes a card; joiner B opens the share
// link, asks with a name and sees a safety code. Then (tk_94f9898f):
//   - joinerReload: B reloads while waiting; it must still be waiting, with the same safety code.
//   - A reloads (the owner opening the board later). A's inbox lives in memory, so the ask must reach
//     the reloaded A again: B keeps re-announcing a pending ask (riftpipe ≥ 0.1.1).
// A's inbox shows B with B's safety code; A approves; B reads A's card and its own edit reaches A.
// Run: node e2e/ask-to-edit.mjs (needs the app on PORT, default 8192).
import { launchBrowser, openBoard } from "./boards.mjs";

const PORT = process.env.PORT || "8192";
const base = `http://127.0.0.1:${PORT}/`;
const TIMEOUT = 20000;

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
const authState = (page) => page.evaluate(() => globalThis.riftpipe.authState());
const until = (page, fn, arg, timeout = TIMEOUT) => page.waitForFunction(fn, arg, { timeout, polling: 250 });
const hasTitle = (page, title, timeout = TIMEOUT) =>
  until(page, (t) => [...document.querySelectorAll(".card .title")].some((e) => e.textContent?.trim() === t), title, timeout);
async function addCard(page, title) {
  const input = page.locator(".add-card input").first();
  await input.fill(title);
  await input.press("Enter");
  await hasTitle(page, title);
}

/** `mode`: "restricted" (B reads nothing until approved) or "viewer" (B reads, can't write). */
async function askToEdit({ mode, joinerReload }) {
  const viewer = mode === "viewer";
  const browser = await launchBrowser({ headless: true });
  try {
    const a = await (await browser.newContext()).newPage();
    const b = await (await browser.newContext()).newPage();
    let invite = "", safety = "", bId = "";

    await step(`1 owner A claims a ${mode} board with a card`, async () => {
      await a.goto(base, { waitUntil: "load" });
      await openBoard(a);
      await addCard(a, "owner-card");
      await a.locator(".lock-btn").click();
      await until(a, () => {
        const s = globalThis.riftpipe.authState();
        return s.isAuthor && s.epoch >= 1;
      });
      if (viewer) {
        await a.locator(".share-btn").click();
        await a.locator(".access-select").selectOption("viewer");
        await until(a, () => globalThis.riftpipe.authState().access === "viewer");
        await a.locator(".share-close").click();
      }
      // The invite must carry A's relay address (`riftpipe:host-ticket`; card-links.mjs step 1).
      await until(a, () => parseInt(globalThis.riftpipe?.boardLink?.()?.slice(128, 130) ?? "0", 16) > 0, null, 40000);
      invite = await a.evaluate(() => globalThis.riftpipe.ticketLink());
    });

    await step(`2 joiner B opens the link, sees the one "Ask to edit" button and asks`, async () => {
      await b.goto(invite, { waitUntil: "load" });
      await b.waitForSelector(viewer ? ".auth-status.view-only" : ".auth-status.no-access", { timeout: 40000 });
      bId = (await authState(b)).device;
      const asks = await b.locator(".auth-bar button", { hasText: /^Ask/ }).allInnerTexts();
      if (JSON.stringify(asks.map((t) => t.trim())) !== JSON.stringify(["Ask to edit"])) throw new Error(`ask buttons ${JSON.stringify(asks)}`);
      await b.locator(".ask-name").fill("e2e joiner");
      await b.locator(".ask-btn").click();
      await b.waitForSelector(".request-waiting .my-safety", { timeout: TIMEOUT });
      safety = (await b.locator(".request-waiting .my-safety").innerText()).trim();
      if (!/^[0-9a-f]{4} [0-9a-f]{4}$/.test(safety)) throw new Error(`safety code ${JSON.stringify(safety)}`);
    });

    if (joinerReload) {
      await step("3 B reloads while waiting: still waiting, same safety code", async () => {
        await b.reload({ waitUntil: "load" });
        await b.waitForSelector(viewer ? ".auth-status.view-only" : ".auth-status.no-access", { timeout: 40000 });
        await b.waitForSelector(".request-waiting .my-safety", { timeout: TIMEOUT });
        const again = (await b.locator(".request-waiting .my-safety").innerText()).trim();
        if (again !== safety) throw new Error(`safety code after reload ${JSON.stringify(again)}, was ${JSON.stringify(safety)}`);
      });
    }

    await step("4 A reloads (opens the board later) and its inbox shows B with B's safety code", async () => {
      await a.reload({ waitUntil: "load" });
      await a.waitForSelector(".add-card input", { timeout: TIMEOUT });
      const row = a.locator(".req", { hasText: bId.slice(0, 8) });
      await row.waitFor({ timeout: 45000 });
      const text = await row.innerText();
      if (!text.includes(safety)) throw new Error(`inbox row ${JSON.stringify(text)} lacks B's safety code ${safety}`);
      const rows = await a.locator(".req").allInnerTexts();
      if (rows.length !== 1) throw new Error(`one inbox entry per device, got ${JSON.stringify(rows)}`);
    });

    await step("5 A approves; B reads A's card and B's edit reaches A", async () => {
      await a.locator(".req", { hasText: bId.slice(0, 8) }).locator(".approve-btn").click();
      await until(b, () => {
        const s = globalThis.riftpipe.authState();
        return s.authorized && s.canRead && s.canWrite && !s.requested;
      }, null, 45000);
      await b.waitForSelector(".auth-status.editor", { timeout: TIMEOUT });
      await hasTitle(b, "owner-card", 30000);
      await addCard(b, "joiner-card");
      await hasTitle(a, "joiner-card", 30000);
    });

    console.log(`ask-to-edit ${mode}: ok`);
  } finally {
    await browser.close();
  }
}

await askToEdit({ mode: "restricted", joinerReload: false });
await askToEdit({ mode: "viewer", joinerReload: true });
