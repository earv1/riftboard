// Expiring invite links (riftpipe tk_8ee4d876). Owner A claims board Alpha. Share → Copy invite link and a card's
// Copy link give an invite link (`?b=<slug>[&card=<id>]#inv1.…`) that holds a random invite key, never the board's
// secret. Whoever opens it sees a safety code and waits; A sees "<name> wants access" with the same code and
// Approve / Deny. Approve sends the board, sealed to the requester's device, and its page opens the board (and the
// link's card). Covered: approve (B), deny, revoked, expired (a 2 s invite), a card link (D lands on the card; member
// B opens it directly), and the owner offline (the request keeps waiting). No surface ever holds the board's ticket,
// topic or secret: the clipboard, the address bar, history writes and the console; nor an invite (`#inv1.…`) outside
// the Share dialog and the clipboard: no history write or console line, the owner's or a requester's (riftpipe
// tk_09576585). A requester that has its own board alpha (H, G) gets an Add-board dialog after the approval that
// asks only for a label, never showing the board's link; cancelling it ends the request quietly (H); saving opens the
// board as alpha-2 (G), whose request showed A its name with the bidi controls replaced (riftpipe's canonical names).
// G's Share dialog closes when Back opens another board. A reader (E, once A opens the board to viewers) makes no
// invites: its Copy link is the name-only card link. A device that joins the claimed board, by approval (B, D) or by
// its ticket link (E), says Syncing… and never offers to claim it: not before A's auth log reaches it, not on a
// reload, not while switching to it (B). With nobody online (F) it keeps waiting, in the auth bar and in Share
// (riftpipe tk_1c659a4f).
// Run: node e2e/invite-link.mjs (needs the app on PORT, default 8193).
import { launchBrowser } from "./boards.mjs";
import {
  assertCleanCardLinkHistory,
  assertCleanCardLinkUrl,
  assertNoBoardLinkSecrets,
  cardLinkSecrets,
  inviteKeyOf,
  recordCardLinkConsole,
  recordCardLinkHistory,
  redactCardLinkError,
} from "./card-link-security.mjs";

const PORT = process.env.PORT || "8193";
const base = `http://127.0.0.1:${PORT}/`;
const TIMEOUT = 20000;
const ANSWER_TIMEOUT = 40000;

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
const INVITE_HASH = /^#inv1\.[0-9a-f]+\.[0-9a-f]{32}\.\d+$/;

