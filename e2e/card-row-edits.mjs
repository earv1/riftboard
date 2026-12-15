// Card row edits e2e (tk_f18c1d98): quick edits of one card that overlap — assign, reassign at once, tag —
// each read row.toml and then write it. Every round must end with all three edits in row.toml and the card's
// other fields (column, done, position) kept: none of the edits may write a row built from a stale or failed
// read, which would undo another edit or drop the card off the board.
import { launchBrowser, openBoard, waitForFile } from "./boards.mjs";
const PORT = process.env.PORT || "8193";
const ROUNDS = Number(process.env.ROUNDS || 12);
const base = `http://127.0.0.1:${PORT}/`;
const fail = (m) => { console.error("FAIL:", m); process.exitCode = 1; throw new Error(m); };
const browser = await launchBrowser({ headless: true });
try {
  const p = await (await browser.newContext()).newPage();
  p.on("dialog", (d) => { console.error("dialog:", d.message()); return d.accept(); });
  const column = (name) => p.locator(".column", { has: p.locator(".column-title", { hasText: name }) });
  const fsRead = (path) => p.evaluate((path) => window.riftpipe.readFile(path), path);

  await p.goto(base, { waitUntil: "load" });
  await openBoard(p);
  const add = column("Doing").locator(".add-card input");
  await add.fill("overlap me");
  await add.press("Enter");
  await p.waitForFunction(() => [...document.querySelectorAll(".card .title")].some((e) => e.textContent?.trim() === "overlap me"), null, { timeout: 8000 });
  let id = null;
  for (const t of await p.evaluate(() => window.riftpipe.listDir("tickets"))) {
    if ((await fsRead(`tickets/${t}/card.md`))?.startsWith("# overlap me")) id = t;
  }
  if (!id) fail("couldn't find “overlap me”'s ticket dir");
  const rowPath = `tickets/${id}/row.toml`;
  const row = await waitForFile(p, rowPath, (row) => row.includes('column = "Doing"'), "the new card's row.toml never held its column")
    .catch((e) => fail(e.message));
  /** The new card's column, done and position lines: no edit below may lose them. */
  const kept = ["column", "done", "position"].map((field) => row.split("\n").find((line) => line.startsWith(`${field} = `)) ?? fail(`a new card's row.toml has no ${field}: ${JSON.stringify(row)}`));

  await p.locator(".card .title-link", { hasText: "overlap me" }).click();
  await p.waitForSelector(".drawer .detail-title", { timeout: 8000 });
  const assignee = p.locator(".drawer .assignee-input");
  const tag = p.locator(".drawer .tag-input");
  for (let i = 1; i <= ROUNDS; i++) {
    // Three edits, each started without waiting for the one before it to land.
    await assignee.fill(`first-${i}`);
    await assignee.press("Enter");
    await assignee.fill(`second-${i}`);
    await assignee.press("Enter");
    await tag.fill(`round-${i}`);
    await tag.press("Enter");
    const want = [`assignee = "second-${i}"`, `tag-round-${i} = true`, ...kept];
    await waitForFile(p, rowPath, (row) => want.every((line) => row.includes(line)), `round ${i}: row.toml never held ${JSON.stringify(want)}`, { timeout: 15000 })
      .catch((e) => fail(e.message));
  }
  console.log(`✓ ${ROUNDS} rounds of overlapping edits (assign, reassign, tag): each landed, column, done and position kept`);

  const final = await fsRead(rowPath);
  for (let i = 1; i <= ROUNDS; i++) if (!final?.includes(`tag-round-${i} = true`)) fail(`round ${i}'s tag is gone: ${JSON.stringify(final)}`);
  await p.locator(".drawer-close").click();
  await p.waitForSelector(".drawer", { state: "detached", timeout: 8000 });
  if (!(await column("Doing").locator(".card .title", { hasText: "overlap me" }).count())) fail("the card left its column");
  console.log("✓ every round's tag is still there, and the card is still in Doing");
} finally {
  await browser.close();
}
