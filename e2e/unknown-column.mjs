// Unknown column e2e (tk_bb6ef530; boardFormat.ts rowProblem): a healthy board has no Unknown column. A card
// whose row.toml lost its column (tk_f18c1d98's partial row), names a column the board lacks, is gone, or
// doesn't read shows in an Unknown column, first, saying why, and nothing rewrites its row by itself. One with no
// row.toml waits ROW_MISSING_GRACE_MS (rowGrace.ts, tk_74f166da) first, as a peer's new card does until its row
// lands, except on a board's first paint with no peer connected.
// "Restore to <column>" puts one back where the Activity log last had it (with the assignee the row lost);
// dragging one to a column writes a whole row; once none is left, the Unknown column goes.
import { addColumn, launchBrowser, openBoard, waitForFile } from "./boards.mjs";
const PORT = process.env.PORT || "8194";
const TIMEOUT = 20000;
const base = `http://127.0.0.1:${PORT}/`;
const fail = (m) => { console.error("FAIL:", m); process.exitCode = 1; throw new Error(m); };
const browser = await launchBrowser({ headless: true });
try {
  const p = await (await browser.newContext()).newPage();
  const column = (name) => p.locator(`section.column[data-column="${name}"]`);
  const unknown = p.locator("section.unknown-column");
  const inUnknown = (title) => unknown.locator(".card", { hasText: title });
  const colNames = () => p.$$eval("main.columns .column-title", (els) => els.map((e) => e.textContent?.trim()));
  const rowPath = (id) => `tickets/${id}/row.toml`;
  const readRow = (id) => p.evaluate((path) => window.riftpipe.readFile(path), rowPath(id));
  const addIn = async (col, title) => {
    const input = column(col).locator(".add-card input[type=text]");
    await input.fill(title);
    await input.press("Enter");
    await column(col).locator(".card", { hasText: title }).waitFor({ timeout: TIMEOUT });
  };
  /** A whole row: column, done and position (other fields may come with it). */
  const wholeRow = (col, done) => (row) =>
    row.includes(`column = "${col}"\n`) && row.includes(`done = ${done}\n`) && /(^|\n)position = \d+\n/.test(row);

  await p.goto(base, { waitUntil: "load" });
  await openBoard(p);
  await addIn("Todo", "Healthy card");
  await addIn("Doing", "Wiped row");
  await addIn("Doing", "Bogus column");
  await addIn("Todo", "Row deleted");
  await addIn("Todo", "Garbled row");
  if ((await unknown.count()) !== 0) fail("a healthy board shows an Unknown column");
  if (JSON.stringify(await colNames()) !== JSON.stringify(["Todo", "Doing", "Done"])) fail(`healthy columns = ${JSON.stringify(await colNames())}`);
  console.log("✓ a healthy board has no Unknown column");

  // A peer's new card whose card.md lands before its row.toml: off the board for the grace, then in Unknown.
  const GRACE_MS = 5000;
  const anyCard = (title) => p.locator(".card", { hasText: title });
  const t0 = Date.now();
  await p.evaluate(() => window.riftpipe.writeFile("tickets/tk_grace001/card.md", "# Row on its way\n"));
  while (Date.now() - t0 < GRACE_MS - 1000) {
    if ((await anyCard("Row on its way").count()) !== 0) fail(`a card with no row.toml showed ${Date.now() - t0} ms after its card.md, before its grace`);
    await p.waitForTimeout(200);
  }
  await inUnknown("Row on its way").waitFor({ timeout: TIMEOUT }).catch(() => fail("a card with no row.toml should show in Unknown once its grace is over"));
  if (Date.now() - t0 < GRACE_MS) fail(`the card showed in Unknown after ${Date.now() - t0} ms, inside the grace`);
  if ((await inUnknown("Row on its way").locator(".row-problem-reason").textContent())?.trim() !== "row.toml missing") fail("its reason should be row.toml missing");
  // While Unknown shows first, the first add input is the first real column's (Unknown has none), and an add
  // from it lands there: iroh-mesh-n's "adds to the synced first column" (riftpipe tk_326a6b88).
  if ((await colNames())[0] !== "Unknown") fail(`columns = ${JSON.stringify(await colNames())}, want Unknown first`);
  if ((await addColumn(p)) !== "Todo") fail(`the first add input adds to ${JSON.stringify(await addColumn(p))}, want Todo`);
  await p.locator(".add-card input").first().fill("Added beside Unknown");
  await p.locator(".add-card input").first().press("Enter");
  await column("Todo").locator(".card", { hasText: "Added beside Unknown" }).waitFor({ timeout: TIMEOUT });
  console.log("✓ with Unknown first, the first add input adds to the first real column");
  // Its row lands: it moves to its column (a read, no user action) and the Unknown column goes.
  await p.evaluate(() => window.riftpipe.writeFile("tickets/tk_grace001/row.toml", 'column = "Todo"\ndone = false\nposition = 9\n'));
  await column("Todo").locator(".card", { hasText: "Row on its way" }).waitFor({ timeout: TIMEOUT });
  await unknown.waitFor({ state: "detached", timeout: TIMEOUT }).catch(() => fail("the Unknown column should go once the row landed"));
  console.log("✓ a card with no row.toml stays off the board for its grace, then shows in Unknown; its row moves it out");

  // A row that lands inside the grace: the card never shows in Unknown.
  await p.evaluate(async () => {
    await window.riftpipe.writeFile("tickets/tk_grace002/card.md", "# Quick row\n");
    await new Promise((r) => setTimeout(r, 1500));
    await window.riftpipe.writeFile("tickets/tk_grace002/row.toml", 'column = "Doing"\ndone = false\nposition = 9\n');
  });
  await column("Doing").locator(".card", { hasText: "Quick row" }).waitFor({ timeout: TIMEOUT });
  await p.waitForTimeout(GRACE_MS);
  if ((await unknown.count()) !== 0) fail("a card whose row landed inside its grace should never show in Unknown");
  console.log("✓ a card whose row lands inside the grace never shows in Unknown");

  const ids = await p.evaluate(async () => {
    const out = {};
    for (const id of await window.riftpipe.listDir("tickets")) out[(await window.riftpipe.readFile(`tickets/${id}/card.md`)).split("\n")[0].slice(2)] = id;
    return out;
  });
  // Assign "Wiped row" (the log's card.assign), as tk_f18c1d98's spec did before its row was wiped.
  await column("Doing").locator(".card .title-link", { hasText: "Wiped row" }).click();
  await p.locator(".drawer .assignee-input").fill("everyone");
  await p.locator(".drawer .assignee-input").press("Enter");
  await waitForFile(p, rowPath(ids["Wiped row"]), (r) => r.includes('assignee = "everyone"'), "the assign");
  await p.locator(".drawer-close").click();
  await p.waitForSelector(".drawer", { state: "detached", timeout: TIMEOUT });

  const broken = {
    "Wiped row": "",
    "Bogus column": 'column = "Nowhere"\ndone = true\nposition = 1\n',
    "Garbled row": "<<<<<<< ours\n>>>>>>> theirs\n",
  };
  await p.evaluate(async ({ ids, broken }) => {
    for (const [title, text] of Object.entries(broken)) await window.riftpipe.writeFile(`tickets/${ids[title]}/row.toml`, text);
    await window.riftpipe.deleteFile(`tickets/${ids["Row deleted"]}/row.toml`);
  }, { ids, broken });
  const reasons = {
    "Wiped row": "column missing",
    "Bogus column": "column “Nowhere” doesn't exist",
    "Row deleted": "row.toml missing",
    "Garbled row": "row.toml unreadable",
  };
  for (const [title, reason] of Object.entries(reasons)) {
    await inUnknown(title).waitFor({ timeout: TIMEOUT }).catch(() => fail(`“${title}” should show in the Unknown column`));
    const got = (await inUnknown(title).locator(".row-problem-reason").textContent())?.trim();
    if (got !== reason) fail(`“${title}”'s reason = ${JSON.stringify(got)}, want ${JSON.stringify(reason)}`);
  }
  if (JSON.stringify(await colNames()) !== JSON.stringify(["Unknown", "Todo", "Doing", "Done"])) fail(`columns = ${JSON.stringify(await colNames())}, want Unknown first`);
  if ((await column("Todo").locator(".card", { hasText: "Healthy card" }).count()) !== 1) fail("the healthy card should stay in Todo");
  for (const title of Object.keys(reasons)) {
    if ((await p.locator("section.column[data-column] .card", { hasText: title }).count()) !== 0) fail(`“${title}” should be in no real column`);
  }
  console.log("✓ a wiped, bogus, deleted or garbled row puts its card in the Unknown column, first, saying why");

  // Showing them wrote nothing: a peer may still be mid-sync.
  await p.waitForTimeout(1500);
  for (const [title, text] of Object.entries(broken)) {
    if ((await readRow(ids[title])) !== text) fail(`“${title}”'s row was rewritten without a user action: ${JSON.stringify(await readRow(ids[title]))}`);
  }
  if ((await readRow(ids["Row deleted"])) !== null) fail("the deleted row.toml came back without a user action");
  console.log("✓ nothing rewrites a broken row by itself");

  // A board's first paint with no peer connected: a card with no row.toml shows in Unknown at once.
  await p.reload({ waitUntil: "load" });
  await openBoard(p);
  await column("Todo").locator(".card", { hasText: "Healthy card" }).waitFor({ timeout: TIMEOUT });
  const painted = Date.now();
  await inUnknown("Row deleted").waitFor({ timeout: GRACE_MS - 2000 }).catch(() => fail("on a board's first paint with no peer, a card with no row.toml should show in Unknown at once"));
  if (Date.now() - painted >= GRACE_MS - 2000) fail("the row-missing card waited a grace on the board's first paint");
  console.log("✓ on a board's first paint with no peer, a card with no row.toml shows at once");

  await inUnknown("Row deleted").locator(".title-link").click();
  const problem = (await p.locator(".drawer .detail-row-problem").textContent({ timeout: TIMEOUT }))?.trim();
  if (problem !== "row.toml missing") fail(`the card pop-up's reason = ${JSON.stringify(problem)}`);
  await p.locator(".drawer-close").click();
  await p.waitForSelector(".drawer", { state: "detached", timeout: TIMEOUT });
  console.log("✓ a card in Unknown opens as usual and says why");

  // Restore: where the Activity log last had it, with the assignee its row lost.
  const restore = inUnknown("Wiped row").locator(".row-restore");
  await restore.waitFor({ timeout: TIMEOUT }).catch(() => fail("“Wiped row” should offer Restore"));
  if ((await restore.textContent())?.trim() !== "Restore to Doing") fail(`the Restore button = ${JSON.stringify(await restore.textContent())}`);
  if ((await inUnknown("Garbled row").locator(".row-restore").textContent())?.trim() !== "Restore to Todo") fail("“Garbled row” should offer Restore to Todo");
  await restore.click();
  await column("Doing").locator(".card", { hasText: "Wiped row" }).waitFor({ timeout: TIMEOUT });
  const restored = await waitForFile(p, rowPath(ids["Wiped row"]), wholeRow("Doing", false), "Restore's row");
  if (!restored.includes('assignee = "everyone"\n')) fail(`Restore should bring the assignee back: ${JSON.stringify(restored)}`);
  await inUnknown("Row deleted").locator(".row-restore").click();
  await column("Todo").locator(".card", { hasText: "Row deleted" }).waitFor({ timeout: TIMEOUT });
  await waitForFile(p, rowPath(ids["Row deleted"]), wholeRow("Todo", false), "Restore of a deleted row");
  console.log("✓ Restore puts a card back in its last column from the Activity log, with a whole row and its assignee");

  // Drag: to any column, a whole row; into Done, done = true.
  await inUnknown("Bogus column").dragTo(column("Done"));
  await column("Done").locator(".card", { hasText: "Bogus column" }).waitFor({ timeout: TIMEOUT });
  await waitForFile(p, rowPath(ids["Bogus column"]), wholeRow("Done", true), "the drag to Done");
  await inUnknown("Garbled row").dragTo(column("Doing"));
  await column("Doing").locator(".card", { hasText: "Garbled row" }).waitFor({ timeout: TIMEOUT });
  const garbled = await waitForFile(p, rowPath(ids["Garbled row"]), wholeRow("Doing", false), "the drag of the garbled row");
  if (garbled.includes("<<<")) fail(`the dragged row kept its garbage: ${JSON.stringify(garbled)}`);
  await unknown.waitFor({ state: "detached", timeout: TIMEOUT }).catch(() => fail("the Unknown column should go once it is empty"));
  if (JSON.stringify(await colNames()) !== JSON.stringify(["Todo", "Doing", "Done"])) fail(`columns after = ${JSON.stringify(await colNames())}`);
  console.log("✓ dragging a card out writes a whole row; the empty Unknown column goes");

  await p.evaluate(() => window.riftpipe.flushCapture());
  const evs = await p.evaluate(() => window.riftpipe.readEvents());
  const rowMoves = evs
    .filter((e) => e.kind === "record.update" && e.set?.column?.to)
    .map((e) => [e.path, e.set.column.from ?? "Unknown", e.set.column.to]);
  const wantMoves = [
    [rowPath(ids["Wiped row"]), "Unknown", "Doing"],
    [rowPath(ids["Bogus column"]), "Nowhere", "Done"],
    [rowPath(ids["Garbled row"]), "Unknown", "Doing"],
  ];
  for (const want of wantMoves) {
    if (!rowMoves.some((m) => JSON.stringify(m) === JSON.stringify(want))) {
      fail(`missing row repair event ${JSON.stringify(want)}; got ${JSON.stringify(rowMoves)}`);
    }
  }
  const deletedRowCreates = evs.filter((e) => e.kind === "record.create" && e.path === rowPath(ids["Row deleted"]) && e.fields?.column === "Todo");
  if (deletedRowCreates.length < 2) fail(`expected recreated row.toml event for Row deleted, got ${deletedRowCreates.length}`);
  console.log("✓ each repair is recorded in the event log");
} finally {
  await browser.close();
}
