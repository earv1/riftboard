// Invite links activate on copy (riftpipe tk_828c437d). Opening Share always gives owner A a fresh,
// unrecorded draft; nothing is written to the board until it's copied — the Copy button, or Ctrl/Cmd+C on the
// link field. Copying activates the draft: `boardInvites()` gets a new entry, idempotently (a second copy of the
// same draft doesn't add another). A card's Copy link works the same way, for its own entry. Revoking one entry
// leaves the others; a revoked link tells whoever opens it so. A draft that's never copied never shows up as a
// request: the requester waits alone, and the owner never sees it.
// Run: node e2e/invite-activate.mjs (needs the app on PORT, default 8195).
// BASE=<url> points at an already-served build instead (e.g. a staging deploy), the way shot-unknown-column.mjs
// does. Nothing here is hermetic-only.
import { launchBrowser } from "./boards.mjs";

const PORT = process.env.PORT || "8195";
const base = process.env.BASE || `http://127.0.0.1:${PORT}/`;
const TIMEOUT = 20000;
const ANSWER_TIMEOUT = 40000;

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
const text = async (locator) => (await locator.textContent())?.replace(/\s+/g, " ").trim();

const browser = await launchBrowser({ headless: true });
try {
  const profile = () => browser.newContext({ permissions: ["clipboard-read", "clipboard-write"] }).then((ctx) => ctx.newPage());
  const ownerCtx = await browser.newContext({ permissions: ["clipboard-read", "clipboard-write"] });
  // A join-only deploy (src/siteConfig.ts) has no "claim a new board" form; A's browser skips its config.json, the
  // way any browser serving its own copy of the bundle would (siteConfig.ts: "UX, not a security boundary"), so a
  // live check against one (BASE=<join-only deploy>) can still claim a fresh board.
  await ownerCtx.route("**/config.json", (route) => route.fulfill({ status: 404, body: "" }));
  const a = await ownerCtx.newPage();
  const b = await profile();
  const c = await profile();
  const d = await profile();

  /** `page` opens invite `link`: its request panel shows a safety code, which it returns. */
  const asks = async (page, link) => {
    await page.goto(link, { waitUntil: "load" });
    await page.waitForSelector(".invite-ask .invite-ask-wait", { timeout: TIMEOUT });
    await until(page, () => /^[0-9a-f]{4} [0-9a-f]{4}$/.test(document.querySelector(".invite-ask .safety")?.textContent ?? ""));
    return text(page.locator(".invite-ask .safety"));
  };
  /** A's banner shows the request with safety code `code`; press `button` (Approve or Deny) on it. */
  const answer = async (code, button) => {
    const row = a.locator(".invite-request", { has: a.locator(".safety", { hasText: code }) });
    await row.waitFor({ timeout: ANSWER_TIMEOUT });
    await row.getByRole("button", { name: button }).click();
    await row.waitFor({ state: "detached", timeout: TIMEOUT });
  };

  let link1 = "", link2 = "", link3 = "", unused = "", id1 = "", cardId = "";

  await step("1 owner A starts and claims board Alpha, with card c1", async () => {
    await a.goto(base, { waitUntil: "load" });
    await a.waitForSelector(".first-board input[name=board-name]", { timeout: TIMEOUT });
    await a.locator(".first-board input[name=board-name]").fill("Alpha");
    await a.locator(".first-board button[type=submit]").click();
    await a.waitForSelector(".add-card input", { timeout: TIMEOUT });
    const add = a.locator(".add-card input").first();
    await add.fill("c1");
    await add.press("Enter");
    await a.locator(".card .title-link", { hasText: "c1" }).waitFor({ timeout: TIMEOUT });
    await a.locator(".lock-btn").click();
    await until(a, () => {
      const s = globalThis.riftpipe.authState();
      return s.isAuthor && s.epoch >= 1 && s.access === "restricted";
    });
    // The approval sends the board's link, which must carry A's relay address (`riftpipe:host-ticket`).
    await until(a, () => parseInt(globalThis.riftpipe?.boardLink?.()?.slice(128, 130) ?? "0", 16) > 0, null, 40000);
  });

  await step("2 opening Share gives a fresh, unrecorded draft every time", async () => {
    await a.locator(".share-btn").click();
    await until(a, () => document.querySelector(".share-link-input")?.value.includes("#inv1."));
    link1 = await a.locator(".share-link-input").inputValue();
    if ((await a.evaluate(() => globalThis.riftpipe.boardInvites().length)) !== 0) throw new Error("an unopened draft was recorded");
    if (await a.locator(".share-invites").count()) throw new Error("an unopened draft is listed");
    await a.locator(".share-close").click();
    await a.locator(".share-btn").click();
    await until(a, () => document.querySelector(".share-link-input")?.value.includes("#inv1."));
    unused = await a.locator(".share-link-input").inputValue();
    if (unused === link1) throw new Error("reopening Share showed the same draft");
    if ((await a.evaluate(() => globalThis.riftpipe.boardInvites().length)) !== 0) throw new Error("the reopened draft was recorded");
    await a.locator(".share-close").click();
  });

  await step("3 clicking Copy activates the draft (Board, You); a second click doesn't add another entry", async () => {
    await a.locator(".share-btn").click();
    await until(a, () => document.querySelector(".share-link-input")?.value.includes("#inv1."));
    link1 = await a.locator(".share-link-input").inputValue();
    await a.locator(".copy-link-btn").click();
    await until(a, () => document.querySelector(".copy-link-btn")?.textContent?.includes("Copied"));
    const clip = await a.evaluate(() => navigator.clipboard.readText());
    if (clip !== link1) throw new Error("the clipboard doesn't hold the Share link");
    let invites = await a.evaluate(() => globalThis.riftpipe.boardInvites());
    if (invites.length !== 1) throw new Error(`boardInvites() has ${invites.length} entries, expected 1`);
    if (invites[0].target !== null) throw new Error(`the Board invite's target is ${JSON.stringify(invites[0].target)}`);
    if (invites[0].title !== "Alpha") throw new Error(`the Board invite's title is ${JSON.stringify(invites[0].title)}`);
    id1 = invites[0].id;
    const row = a.locator(".share-invites .share-invite");
    if ((await text(row.locator(".share-invite-what"))) !== "Board") throw new Error("the row doesn't say Board");
    if ((await text(row.locator(".share-invite-who"))) !== "You") throw new Error("the row doesn't say You");
    await a.locator(".copy-link-btn").click();
    await until(a, () => document.querySelector(".copy-link-btn")?.textContent?.includes("Copied"));
    invites = await a.evaluate(() => globalThis.riftpipe.boardInvites());
    if (invites.length !== 1) throw new Error(`a second copy of the same draft made ${invites.length} entries, expected 1`);
    await a.locator(".share-close").click();
  });

  await step("4 Ctrl/Cmd+C on the link field activates a new draft too", async () => {
    await a.locator(".share-btn").click();
    await until(a, () => document.querySelector(".share-link-input")?.value.includes("#inv1."));
    link2 = await a.locator(".share-link-input").inputValue();
    if (link2 === link1) throw new Error("reopening Share showed the same link");
    const input = a.locator(".share-link-input");
    await input.focus();
    await input.selectText();
    try {
      await input.press("ControlOrMeta+C");
      await until(a, () => globalThis.riftpipe.boardInvites().length === 2, null, 5000);
    } catch {
      // Headless Chromium doesn't always fire `copy` from a key press on this field; execCommand fires the same
      // `copy` event the Copy button and the real shortcut both rely on.
      await a.evaluate(() => {
        const i = document.querySelector(".share-link-input");
        i.focus();
        i.select();
        document.execCommand("copy");
      });
      await until(a, () => globalThis.riftpipe.boardInvites().length === 2);
    }
    const clip = await a.evaluate(() => navigator.clipboard.readText());
    if (clip !== link2) throw new Error("the clipboard doesn't hold the new link after Ctrl/Cmd+C");
    const invites = await a.evaluate(() => globalThis.riftpipe.boardInvites());
    if (invites.length !== 2) throw new Error(`boardInvites() has ${invites.length} entries, expected 2`);
    await a.locator(".share-close").click();
  });

  await step("5 a card's Copy link activates its own Card entry", async () => {
    await a.locator(".card .title-link", { hasText: "c1" }).click();
    await until(a, () => document.querySelector(".drawer .detail-title")?.value === "c1");
    cardId = new URL(a.url()).searchParams.get("card") ?? "";
    await a.locator(".drawer .copy-card-link").click();
    await until(a, () => document.querySelector(".drawer .copy-card-link")?.textContent?.includes("Copied"));
    link3 = await a.evaluate(() => navigator.clipboard.readText());
    if (link3 === link1 || link3 === link2) throw new Error("the card link reused a Board invite");
    if (new URL(link3).searchParams.get("card") !== cardId) throw new Error("the card link doesn't carry card=<id>");
    const invites = await a.evaluate(() => globalThis.riftpipe.boardInvites());
    if (invites.length !== 3) throw new Error(`boardInvites() has ${invites.length} entries, expected 3`);
    const cardEntry = invites.find((inv) => inv.target === cardId);
    if (!cardEntry || cardEntry.title !== "c1") throw new Error(`no card entry for ${cardId}: ${JSON.stringify(invites)}`);
    await a.locator(".drawer-close").click();
    await a.locator(".share-btn").click();
    const row = a.locator(".share-invites .share-invite", { has: a.locator(".share-invite-what", { hasText: "Card \u201cc1\u201d" }) });
    await row.waitFor({ timeout: TIMEOUT });
    await a.locator(".share-close").click();
  });

  await step("6 revoking link1 removes only that entry", async () => {
    await a.locator(".share-btn").click();
    await a.locator(".share-invite", { has: a.locator(".share-invite-what", { hasText: "Board" }) }).last().locator(".invite-revoke-btn").click();
    await until(a, (id) => !globalThis.riftpipe.boardInvites().some((inv) => inv.id === id), id1);
    const invites = await a.evaluate(() => globalThis.riftpipe.boardInvites());
    if (invites.length !== 2) throw new Error(`boardInvites() has ${invites.length} entries after revoke, expected 2`);
    await a.locator(".share-close").click();
  });

  await step("7 fresh profile B opens the revoked link1: it's told so", async () => {
    await b.goto(link1, { waitUntil: "load" });
    await b.waitForSelector(".invite-ask .invite-ask-ended", { timeout: TIMEOUT });
    const ended = await text(b.locator(".invite-ask-ended"));
    if (ended !== "This invite was revoked — ask the owner for a new one") throw new Error(`revoked text ${JSON.stringify(ended)}`);
  });

  await step("8 fresh profile C opens link2: A approves, C lands on board Alpha", async () => {
    const code = await asks(c, link2);
    await answer(code, "Approve");
    await c.waitForSelector(".auth-status.editor", { timeout: ANSWER_TIMEOUT });
  });

  await step("9 fresh profile D opens the never-copied draft: it waits alone, A never sees a request", async () => {
    await d.goto(unused, { waitUntil: "load" });
    await d.waitForSelector(".invite-ask .invite-ask-wait", { timeout: TIMEOUT });
    await d.waitForTimeout(15000);
    if (await a.locator(".invite-request").count()) throw new Error("A saw a request for a never-activated draft");
    const state = await d.evaluate(() => globalThis.riftpipe.inviteState());
    if (state.peers !== 0) throw new Error(`D's invite has ${state.peers} peers`);
    await d.close();
  });

  console.log("invite-activate: ok");
} finally {
  await browser.close();
}
