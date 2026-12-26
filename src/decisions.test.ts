import assert from "node:assert/strict";
import { createBoard, type BoardFs } from "./boardCore.ts";
import {
  cleanOptionLabel,
  decisionsForTicket,
  decisionsSearch,
  formatDecisionAnswerOption,
  isDecisionPath,
  NEEDS_DECISION_COLUMN,
  openDecisionsByTicket,
  parseDecisionMd,
  parseDecisionMeta,
  parseDecisionsParam,
  renderDecisionMd,
  renderDecisionMeta,
} from "./decisions.ts";

function memFs(): BoardFs {
  const files = new Map<string, string>();
  const bytes = new Map<string, Uint8Array>();
  return {
    async read(path: string) {
      return files.get(path) ?? null;
    },
    async write(path: string, content: string) {
      files.set(path, content);
    },
    async remove(path: string) {
      const a = files.delete(path);
      const b = bytes.delete(path);
      return a || b;
    },
    async list(dir: string) {
      const prefix = dir ? (dir.endsWith("/") ? dir : `${dir}/`) : "";
      const names = new Set<string>();
      for (const k of files.keys()) {
        if (!k.startsWith(prefix)) continue;
        const rest = k.slice(prefix.length);
        if (!rest) continue;
        const slash = rest.indexOf("/");
        names.add(slash === -1 ? rest : rest.slice(0, slash));
      }
      return [...names].sort();
    },
    async isDeleted() {
      return false;
    },
    async isFile(path: string) {
      return files.has(path) || bytes.has(path);
    },
    async readBytes(path: string) {
      return bytes.get(path) ?? null;
    },
    async writeBytes(path: string, data: Uint8Array) {
      bytes.set(path, data);
      return true;
    },
  };
}

Deno.test("parseDecisionMeta / renderDecisionMeta round-trip", () => {
  const meta = {
    id: "dc_a1b2c3d4",
    title: "Choose storage backend",
    kind: "decision" as const,
    created_at: "2026-12-26T10:00:00Z",
    updated_at: "2026-12-26T10:00:00Z",
    author: "worker-riftboard",
    ticket: "tk_12345678",
    return_column: "Doing",
  };
  const rendered = renderDecisionMeta(meta);
  const parsed = parseDecisionMeta(rendered);
  assert.deepEqual(parsed, meta);
});

Deno.test("parseDecisionMd / renderDecisionMd — options, recommended, fenced code", () => {
  const md = renderDecisionMd(
    "Pick one:\n```ts\n1. not an option\n```",
    ["SQLite", "Postgres"],
    1,
  );
  const parsed = parseDecisionMd(md);
  assert.equal(parsed.message, "Pick one:\n```ts\n1. not an option\n```");
  assert.equal(parsed.options.length, 2);
  assert.equal(parsed.options[0].recommended, true);
  assert.equal(cleanOptionLabel(parsed.options[0].text), "SQLite");
  assert.equal(parsed.options[1].recommended, false);
  assert.equal(parsed.recommended, 1);
  assert.equal(formatDecisionAnswerOption(1, parsed.options[0].text, "simpler"), "1 (SQLite) — simpler");
});

Deno.test("parseDecisionsParam / decisionsSearch / isDecisionPath", () => {
  assert.deepEqual(parseDecisionsParam("?b=a"), { open: false, id: null });
  assert.deepEqual(parseDecisionsParam("?b=a&decisions=1"), { open: true, id: null });
  assert.deepEqual(parseDecisionsParam("?b=a&decisions=dc_1234abcd"), { open: true, id: "dc_1234abcd" });
  assert.equal(decisionsSearch("?b=a", true), "?b=a&decisions=1");
  assert.equal(decisionsSearch("?b=a", "dc_1234abcd"), "?b=a&decisions=dc_1234abcd");
  assert.equal(decisionsSearch("?b=a&decisions=1", false), "?b=a");
  assert.equal(isDecisionPath("decisions/dc_1234abcd/meta.toml"), true);
  assert.equal(isDecisionPath("tickets/tk_1234abcd/card.md"), false);
});

Deno.test("boardCore decisions lifecycle — create, move to Needs Decision, multi-decision hold, auto-return", async () => {
  const fs = memFs();
  const board = createBoard({ fsOf: () => fs });
  await board.initBoard("demo", "Demo");
  const card = await board.addCard("demo", "Todo", "Ship web decisions");

  // Creating a linked decision adds Needs Decision column and moves the card there.
  const first = await board.createDecision("demo", {
    title: "API shape",
    kind: "decision",
    message: "Which API shape?",
    options: ["REST", "RPC"],
    recommended: 1,
    author: "agent",
    ticket: card.id,
  });
  assert.equal(first.movedTicket, true);
  assert.equal(first.needsDecisionColumn, NEEDS_DECISION_COLUMN);
  assert.equal(first.decision.meta.return_column, "Todo");

  let reloadedCard = await board.getCard("demo", card.id);
  assert.equal(reloadedCard?.column, NEEDS_DECISION_COLUMN);

  // Creating a second linked decision keeps return_column="Todo" (not "Needs Decision").
  const second = await board.createDecision("demo", {
    title: "Follow-up question",
    kind: "question",
    message: "Should we also notify?",
    author: "agent",
    ticket: card.id,
  });
  assert.equal(second.movedTicket, false);
  assert.equal(second.decision.meta.return_column, "Todo");

  const all = await board.listDecisions("demo");
  assert.equal(all.length, 2);
  assert.equal(openDecisionsByTicket(all).get(card.id)?.length, 2);
  assert.equal(decisionsForTicket(all, card.id).length, 2);

  // Answering the first decision must NOT auto-return the ticket while the second is still open.
  const ans1 = await board.answerDecision("demo", first.decision.meta.id, {
    author: "owner",
    option: 1,
    text: "cleanest",
  });
  assert.equal(ans1.returnedTo, null);
  assert.equal(ans1.decision.status, "answered");
  assert.equal(ans1.answer.text, "1 (REST) — cleanest");
  reloadedCard = await board.getCard("demo", card.id);
  assert.equal(reloadedCard?.column, NEEDS_DECISION_COLUMN);

  // Answering the last open decision auto-returns the ticket to Todo.
  const ans2 = await board.answerDecision("demo", second.decision.meta.id, {
    author: "owner",
    text: "Yes, send a brief notice.",
  });
  assert.equal(ans2.returnedTo, "Todo");
  assert.equal(ans2.decision.status, "answered");
  reloadedCard = await board.getCard("demo", card.id);
  assert.equal(reloadedCard?.column, "Todo");

  const after = await board.listDecisions("demo");
  assert.equal(openDecisionsByTicket(after).size, 0);
  assert.equal(decisionsForTicket(after, card.id).every((d) => d.status === "answered"), true);
});
