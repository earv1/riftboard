// Screenshots for the Unknown column (tk_bb6ef530): a fresh board with healthy cards and four whose
// row.toml is broken (no column, a column the board lacks, deleted, unreadable), at desktop and phone
// sizes. It writes the broken rows the same way on any build, so the same run against the app before and
// after the change gives comparable shots. Against a `vite preview` or the live app:
//   BASE=https://riftboard.<tailnet>/ OUT=/tmp/riftpipe-ux/unknown-column/before node shot-unknown-column.mjs
import { mkdirSync } from "node:fs";
import { chromium } from "playwright";
import { openBoard } from "./boards.mjs";

const BASE = process.env.BASE || `http://127.0.0.1:${process.env.PORT || "8194"}/`;
const OUT = process.env.OUT || "/tmp/riftpipe-ux/unknown-column";
const TIMEOUT = 20000;
mkdirSync(OUT, { recursive: true });

const VIEWPORTS = [
  { name: "desktop", width: 1440, height: 900 },
  { name: "phone", width: 390, height: 844 },
];
// [title, column] for the cards added through the UI; the last four get broken rows.
const CARDS = [
  ["Ship the release notes", "Todo"],
  ["Review the sync PR", "Doing"],
  ["Fix login redirect", "Done"],
  ["Spec for row merges", "Doing"],
  ["Rename the board", "Doing"],
  ["Archive old cards", "Todo"],
  ["Tidy the README", "Todo"],
];
const BROKEN = {
  "Spec for row merges": "assignee = \"everyone\"\n",
  "Rename the board": 'column = "In review"\ndone = false\nposition = 2\n',
  "Tidy the README": "<<<<<<< ours\n>>>>>>> theirs\n",
};
const DELETED = "Archive old cards";

const browser = await chromium.launch({ headless: true });
try {
  for (const vp of VIEWPORTS) {
    const ctx = await browser.newContext({ viewport: { width: vp.width, height: vp.height } });
    const p = await ctx.newPage();
    await p.goto(BASE, { waitUntil: "load" });
    await openBoard(p);
    const column = (name) => p.locator(".column", { has: p.locator(".column-title", { hasText: name }) });
    for (const [title, col] of CARDS) {
      const input = column(col).locator(".add-card input[type=text]");
      await input.fill(title);
      await input.press("Enter");
      await p.locator(".card", { hasText: title }).waitFor({ timeout: TIMEOUT });
    }
    await p.evaluate(async ({ broken, deleted }) => {
      const ids = {};
      for (const id of await window.riftpipe.listDir("tickets")) {
        ids[(await window.riftpipe.readFile(`tickets/${id}/card.md`)).split("\n")[0].slice(2)] = id;
      }
      for (const [title, text] of Object.entries(broken)) await window.riftpipe.writeFile(`tickets/${ids[title]}/row.toml`, text);
      await window.riftpipe.deleteFile(`tickets/${ids[deleted]}/row.toml`);
    }, { broken: BROKEN, deleted: DELETED });
    // Past the row-missing card's grace (rowGrace.ts ROW_MISSING_GRACE_MS).
    await p.waitForTimeout(6500);
    await p.mouse.move(0, 0);
    await p.screenshot({ path: `${OUT}/board-${vp.name}.png` });
    console.log(`${OUT}/board-${vp.name}.png`);
    await ctx.close();
  }
} finally {
  await browser.close();
}
