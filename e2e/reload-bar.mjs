// Reload bar e2e (tk_6edfabca):
// 1. Built dist/version.json matches the running bundle -> no reload bar on load.
// 2. When served version.json changes to a new buildId and the tab regains focus,
//    the reload bar appears without auto-reloading (preserving an in-progress card edit).
// 3. Clicking Reload reloads the page and clears the bar once version.json matches.
// 4. Protocol mismatch with a newer peer (theirs > ours) shows the reload bar (no version-warning);
//    with an older peer (theirs < ours) shows version-warning instead of the reload bar.
import assert from "node:assert/strict";
import { launchBrowser, openBoard } from "./boards.mjs";

const PORT = process.env.PORT || "8390";
const base = `http://127.0.0.1:${PORT}/`;
const TIMEOUT = 20_000;

const browser = await launchBrowser({ headless: true });
try {
  const ctx = await browser.newContext();
  const page = await ctx.newPage();

  // 1. Verify dist/version.json is served and matches the bundle (no reload bar shown).
  const res = await page.request.get(`${base}version.json`);
  assert.equal(res.status(), 200, "version.json should be served");
  const manifest = await res.json();
  assert.equal(typeof manifest.buildId, "string", "version.json has buildId");
  assert.ok(manifest.buildId.length > 0, "version.json buildId is non-empty");

  await page.goto(base, { waitUntil: "load" });
  await openBoard(page);
  assert.equal(await page.locator(".reload-bar").count(), 0, "no reload bar when buildId matches");

  // Add a card and open its drawer so we can verify no auto-reload happens mid-edit.
  const addInput = page.locator(".column", { has: page.locator(".column-title", { hasText: "Todo" }) }).locator(".add-card input");
  await addInput.fill("Draft card");
  await addInput.press("Enter");
  await page.locator(".card .title-link", { hasText: "Draft card" }).click();
  const titleInput = page.locator(".drawer .detail-title");
  await titleInput.waitFor({ timeout: TIMEOUT });
  await titleInput.fill("Draft card (unsaved edit)");

  // Mark this page instance so we can detect any unwanted auto-reload.
  await page.evaluate(() => {
    globalThis.__reloadSentinel = 1;
  });

  // 2. Serve a newer version.json and trigger a focus check.
  let versionFetchCount = 0;
  await ctx.route("**/version.json", (route) => {
    versionFetchCount++;
    return route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify({ buildId: `${manifest.buildId}-next`, commit: "next" }),
    });
  });

  await page.evaluate(() => window.dispatchEvent(new Event("focus")));
  const reloadBar = page.locator(".reload-bar");
  await reloadBar.waitFor({ timeout: TIMEOUT });
  assert.ok(versionFetchCount >= 1, "focus triggered version.json fetch");
  const barText = (await reloadBar.textContent()) ?? "";
  assert.ok(barText.includes("New version"), `expected reload bar copy, got: ${barText}`);

  // Confirm no auto-reload happened and the in-progress edit is untouched.
  await page.waitForTimeout(400);
  assert.equal(await page.evaluate(() => globalThis.__reloadSentinel), 1, "must not auto-reload");
  assert.equal(await titleInput.inputValue(), "Draft card (unsaved edit)", "unsaved edit preserved");

  // 3. Close the card modal (finish editing), restore matching version.json, and click Reload.
  await page.keyboard.press("Escape");
  await page.waitForSelector(".drawer", { state: "detached", timeout: TIMEOUT });
  await ctx.unroute("**/version.json");
  await Promise.all([
    page.waitForNavigation({ waitUntil: "load", timeout: TIMEOUT }),
    page.locator(".reload-bar-btn").click(),
  ]);
  await page.waitForSelector(".topbar", { timeout: TIMEOUT });
  assert.equal(await page.evaluate(() => globalThis.__reloadSentinel), undefined, "page actually reloaded");
  assert.equal(await reloadBar.count(), 0, "reload bar cleared after reloading to matching version");

  // 4. Newer peer protocol mismatch shows the reload bar (not version-warning).
  await page.evaluate(() => {
    window.dispatchEvent(
      new CustomEvent("riftpipe:protocol-mismatch", {
        detail: JSON.stringify({ theirs: 99, ours: 1 }),
      }),
    );
  });
  await reloadBar.waitFor({ timeout: TIMEOUT });
  assert.equal(await page.locator(".version-warning").count(), 0, "newer peer uses reload bar, not version-warning");
  const peerNewerText = (await reloadBar.textContent()) ?? "";
  assert.ok(peerNewerText.includes("newer"), `expected newer-peer copy, got: ${peerNewerText}`);

  // Older peer protocol mismatch shows version-warning (not reload bar).
  await page.evaluate(() => {
    window.dispatchEvent(
      new CustomEvent("riftpipe:protocol-mismatch", {
        detail: JSON.stringify({ theirs: 1, ours: 99 }),
      }),
    );
  });
  const versionWarning = page.locator(".version-warning");
  await versionWarning.waitFor({ timeout: TIMEOUT });
  assert.equal(await reloadBar.count(), 0, "older peer does not show reload bar");
  const peerOlderText = (await versionWarning.textContent()) ?? "";
  assert.ok(peerOlderText.includes("older"), `expected older-peer copy, got: ${peerOlderText}`);

  console.log("reload-bar: ok");
} finally {
  await browser.close();
}
