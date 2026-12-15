// A name-only board link on a device without the board (tk_2d5fb4a1). The address bar of an owned board names it
// by slug (`?b=<slug>`) and holds no secret (tk_91ba9229), so people who copy it to share the board send a link
// that only opens on devices that already have the board. Owner A claims a board (Restricted); A's Share dialog
// offers "Copy invite link" and says the address bar link is for A's own devices. Fresh profile B opens A's
// address-bar link: the notice explains it, names the button, and holds a box to paste the invite into. B pastes
// the invite there and reaches "Ask to edit", with no secret in its address bar.
// Run: node e2e/name-only-link.mjs (needs the app on PORT, default 8192).
import { launchBrowser } from "./boards.mjs";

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
const until = (page, fn, arg, timeout = TIMEOUT) => page.waitForFunction(fn, arg, { timeout, polling: 250 });
const text = async (locator) => (await locator.textContent())?.replace(/\s+/g, " ").trim();

const browser = await launchBrowser({ headless: true });
try {
  const a = await (await browser.newContext()).newPage();
  const b = await (await browser.newContext()).newPage();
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
    if (url.searchParams.get("b") !== "alpha" || url.hash !== "") throw new Error(`owner address bar ${a.url()}`);
    addressBar = url.href;
  });

  await step("2 A's Share dialog: Copy invite link, and the address bar link is only for A's own devices", async () => {
    // The invite must carry A's relay address (`riftpipe:host-ticket`; card-links.mjs step 1).
    await until(a, () => parseInt(globalThis.riftpipe?.boardLink?.()?.slice(128, 130) ?? "0", 16) > 0, null, 40000);
    await a.locator(".share-btn").click();
    if ((await text(a.locator(".share-dialog .copy-link-btn"))) !== "Copy invite link") throw new Error("the Share dialog's button isn't Copy invite link");
    const hint = await text(a.locator(".share-dialog .share-invite-hint"));
    if (hint !== "Send this invite link to share the board. The link in the address bar opens it only on your own devices.") {
      throw new Error(`share hint ${JSON.stringify(hint)}`);
    }
    invite = await a.locator(".share-link-input").inputValue();
    if (invite !== (await a.evaluate(() => globalThis.riftpipe.shareLink()))) throw new Error("the Share dialog shows another link");
    if (!new URL(invite).hash) throw new Error(`the invite holds no board link: ${invite}`);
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

  await step("4 B pastes the invite into the notice and reaches Ask to edit, with no secret in the address bar", async () => {
    await b.getByRole("textbox", { name: "Paste the invite link" }).fill(invite);
    await b.locator(".missing-board .open-board-link-btn").click();
    await b.waitForSelector(".auth-status.no-access", { timeout: 40000 });
    const asks = await b.locator(".auth-bar button", { hasText: /^Ask/ }).allInnerTexts();
    if (JSON.stringify(asks.map((t) => t.trim())) !== JSON.stringify(["Ask to edit"])) throw new Error(`ask buttons ${JSON.stringify(asks)}`);
    if (await b.locator(".missing-board").count()) throw new Error("the notice stayed after the board opened");
    const url = new URL(b.url());
    if (url.searchParams.get("b") !== "alpha" || url.hash !== "") throw new Error(`joiner address bar ${b.url()}`);
  });

  console.log("name-only-link: ok");
} finally {
  await browser.close();
}
