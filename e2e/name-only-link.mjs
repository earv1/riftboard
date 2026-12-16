// A name-only board link on a device without the board (tk_2d5fb4a1). The address bar of an owned board names it
// by slug (`?b=<slug>`) and holds no secret (tk_91ba9229), so people who copy it to share the board send a link
// that only opens on devices that already have the board. Owner A claims a board (Restricted); A's Share dialog
// offers "Copy invite link" and says the address bar link is for A's own devices. Fresh profile B opens A's
// address-bar link: the notice explains it, names the button, and holds a box to paste the invite into. B pastes
// the invite (an expiring one, tk_8ee4d876) there and asks; A approves, and B opens the board as a member, with no
// secret in its address bar. The pasted invite never reaches a history write or the console, A's or B's (riftpipe
// tk_09576585): the paste opens it from memory, not through the URL.
// Run: node e2e/name-only-link.mjs (needs the app on PORT, default 8192).
import { launchBrowser } from "./boards.mjs";
import { assertCleanCardLinkUrl, cardLinkSecrets, inviteKeyOf, recordCardLinkConsole, recordCardLinkHistory, redactCardLinkError } from "./card-link-security.mjs";

const PORT = process.env.PORT || "8192";
const base = `http://127.0.0.1:${PORT}/`;
const TIMEOUT = 20000;

const step = async (name, fn) => {
  try {
    await fn();
    console.log(`ok ${name}`);
  } catch (err) {
    console.error(`FAIL ${name}: ${redactCardLinkError(err)}`);
    process.exitCode = 1;
    throw err;
  }
};
const until = (page, fn, arg, timeout = TIMEOUT) => page.waitForFunction(fn, arg, { timeout, polling: 250 });
const text = async (locator) => (await locator.textContent())?.replace(/\s+/g, " ").trim();

const browser = await launchBrowser({ headless: true });
try {
  const consoleChecks = [];
  /** A fresh profile, recording its history writes and console (card-link-security.mjs). */
  const profile = async () => {
    const ctx = await browser.newContext();
    await recordCardLinkHistory(ctx);
    consoleChecks.push(recordCardLinkConsole(ctx));
    return ctx.newPage();
  };
  const a = await profile();
  const b = await profile();
  const secrets = [];
  // A publishes the invite's channel record a few seconds after making it; B asks only after that (invite-link.mjs).
  let channelRecords = 0;
  a.on("console", (m) => { if (m.text().includes("published invite channel record")) channelRecords++; });
  let addressBar = "", invite = "";

  await step("1 owner A starts and claims board Alpha; the address bar names it, without the secret", async () => {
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
    const url = new URL(a.url());
    if (url.searchParams.get("b") !== "alpha" || url.hash !== "") throw new Error("owner address bar isn't ?b=alpha with no hash");
    addressBar = url.href;
  });

  await step("2 A's Share dialog: Copy invite link (an expiring invite), and the address bar link is only for A's own devices", async () => {
    // The invite must carry A's relay address (`riftpipe:host-ticket`; card-links.mjs step 1).
    await until(a, () => parseInt(globalThis.riftpipe?.boardLink?.()?.slice(128, 130) ?? "0", 16) > 0, null, 40000);
    await a.locator(".share-btn").click();
    if ((await text(a.locator(".share-dialog .copy-link-btn"))) !== "Copy invite link") throw new Error("the Share dialog's button isn't Copy invite link");
    const hint = await text(a.locator(".share-dialog .share-invite-hint"));
    if (hint !== "Invite links work for 24 hours and need your approval when used. The link in the address bar opens the board only on your own devices.") {
      throw new Error(`share hint ${JSON.stringify(hint)}`);
    }
    await until(a, () => document.querySelector(".share-link-input")?.value.includes("#inv1."));
    invite = await a.locator(".share-link-input").inputValue();
    for (const end = Date.now() + TIMEOUT; channelRecords === 0; await a.waitForTimeout(250)) {
      if (Date.now() > end) throw new Error("A never published the invite's channel record");
    }
    if (new URL(invite).searchParams.get("b") !== "alpha") throw new Error("the invite doesn't name board alpha");
    if (invite.includes(await a.evaluate(() => globalThis.riftpipe.boardLink()))) throw new Error("the invite carries the board's ticket");
    secrets.push(await cardLinkSecrets(a));
    await a.locator(".share-close").click();
  });

  await step("3 fresh profile B opens A's address-bar link: the notice explains it and holds the paste box", async () => {
    await b.goto(addressBar, { waitUntil: "load" });
    await b.waitForSelector(".missing-board", { timeout: TIMEOUT });
    const msg = await text(b.locator(".missing-board span"));
    const want = "You don't have board alpha on this device. This link only names the board, so it opens only on devices that already have it. Ask the owner for the invite link (Share → Copy invite link) and paste it here:";
    if (msg !== want) throw new Error(`missing-board message ${JSON.stringify(msg)}`);
    await b.locator(".missing-board .open-board-link input").waitFor({ timeout: TIMEOUT });
    const box = b.getByRole("textbox", { name: "Paste the invite link" });
    if ((await box.count()) !== 1) throw new Error("no Paste the invite link box");
    // The first-board page doesn't repeat the box; its New-board form stays.
    await b.waitForSelector(".first-board input[name=board-name]", { timeout: TIMEOUT });
    if (await b.locator(".first-board .open-board-link").count()) throw new Error("the first-board page repeats the paste box");
    if (await b.evaluate(() => globalThis.riftpipe.hostsOwnBoard())) throw new Error("a board secret was minted");
  });

  await step("4 B pastes the invite into the notice and asks; A approves; B opens the board, with no secret in the address bar", async () => {
    await b.getByRole("textbox", { name: "Paste the invite link" }).fill(invite);
    await b.locator(".missing-board .open-board-link-btn").click();
    await b.waitForSelector(".invite-ask .invite-ask-wait", { timeout: TIMEOUT });
    if (await b.locator(".missing-board").count()) throw new Error("the notice stayed after the invite was pasted");
    await a.waitForSelector(".invite-requests .invite-approve-btn", { timeout: 40000 });
    await a.locator(".invite-requests .invite-approve-btn").click();
    await b.waitForSelector(".auth-status.editor", { timeout: 40000 });
    await b.waitForSelector(".invite-approved", { timeout: TIMEOUT });
    if (await b.locator(".invite-ask").count()) throw new Error("the request panel stayed after the board opened");
    const url = new URL(b.url());
    if (url.searchParams.get("b") !== "alpha" || url.hash !== "") throw new Error("joiner address bar isn't ?b=alpha with no hash");
  });

  await step("5 the pasted invite never reached a history write or the console, A's or B's", async () => {
    const keys = [inviteKeyOf(invite)];
    await assertCleanCardLinkUrl(b, secrets, keys);
    await assertCleanCardLinkUrl(a, secrets, keys);
    for (const check of consoleChecks) check(secrets, keys);
  });

  console.log("name-only-link: ok");
} finally {
  await browser.close();
}
