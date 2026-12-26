// Decisions e2e (single browser): top-level Decisions view (?decisions=1), creating a linked decision
// auto-moves its ticket into Needs Decision and adds a clickable Needs Decision badge on the board card
// and a linked Decisions section in the card detail modal; kind & status filters work; answering a
// standalone question with free text and answering a linked decision by clicking its recommended option
// auto-returns the ticket to its return_column; reload keeps ?decisions=1 open.
import { launchBrowser, openBoard } from "./boards.mjs";

const PORT = process.env.PORT || "8182";
const base = `http://127.0.0.1:${PORT}/`;
const rnd = Math.random().toString(16).slice(2, 7);
const CARD_TITLE = `deploy-target-${rnd}`;
const DEC_TITLE = `Pick region-${rnd}`;
const Q_TITLE = `Release notes-${rnd}`;

const fail = (m) => { throw new Error(m); };
const column = (p, name) => p.locator(".column", { has: p.locator(".column-title", { hasText: name }) });

const browser = await launchBrowser({ headless: true });
let code = 1;
try {
  const p = await (await browser.newContext()).newPage();
  p.on("pageerror", (e) => console.log("pageerror:", e.message));
  await p.goto(base, { waitUntil: "load" });
  await openBoard(p, { timeout: 20000 });

  // 1. Add a card in Todo.
  const input = p.locator(".add-card input").first();
  await input.fill(CARD_TITLE);
  await input.press("Enter");
  await column(p, "Todo").locator(".card .title", { hasText: CARD_TITLE }).waitFor({ timeout: 10000 });
  console.log("✓ created card in Todo");

  // 2. Open the Decisions view from the topbar.
  await p.locator(".topbar .decisions-toggle").click();
  await p.locator(".decisions-page").waitFor({ timeout: 10000 });
  await p.locator(".decisions-empty").waitFor({ timeout: 5000 });
  console.log("✓ opened empty Decisions view");

  // 3. Create a decision linked to the card with two options (1 recommended).
  await p.locator(".decisions-new-btn").click();
  await p.locator(".decision-create-form .decision-title-input").fill(DEC_TITLE);
  await p.locator(".decision-create-form .decision-body-input").fill("Which **region** should we target first?");
  const optInputs = p.locator(".decision-option-input");
  await optInputs.nth(0).fill("eu-west-1");
  await optInputs.nth(1).fill("us-east-1");
  // Link to our card.
  const ticketSelect = p.locator(".decision-ticket-select");
  const ticketOptVal = await ticketSelect.locator("option", { hasText: CARD_TITLE }).getAttribute("value");
  if (!ticketOptVal) fail("linked ticket option not found in dropdown");
  await ticketSelect.selectOption(ticketOptVal);
  await p.locator(".decision-create-submit").click();
  await p.locator(".decision-create-form").waitFor({ state: "hidden", timeout: 10000 });

  await p.locator(".decision-card .decision-title", { hasText: DEC_TITLE }).waitFor({ timeout: 10000 });
  await p.locator(".topbar .decisions-toggle", { hasText: "Decisions (1)" }).waitFor({ timeout: 10000 });
  await p.locator(".decision-option.recommended", { hasText: "eu-west-1" }).waitFor({ timeout: 5000 });
  console.log("✓ created linked decision with recommended option");

  // 4. Create a standalone open question (no options).
  await p.locator(".decisions-new-btn").click();
  await p.locator(".decision-kind-select").selectOption("question");
  await p.locator(".decision-create-form .decision-title-input").fill(Q_TITLE);
  await p.locator(".decision-create-form .decision-body-input").fill("Any special notes for the release?");
  await p.locator(".decision-create-submit").click();
  await p.locator(".decision-create-form").waitFor({ state: "hidden", timeout: 10000 });

  await p.locator(".decision-card .decision-title", { hasText: Q_TITLE }).waitFor({ timeout: 10000 });
  await p.locator(".topbar .decisions-toggle", { hasText: "Decisions (2)" }).waitFor({ timeout: 10000 });
  console.log("✓ created standalone question, count is Decisions (2)");

  // 5. Verify kind filters.
  await p.locator('.decisions-tab[data-filter-kind="question"]').click();
  if ((await p.locator(".decision-card").count()) !== 1) fail("Questions filter should show 1 item");
  await p.locator('.decisions-tab[data-filter-kind="decision"]').click();
  if ((await p.locator(".decision-card").count()) !== 1) fail("Decisions filter should show 1 item");
  await p.locator('.decisions-tab[data-filter-kind="all"]').click();
  if ((await p.locator(".decision-card").count()) !== 2) fail("All filter should show 2 items");
  console.log("✓ kind filters work");

  // 6. Reload with ?decisions=1 — stays on Decisions view.
  await p.reload({ waitUntil: "load" });
  await p.locator(".decisions-page").waitFor({ timeout: 20000 });
  await p.locator(".decision-card .decision-title", { hasText: DEC_TITLE }).waitFor({ timeout: 10000 });
  console.log("✓ reload preserves Decisions view");

  // 7. Return to Board: card is in Needs Decision column and shows Needs Decision badge.
  await p.locator(".decisions-back").click();
  const needsCol = column(p, "Needs Decision");
  await needsCol.locator(".card .title", { hasText: CARD_TITLE }).waitFor({ timeout: 10000 });
  const badge = needsCol.locator(".card .decision-badge");
  await badge.waitFor({ timeout: 5000 });
  console.log("✓ card auto-moved to Needs Decision with badge");

  // 8. Open card modal: shows linked Open decision; clicking it jumps to Decisions view.
  await needsCol.locator(".card .title-link", { hasText: CARD_TITLE }).click();
  await p.locator(".drawer .detail-decision.open .detail-decision-title", { hasText: DEC_TITLE }).waitFor({ timeout: 10000 });
  await p.locator(".drawer .detail-decision-link", { hasText: DEC_TITLE }).click();
  await p.locator(".decisions-page .decision-card.focused", { hasText: DEC_TITLE }).waitFor({ timeout: 10000 });
  console.log("✓ card modal shows linked decision and cross-links to Decisions view");

  // 9. Answer the standalone question with free text.
  const qCard = p.locator(".decision-card", { hasText: Q_TITLE });
  await qCard.locator(".decision-answer-input").fill("Mention the new Decisions view.");
  await qCard.locator(".decision-answer-submit").click();
  await p.locator(".topbar .decisions-toggle", { hasText: "Decisions (1)" }).waitFor({ timeout: 10000 });
  console.log("✓ answered question with free text");

  // 10. Answer the linked decision by clicking its recommended option -> auto-returns card to Todo.
  const dCard = p.locator(".decision-card", { hasText: DEC_TITLE });
  await dCard.locator(".decision-option.recommended").click();
  await p.locator(".decisions-empty").waitFor({ timeout: 10000 });
  const toggleText = (await p.locator(".topbar .decisions-toggle").textContent())?.trim();
  if (toggleText !== "Decisions") fail(`expected topbar toggle 'Decisions', got '${toggleText}'`);
  console.log("✓ answered linked decision via recommended option");

  // 11. Check Answered tab shows both answered items.
  await p.locator('.decisions-tab[data-filter-status="answered"]').click();
  await p.locator(".decision-card", { hasText: DEC_TITLE }).locator(".decision-answer-item", { hasText: "1 (eu-west-1)" }).waitFor({ timeout: 10000 });
  console.log("✓ Answered tab shows recorded answer");

  // 12. Return to board: card is back in Todo, no Needs Decision badge, modal shows Answered decision.
  await p.locator(".decisions-back").click();
  await column(p, "Todo").locator(".card .title", { hasText: CARD_TITLE }).waitFor({ timeout: 10000 });
  if (await column(p, "Todo").locator(".card .decision-badge").count()) fail("answered card still has Needs Decision badge");
  await column(p, "Todo").locator(".card .title-link", { hasText: CARD_TITLE }).click();
  await p.locator(".drawer .detail-decision.answered .detail-decision-answer", { hasText: "1 (eu-west-1)" }).waitFor({ timeout: 10000 });
  console.log("✓ ticket auto-returned to Todo and modal shows answered decision");

  code = 0;
} finally {
  await browser.close();
}
process.exit(code);