const browser = await launchBrowser({ headless: true });
try {
  const secrets = [];
  /** The keys of the invites A made, which no history write or console line may hold. */
  const inviteKeys = [];
  const consoleChecks = [];
  /** A fresh profile (its own storage and device key), recording its history writes and console, whether a page
   *  of it ever showed a way to claim the board (`claimOffered`, read by `neverOfferedClaim`), and whether it said
   *  Syncing… (`syncingShown`, read by `saidSyncing`). */
  const profile = async () => {
    const ctx = await browser.newContext({ permissions: ["clipboard-read", "clipboard-write"] });
    await recordCardLinkHistory(ctx);
    consoleChecks.push(recordCardLinkConsole(ctx));
    await ctx.addInitScript(() => {
      globalThis.claimOffered = "";
      globalThis.syncingShown = false;
      new MutationObserver(() => {
        const claim = globalThis.claimOffered ? null : document.querySelector(".lock-btn, .passkey-claim-btn, .share-claim-btn");
        if (claim) globalThis.claimOffered = `${claim.className}: ${JSON.stringify(globalThis.riftpipe?.authState?.() ?? null)}`;
        if (document.querySelector(".auth-bar .auth-status.syncing")) globalThis.syncingShown = true;
      }).observe(document, { childList: true, subtree: true });
    });
    return ctx.newPage();
  };
  /** `page` joined claimed board Alpha: it holds A's auth log, and its page never offered to claim the board. */
  const neverOfferedClaim = async (page) => {
    await until(page, () => globalThis.riftpipe.authState().locked);
    const offered = await page.evaluate(() => globalThis.claimOffered);
    if (offered) throw new Error(`it offered to claim A's board (${offered})`);
  };
  /** `page`, which just joined the board, said Syncing… while it waited for the board's auth log. */
  const saidSyncing = async (page) => {
    if (!(await page.evaluate(() => globalThis.syncingShown))) throw new Error("it never said Syncing… while it waited for the board's auth log");
  };
  const a = await profile();
  const b = await profile();
  const c = await profile();
  const d = await profile();
  const e = await profile();
  const f = await profile();
  const g = await profile();
  const h = await profile();

  /** `page` opens invite `link`: its request panel shows a safety code, which it returns. */
  const asks = async (page, link) => {
    await page.goto(link, { waitUntil: "load" });
    await page.waitForSelector(".invite-ask .invite-ask-wait", { timeout: TIMEOUT });
    await until(page, () => /^[0-9a-f]{4} [0-9a-f]{4}$/.test(document.querySelector(".invite-ask .safety")?.textContent ?? ""));
    const code = await text(page.locator(".invite-ask .safety"));
    const url = new URL(page.url());
    if (url.hash !== "") throw new Error("the invite stayed in the requester's address bar");
    await assertCleanCardLinkUrl(page, secrets, inviteKeys);
    return code;
  };
  /** A's banner shows the request with safety code `code`; press `button` (Approve or Deny) on it. */
  const answer = async (code, button) => {
    const row = a.locator(".invite-request", { has: a.locator(".safety", { hasText: code }) });
    await row.waitFor({ timeout: ANSWER_TIMEOUT });
    await row.getByRole("button", { name: button }).click();
    await row.waitFor({ state: "detached", timeout: TIMEOUT });
  };
  /** A's Share dialog: wait for its invite link, activate it by copy, then close it. */
  const shareInvite = async () => {
    await a.locator(".share-btn").click();
    await until(a, () => document.querySelector(".share-link-input")?.value.includes("#inv1."));
    const link = await a.locator(".share-link-input").inputValue();
    const before = await a.evaluate(() => globalThis.riftpipe.boardInvites().length);
    await a.locator(".copy-link-btn").click();
    await until(a, (n) => globalThis.riftpipe.boardInvites().length === n + 1, before);
    await a.locator(".share-close").click();
    return link;
  };

  let invite = "", cardId = "", cardInvite = "";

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
    secrets.push(await cardLinkSecrets(a));
  });

  await step("2 A's Share dialog gives an invite link: board alpha, an invite key, no board secret; it lists the invite once copied; reopening gives a new link", async () => {
    invite = await shareInvite();
    inviteKeys.push(inviteKeyOf(invite));
    assertNoBoardLinkSecrets(invite, "the Share dialog's invite", secrets);
    const u = new URL(invite);
    if (u.searchParams.get("b") !== "alpha" || u.searchParams.has("fp") || !INVITE_HASH.test(u.hash)) throw new Error("the Share invite isn't ?b=alpha#inv1.…");
    await a.locator(".share-btn").click();
    const row = a.locator(".share-invites .share-invite");
    await row.first().waitFor({ timeout: TIMEOUT });
    if ((await row.count()) !== 1) throw new Error(`${await row.count()} live invites listed, expected 1`);
    const what = await text(row.locator(".share-invite-what"));
    if (what !== "Board") throw new Error(`the invite opens ${JSON.stringify(what)}`);
    const who = await text(row.locator(".share-invite-who"));
    if (who !== "You") throw new Error(`the invite's maker shows as ${JSON.stringify(who)}`);
    const left = await text(row.locator(".share-invite-left"));
    if (left !== "23 h left") throw new Error(`the invite has ${JSON.stringify(left)}`);
    await until(a, () => document.querySelector(".share-link-input")?.value.includes("#inv1."));
    const reopened = await a.locator(".share-link-input").inputValue();
    if (reopened === invite) throw new Error("reopening Share showed the same link");
    inviteKeys.push(inviteKeyOf(reopened));
    await a.locator(".share-close").click();
  });

  await step("3 fresh profile B opens it: the safety codes match, A approves, B lands on the board", async () => {
    const code = await asks(b, invite);
    if (await b.evaluate(() => globalThis.riftpipe.hostsOwnBoard())) throw new Error("asking minted a board secret");
    const named = await text(a.locator(".invite-request", { has: a.locator(".safety", { hasText: code }) }));
    if (!named?.includes("wants access")) throw new Error(`A's request row ${JSON.stringify(named)}`);
    await answer(code, "Approve");
    await b.waitForSelector(".auth-status.editor", { timeout: ANSWER_TIMEOUT });
    await b.locator(".card .title-link", { hasText: "c1" }).waitFor({ timeout: TIMEOUT });
    if (!(await text(b.locator(".invite-approved")))?.startsWith("Approved by")) throw new Error("no Approved by banner");
    if (await b.locator(".invite-ask").count()) throw new Error("the request panel stayed after the board opened");
    const url = new URL(b.url());
    if (url.searchParams.get("b") !== "alpha" || url.hash !== "") throw new Error("B's address bar isn't ?b=alpha with no hash");
    await assertCleanCardLinkUrl(b, secrets, inviteKeys);
    await neverOfferedClaim(b);
    await saidSyncing(b);
  });

  /** `page` starts its own board named Alpha (slug alpha), so A's alpha has to be listed under another label. */
  const ownAlpha = async (page) => {
    await page.goto(base, { waitUntil: "load" });
    await page.waitForSelector(".first-board input[name=board-name]", { timeout: TIMEOUT });
    await page.locator(".first-board input[name=board-name]").fill("Alpha");
    await page.locator(".first-board button[type=submit]").click();
    await page.waitForSelector(".add-card input", { timeout: TIMEOUT });
  };
  /** After A approved `page`, its Add-board dialog asks for a label (alpha-2) and shows no link: the board's
   *  ticket, which the approval carried, is nowhere on the page. */
  const labelOnlyDialog = async (page) => {
    await page.waitForSelector(".add-board-dialog", { timeout: ANSWER_TIMEOUT });
    await until(page, () => document.querySelector(".add-board-dialog input[name=board-slug]")?.value === "alpha-2");
    if (await page.locator(".add-board-dialog input[name=board-link]").count()) throw new Error("the Add-board dialog shows the approved board's link");
    if (!(await page.locator(".add-board-dialog .add-board-approved").isVisible())) throw new Error("the dialog doesn't say the owner approved");
    const shown = await page.evaluate(() =>
      [document.documentElement.outerHTML, ...[...document.querySelectorAll("input, textarea")].map((el) => el.value)].join("\n"));
    assertNoBoardLinkSecrets(shown, "the requester's page", secrets);
  };

  await step("3b H, with its own board alpha, is approved; the label-only dialog's Cancel ends the request with no error", async () => {
    await ownAlpha(h);
    const code = await asks(h, invite);
    await answer(code, "Approve");
    await labelOnlyDialog(h);
    await h.locator(".add-board-dialog .add-board-cancel").click();
    await h.waitForSelector(".add-board-dialog", { state: "detached", timeout: TIMEOUT });
    await h.waitForSelector(".invite-ask", { state: "detached", timeout: TIMEOUT });
    if (await h.locator(".start-error").count()) throw new Error(`cancelling showed ${JSON.stringify(await text(h.locator(".start-error")))}`);
    await assertCleanCardLinkUrl(h, secrets, inviteKeys);
  });

  await step("3c G, with its own alpha and a name with bidi controls: A sees them replaced; G saves alpha-2 and opens it", async () => {
    await ownAlpha(g);
    await g.evaluate(() => localStorage.setItem("kanban:request-name", "  G\u202e laptop\u2066  "));
    const code = await asks(g, invite);
    const row = a.locator(".invite-request", { has: a.locator(".safety", { hasText: code }) });
    await row.waitFor({ timeout: ANSWER_TIMEOUT });
    // riftpipe signs only a canonical name (trimmed, control and format characters as "?") and peers reject any other.
    const name = await row.locator(".invite-request-name").textContent();
    if (name !== "G? laptop?") throw new Error(`A's request row names ${JSON.stringify(name)}`);
    await answer(code, "Approve");
    await labelOnlyDialog(g);
    await g.locator(".add-board-dialog button[type=submit]").click();
    await g.waitForSelector(".auth-status.editor", { timeout: ANSWER_TIMEOUT });
    await g.locator(".card .title-link", { hasText: "c1" }).waitFor({ timeout: TIMEOUT });
    if (await g.locator(".invite-ask").count()) throw new Error("the request panel stayed after the board opened");
    if (new URL(g.url()).searchParams.get("b") !== "alpha-2") throw new Error("G's address bar isn't ?b=alpha-2");
    await assertCleanCardLinkUrl(g, secrets, inviteKeys);
  });

  await step("3d G's Share dialog on its own alpha closes when Back opens alpha-2", async () => {
    const fpAlpha2 = await g.evaluate(() => globalThis.riftpipe.boardFingerprint());
    await g.selectOption(".board-select", "b:alpha");
    await g.waitForURL(/[?&]b=alpha(&|$)/, { timeout: TIMEOUT });
    // G's own alpha is live (Share is the live board's): its fingerprint, and A's card c1 gone.
    await until(g, (fp) => { const now = globalThis.riftpipe.boardFingerprint(); return now !== null && now !== fp; }, fpAlpha2);
    await g.locator(".card .title-link", { hasText: "c1" }).waitFor({ state: "detached", timeout: TIMEOUT });
    await g.locator(".share-btn").click();
    await until(g, () => document.querySelector(".share-link-input")?.value.includes("#inv1."));
    await g.goBack({ waitUntil: "commit" });
    await g.waitForURL(/[?&]b=alpha-2(&|$)/, { timeout: TIMEOUT });
    await g.waitForSelector(".share-dialog", { state: "detached", timeout: TIMEOUT });
    await g.locator(".card .title-link", { hasText: "c1" }).waitFor({ timeout: TIMEOUT });
  });

  await step("4 deny: fresh profile C asks, A denies, C is told", async () => {
    const code = await asks(c, invite);
    await answer(code, "Deny");
    await c.waitForSelector(".invite-ask .invite-ask-ended", { timeout: ANSWER_TIMEOUT });
    const ended = await text(c.locator(".invite-ask-ended"));
    if (!ended?.endsWith("declined your request — ask the owner if that was a mistake")) throw new Error(`denied text ${JSON.stringify(ended)}`);
    if (await c.locator(".add-card").count()) throw new Error("a denied request opened a board");
    await c.getByRole("textbox", { name: "Paste the invite link" }).waitFor({ timeout: TIMEOUT });
  });

  await step("5 revoked: A revokes the invite in Share; C, opening it again, is told it was revoked", async () => {
    await a.locator(".share-btn").click();
    await a.locator(".share-invite .invite-revoke-btn").click();
    await a.waitForSelector(".share-invites", { state: "detached", timeout: TIMEOUT });
    await a.locator(".share-close").click();
    await c.goto(invite, { waitUntil: "load" });
    await c.waitForSelector(".invite-ask .invite-ask-ended", { timeout: ANSWER_TIMEOUT });
    const ended = await text(c.locator(".invite-ask-ended"));
    if (ended !== "This invite was revoked — ask the owner for a new one") throw new Error(`revoked text ${JSON.stringify(ended)}`);
  });

  await step("6 expired: a 2 s invite, opened once it has ended, says so", async () => {
    const fragment = await a.evaluate(() => globalThis.riftpipe.createInvite(2000));
    const short = `${base}?b=alpha#${fragment}`;
    await a.waitForTimeout(2500);
    await c.goto(short, { waitUntil: "load" });
    await c.waitForSelector(".invite-ask .invite-ask-ended", { timeout: TIMEOUT });
    const ended = await text(c.locator(".invite-ask-ended"));
    if (ended !== "This invite has expired — ask the owner for a new one") throw new Error(`expired text ${JSON.stringify(ended)}`);
  });

  await step("7 A's card Copy link is an invite to c1; fresh profile D asks, A approves, D's drawer opens c1", async () => {
    await a.locator(".card .title-link", { hasText: "c1" }).click();
    await until(a, () => document.querySelector(".drawer .detail-title")?.value === "c1");
    cardId = new URL(a.url()).searchParams.get("card") ?? "";
    await a.locator(".drawer .copy-card-link").click();
    await until(a, () => document.querySelector(".drawer .copy-card-link")?.textContent?.includes("Copied"));
    cardInvite = await a.evaluate(() => navigator.clipboard.readText());
    assertNoBoardLinkSecrets(cardInvite, "the clipboard", secrets);
    inviteKeys.push(inviteKeyOf(cardInvite));
    const u = new URL(cardInvite);
    if (u.searchParams.get("b") !== "alpha" || u.searchParams.get("card") !== cardId || u.searchParams.has("fp") || !INVITE_HASH.test(u.hash)) {
      throw new Error("the card's Copy link isn't ?b=alpha&card=<id>#inv1.…");
    }
    if (cardInvite.split("#")[1] === invite.split("#")[1]) throw new Error("the card link reused the revoked invite");
    await a.locator(".drawer-close").click();
    await a.locator(".share-btn").click();
    await a.locator(".share-invites .share-invite", { has: a.locator(".share-invite-what", { hasText: "Card \u201cc1\u201d" }) }).waitFor({ timeout: TIMEOUT });
    await a.locator(".share-close").click();
    const code = await asks(d, cardInvite);
    if (new URL(d.url()).searchParams.get("card") !== cardId) throw new Error("the card left D's address bar while asking");
    await answer(code, "Approve");
    await until(d, () => document.querySelector(".drawer .detail-title")?.value === "c1", null, ANSWER_TIMEOUT);
    if (new URL(d.url()).searchParams.get("card") !== cardId) throw new Error("D's address bar lost the card");
    await assertCleanCardLinkUrl(d, secrets, inviteKeys);
    await neverOfferedClaim(d);
    await saidSyncing(d);
  });

  await step("8 member B opens the same card link: the card opens directly, no request, and its reload never offers Claim", async () => {
    await b.goto(cardInvite, { waitUntil: "load" });
    await until(b, () => document.querySelector(".drawer .detail-title")?.value === "c1");
    if (await b.locator(".invite-ask").count()) throw new Error("a member asked through the invite");
    if (new URL(b.url()).hash !== "") throw new Error("the invite stayed in B's address bar");
    await assertCleanCardLinkUrl(b, secrets, inviteKeys);
    // B's wait ended in step 3; a reload shows the board only once its connect has read Alpha's auth state.
    await neverOfferedClaim(b);
  });

  await step("8b member B switches from an open board of its own to Alpha: Alpha never offers Claim while it connects", async () => {
    const alphaLink = await b.evaluate(() => globalThis.riftpipe.boardLink());
    await b.locator(".drawer-close").click();
    await b.locator(".new-board").click();
    await b.locator(".new-board-dialog input[name=board-name]").fill("Bravo");
    await b.locator(".new-board-dialog button[type=submit]").click();
    await b.waitForURL(/[?&]b=bravo/, { timeout: TIMEOUT });
    await b.locator(".auth-bar .lock-btn").waitFor({ timeout: TIMEOUT }); // B's own open board offers Claim
    // While Alpha is the board connecting (its link is the live one), nothing may offer Claim: the auth state is
    // still Bravo's, and a click would claim Bravo.
    await b.evaluate((link) => {
      globalThis.claimOnAlpha = "";
      const look = () => {
        const claim = document.querySelector(".lock-btn, .passkey-claim-btn, .share-claim-btn");
        if (claim && !globalThis.claimOnAlpha && globalThis.riftpipe.boardLink() === link) {
          globalThis.claimOnAlpha = `${claim.className}: ${JSON.stringify(globalThis.riftpipe.authState())}`;
        }
      };
      new MutationObserver(look).observe(document, { childList: true, subtree: true });
      const frame = () => { look(); requestAnimationFrame(frame); };
      frame();
    }, alphaLink);
    await b.selectOption(".board-select", "b:alpha");
    await b.waitForURL(/[?&]b=alpha/, { timeout: TIMEOUT });
    await b.waitForSelector(".auth-status.editor", { timeout: TIMEOUT });
    const offered = await b.evaluate(() => globalThis.claimOnAlpha);
    if (offered) throw new Error(`switching to Alpha offered to claim it (${offered})`);
  });

  let ticket = "";
  await step("9 ticket join: fresh profile E opens A's ticket link; it says Syncing…, never offers to claim, and can ask to edit", async () => {
    ticket = await a.evaluate(() => globalThis.riftpipe.ticketLink());
    await e.goto(ticket, { waitUntil: "load" });
    await e.waitForSelector(".auth-status.no-access", { timeout: ANSWER_TIMEOUT });
    await e.locator(".auth-bar .ask-btn").waitFor({ timeout: TIMEOUT });
    await neverOfferedClaim(e);
    await saidSyncing(e);
  });

  await step("9b A opens the board to viewers; reader E's card Copy link is the name-only card link (b=, A's fingerprint, card=)", async () => {
    await a.locator(".share-btn").click();
    await a.locator(".access-select").selectOption("viewer");
    await until(a, () => globalThis.riftpipe.authState().access === "viewer");
    await a.locator(".share-close").click();
    await e.locator(".card .title-link", { hasText: "c1" }).waitFor({ timeout: ANSWER_TIMEOUT });
    if (!(await e.evaluate(() => { const s = globalThis.riftpipe.authState(); return s.locked && !s.canWrite; }))) throw new Error("E isn't a reader");
    await e.locator(".card .title-link", { hasText: "c1" }).click();
    await until(e, () => document.querySelector(".drawer .detail-title")?.value === "c1");
    await e.locator(".drawer .copy-card-link").click();
    await until(e, () => document.querySelector(".drawer .copy-card-link")?.textContent?.includes("Copied"));
    const link = await e.evaluate(() => navigator.clipboard.readText());
    assertNoBoardLinkSecrets(link, "the clipboard", secrets);
    const fp = await a.evaluate(() => globalThis.riftpipe.boardFingerprint());
    if (link !== `${base}?b=alpha&fp=${fp}&card=${cardId}`) throw new Error("the reader's Copy link isn't ?b=alpha&fp=<A's fingerprint>&card=<c1>");
    await e.locator(".drawer-close").click();
  });

  await step("10 owner offline: with A closed, C's request through a live invite keeps waiting", async () => {
    // The owner's history holds no invite either (Share, Copy link, answering). Then close every page with the
    // board, so no device that could answer has it open.
    await assertCleanCardLinkHistory(a, secrets, inviteKeys);
    for (const page of [a, b, d, e, g]) await page.close();
    await asks(c, cardInvite);
    await c.waitForTimeout(3000);
    const wait = await text(c.locator(".invite-ask-wait"));
    if (wait !== "Waiting for the owner… the owner needs to have the board open to approve you.") throw new Error(`waiting text ${JSON.stringify(wait)}`);
    if ((await c.evaluate(() => globalThis.riftpipe.inviteState().state)) !== "waiting") throw new Error("the request stopped waiting");
    await assertCleanCardLinkHistory(c, secrets, inviteKeys);
  });

  await step("11 nobody online: fresh profile F opens A's ticket link; it keeps saying Syncing…, waiting for the host or another member, and neither the auth bar nor Share offers Claim", async () => {
    await f.goto(ticket, { waitUntil: "load" });
    await f.waitForSelector(".auth-bar .auth-status.syncing", { timeout: TIMEOUT });
    await f.locator(".share-btn").click();
    await f.waitForSelector(".share-dialog .share-syncing", { timeout: TIMEOUT });
    await f.waitForTimeout(3000);
    const hint = await text(f.locator(".auth-bar .syncing-hint"));
    if (hint !== "waiting for the board's host or another member to come online") throw new Error(`Syncing… hint ${JSON.stringify(hint)}`);
    if (!(await f.locator(".share-dialog .share-syncing").count())) throw new Error("Share stopped saying Syncing…");
    const offered = await f.evaluate(() => globalThis.claimOffered);
    if (offered) throw new Error(`it offered to claim A's board (${offered})`);
    await f.locator(".share-close").click();
  });

  for (const check of consoleChecks) check(secrets, inviteKeys);
  console.log("invite-link: ok");
} finally {
  await browser.close();
}
