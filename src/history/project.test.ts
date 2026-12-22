import assert from "node:assert/strict";
import type { HistoryEvent } from "./history.ts";
import {
  AUTO_CAPTURE_KINDS,
  isAutoCaptureEvent,
  pathCardId,
  projectEvents,
  projectSingleEvent,
} from "./project.ts";

const ev = (
  kind: string,
  rest: Record<string, unknown> = {},
  ts = "2026-12-20T10:00:00.000Z",
  device = "dev1",
): HistoryEvent => ({ ts, device, kind, ...rest });

Deno.test("AUTO_CAPTURE_KINDS, isAutoCaptureEvent, and pathCardId", () => {
  assert.equal(AUTO_CAPTURE_KINDS.length, 6);
  for (const k of AUTO_CAPTURE_KINDS) {
    assert.equal(isAutoCaptureEvent(ev(k)), true);
  }
  assert.equal(isAutoCaptureEvent(ev("card.create")), false);
  assert.equal(isAutoCaptureEvent(ev("mesh.merge")), false);

  assert.deepEqual(pathCardId("tickets/tk_1/row.toml"), { area: "tickets", id: "tk_1", rest: "row.toml" });
  assert.deepEqual(pathCardId("tickets/tk_1/comments/c1.md"), { area: "tickets", id: "tk_1", rest: "comments/c1.md" });
  assert.deepEqual(pathCardId("archive/tk_2/attachments/img.png"), { area: "archive", id: "tk_2", rest: "attachments/img.png" });
  assert.equal(pathCardId("board.md"), null);
  assert.equal(pathCardId("tickets/tk_1"), null);
  assert.equal(pathCardId("tickets/tk_1/"), null);
});

Deno.test("projectEvents — batched card.create combines row.toml and card.md with provenance", () => {
  const raw: HistoryEvent[] = [
    ev("file.create", {
      path: "tickets/tk_1/card.md",
      batch: "b1",
      bytes: 42,
      heading: "Fix login bug",
      author: "claude",
      client: "cli",
      clientVersion: "0.2.5",
      scope: "board-a",
    }),
    ev("record.create", {
      path: "tickets/tk_1/row.toml",
      batch: "b1",
      fields: {
        column: "Todo",
        assignee: "alice",
        "tag-bug": true,
        "tag-ungroomed": true,
      },
      author: "claude",
      client: "cli",
      clientVersion: "0.2.5",
      scope: "board-a",
    }),
  ];

  const projected = projectEvents(raw);
  assert.deepEqual(projected, [
    {
      ts: "2026-12-20T10:00:00.000Z",
      device: "dev1",
      kind: "card.create",
      author: "claude",
      client: "cli",
      clientVersion: "0.2.5",
      scope: "board-a",
      id: "tk_1",
      column: "Todo",
      title: "Fix login bug",
      tags: ["bug", "ungroomed"],
      assignee: "alice",
    },
  ]);
  // Internal auto-capture fields must be stripped.
  assert.equal("path" in projected[0], false);
  assert.equal("batch" in projected[0], false);
  assert.equal("fields" in projected[0], false);
  assert.equal("heading" in projected[0], false);
  assert.equal("bytes" in projected[0], false);
});

Deno.test("projectSingleEvent — row.toml updates: move, tags, groomed, assign, check, position-only, custom", () => {
  // Move + tag add/remove + assign in one record.update
  const multi = projectSingleEvent(
    ev("record.update", {
      path: "tickets/tk_1/row.toml",
      set: {
        column: { from: "Todo", to: "Doing" },
        "tag-urgent": { to: true },
        "tag-old": { from: true, to: false },
        assignee: { from: "alice", to: "bob" },
        done: { from: false, to: true }, // suppressed because column changed
      },
      removed: {
        "tag-ungroomed": true,
      },
    }),
  );
  assert.deepEqual(multi, [
    ev("card.move", { id: "tk_1", from: "Todo", to: "Doing" }),
    ev("card.tag", { id: "tk_1", added: ["urgent"], removed: ["old", "ungroomed"] }),
    ev("card.assign", { id: "tk_1", assignee: "bob" }),
  ]);

  // Groomed only (removing tag-ungroomed)
  assert.deepEqual(
    projectSingleEvent(
      ev("record.update", {
        path: "tickets/tk_1/row.toml",
        removed: { "tag-ungroomed": true },
      }),
    ),
    [ev("card.tag", { id: "tk_1", added: [], removed: ["ungroomed"] })],
  );

  // Unassign via removed and via null
  assert.deepEqual(
    projectSingleEvent(
      ev("record.update", {
        path: "tickets/tk_1/row.toml",
        removed: { assignee: "bob" },
      }),
    ),
    [ev("card.assign", { id: "tk_1", assignee: null })],
  );
  assert.deepEqual(
    projectSingleEvent(
      ev("record.update", {
        path: "tickets/tk_1/row.toml",
        set: { assignee: { from: "bob", to: null } },
      }),
    ),
    [ev("card.assign", { id: "tk_1", assignee: null })],
  );

  // Done-only check (no column change)
  assert.deepEqual(
    projectSingleEvent(
      ev("record.update", {
        path: "tickets/tk_1/row.toml",
        set: { done: { from: false, to: true } },
      }),
    ),
    [ev("card.check", { id: "tk_1", done: true })],
  );

  // Position-only or empty diff -> 0 events
  assert.deepEqual(
    projectSingleEvent(
      ev("record.update", {
        path: "tickets/tk_1/row.toml",
        set: { position: { from: 1, to: 2 } },
      }),
    ),
    [],
  );
  assert.deepEqual(
    projectSingleEvent(ev("record.update", { path: "tickets/tk_1/row.toml", set: {}, removed: {} })),
    [],
  );

  // Unknown custom field passes through unchanged
  const custom = ev("record.update", {
    path: "tickets/tk_1/row.toml",
    set: { priority: { from: 1, to: 2 } },
  });
  assert.deepEqual(projectSingleEvent(custom), [custom]);
});

Deno.test("projectSingleEvent — card.md edit (title, description, both), comments, attachments", () => {
  assert.deepEqual(
    projectSingleEvent(
      ev("file.update", {
        path: "tickets/tk_1/card.md",
        heading: { from: "Old", to: "New" },
        bodyChanged: true,
      }),
    ),
    [
      ev("card.edit", { id: "tk_1", field: "title", value: "New" }),
      ev("card.edit", { id: "tk_1", field: "description" }),
    ],
  );

  assert.deepEqual(
    projectSingleEvent(ev("file.create", { path: "tickets/tk_1/comments/2026-12-20T10-00-00Z-abc.md", bytes: 12 })),
    [ev("comment.add", { id: "tk_1", comment: "2026-12-20T10-00-00Z-abc" })],
  );
  assert.deepEqual(
    projectSingleEvent(ev("file.delete", { path: "tickets/tk_1/comments/2026-12-20T10-00-00Z-abc.md" })),
    [ev("comment.delete", { id: "tk_1", comment: "2026-12-20T10-00-00Z-abc" })],
  );

  assert.deepEqual(
    projectSingleEvent(ev("file.create", { path: "tickets/tk_1/attachments/diagram.png", bytes: 2048 })),
    [ev("attachment.add", { id: "tk_1", name: "diagram.png" })],
  );
  assert.deepEqual(
    projectSingleEvent(ev("file.update", { path: "tickets/tk_1/attachments/diagram.png", bytes: 2050, changed: true })),
    [ev("attachment.add", { id: "tk_1", name: "diagram.png" })],
  );
  assert.deepEqual(
    projectSingleEvent(ev("file.delete", { path: "tickets/tk_1/attachments/diagram.png" })),
    [ev("attachment.delete", { id: "tk_1", name: "diagram.png" })],
  );
});

Deno.test("projectEvents — archive, unarchive, and delete batches absorb comments and attachments", () => {
  // Archive batch
  const archiveRaw: HistoryEvent[] = [
    ev("record.create", { path: "archive/tk_1/row.toml", batch: "b-arch", fields: { column: "Done" } }),
    ev("file.create", { path: "archive/tk_1/card.md", batch: "b-arch", bytes: 30, heading: "Shipped feature" }),
    ev("file.create", { path: "archive/tk_1/comments/c1.md", batch: "b-arch", bytes: 10 }),
    ev("file.create", { path: "archive/tk_1/attachments/a.png", batch: "b-arch", bytes: 100 }),
    ev("record.delete", { path: "tickets/tk_1/row.toml", batch: "b-arch", fields: { column: "Done" } }),
    ev("file.delete", { path: "tickets/tk_1/card.md", batch: "b-arch", heading: "Shipped feature" }),
    ev("file.delete", { path: "tickets/tk_1/comments/c1.md", batch: "b-arch" }),
    ev("file.delete", { path: "tickets/tk_1/attachments/a.png", batch: "b-arch" }),
  ];
  assert.deepEqual(projectEvents(archiveRaw), [
    ev("card.archive", { id: "tk_1", title: "Shipped feature" }),
  ]);

  // Unarchive batch
  const unarchiveRaw: HistoryEvent[] = [
    ev("record.create", { path: "tickets/tk_1/row.toml", batch: "b-unarch", fields: { column: "Todo" } }),
    ev("file.create", { path: "tickets/tk_1/card.md", batch: "b-unarch", bytes: 30, heading: "Shipped feature" }),
    ev("file.create", { path: "tickets/tk_1/comments/c1.md", batch: "b-unarch", bytes: 10 }),
    ev("record.delete", { path: "archive/tk_1/row.toml", batch: "b-unarch", fields: { column: "Done" } }),
    ev("file.delete", { path: "archive/tk_1/card.md", batch: "b-unarch", heading: "Shipped feature" }),
    ev("file.delete", { path: "archive/tk_1/comments/c1.md", batch: "b-unarch" }),
  ];
  assert.deepEqual(projectEvents(unarchiveRaw), [
    ev("card.unarchive", { id: "tk_1", title: "Shipped feature", to: "Todo" }),
  ]);

  // Delete batch
  const deleteRaw: HistoryEvent[] = [
    ev("record.delete", { path: "tickets/tk_2/row.toml", batch: "b-del", fields: { column: "Todo" } }),
    ev("file.delete", { path: "tickets/tk_2/card.md", batch: "b-del", heading: "Obsolete" }),
    ev("file.delete", { path: "tickets/tk_2/comments/c2.md", batch: "b-del" }),
    ev("file.delete", { path: "tickets/tk_2/attachments/x.txt", batch: "b-del" }),
  ];
  assert.deepEqual(projectEvents(deleteRaw), [
    ev("card.delete", { id: "tk_2", title: "Obsolete" }),
  ]);
});

Deno.test("projectEvents — column add, move, remove, rename (suppresses bulk row updates)", () => {
  // column.add
  assert.deepEqual(
    projectSingleEvent(
      ev("file.update", {
        path: "board.md",
        sections: { from: ["Todo", "Done"], to: ["Todo", "Doing", "Done"] },
      }),
    ),
    [ev("column.add", { column: "Doing" })],
  );

  // column.remove
  assert.deepEqual(
    projectSingleEvent(
      ev("file.update", {
        path: "board.md",
        sections: { from: ["Todo", "Doing", "Done"], to: ["Todo", "Done"] },
      }),
    ),
    [ev("column.remove", { column: "Doing" })],
  );

  // column.move
  assert.deepEqual(
    projectSingleEvent(
      ev("file.update", {
        path: "board.md",
        sections: { from: ["Todo", "Doing", "Review", "Done"], to: ["Todo", "Review", "Done", "Doing"] },
      }),
    ),
    [ev("column.move", { column: "Doing", to: 3 })],
  );

  // column.rename batch suppresses matching row.toml column updates, preserves non-column row changes
  const renameBatch: HistoryEvent[] = [
    ev("file.update", {
      path: "board.md",
      batch: "b-col",
      sections: { from: ["Todo", "Doing", "Done"], to: ["Todo", "In Progress", "Done"] },
    }),
    ev("record.update", {
      path: "tickets/tk_1/row.toml",
      batch: "b-col",
      set: { column: { from: "Doing", to: "In Progress" } },
    }),
    ev("record.update", {
      path: "tickets/tk_2/row.toml",
      batch: "b-col",
      set: { column: { from: "Doing", to: "In Progress" }, "tag-hot": { to: true } },
    }),
  ];
  assert.deepEqual(projectEvents(renameBatch), [
    ev("column.rename", { from: "Doing", to: "In Progress", cards: 2 }),
    ev("card.tag", { id: "tk_2", added: ["hot"], removed: [] }),
  ]);

  // Multi-column manual edit passes through raw file.update
  const manual = ev("file.update", {
    path: "board.md",
    sections: { from: ["A", "B"], to: ["X", "Y", "Z"] },
  });
  assert.deepEqual(projectSingleEvent(manual), [manual]);
});

Deno.test("projectEvents — listItems on board.md for column add, remove, move, rename, and board create/rename", () => {
  // column.add via listItems
  assert.deepEqual(
    projectSingleEvent(
      ev("file.update", {
        path: "board.md",
        listItems: { from: ["Todo", "Done"], to: ["Todo", "Doing", "Done"] },
      }),
    ),
    [ev("column.add", { column: "Doing" })],
  );

  // column.remove via listItems
  assert.deepEqual(
    projectSingleEvent(
      ev("file.update", {
        path: "board.md",
        listItems: { from: ["Todo", "Doing", "Done"], to: ["Todo", "Done"] },
      }),
    ),
    [ev("column.remove", { column: "Doing" })],
  );

  // column.move via listItems
  assert.deepEqual(
    projectSingleEvent(
      ev("file.update", {
        path: "board.md",
        listItems: { from: ["Todo", "Doing", "Review", "Done"], to: ["Todo", "Review", "Done", "Doing"] },
      }),
    ),
    [ev("column.move", { column: "Doing", to: 3 })],
  );

  // column.rename batch via listItems suppresses matching row.toml column updates
  const renameBatch: HistoryEvent[] = [
    ev("file.update", {
      path: "board.md",
      batch: "b-col-li",
      listItems: { from: ["Todo", "Doing", "Done"], to: ["Todo", "In Progress", "Done"] },
    }),
    ev("record.update", {
      path: "tickets/tk_1/row.toml",
      batch: "b-col-li",
      set: { column: { from: "Doing", to: "In Progress" } },
    }),
  ];
  assert.deepEqual(projectEvents(renameBatch), [
    ev("column.rename", { from: "Doing", to: "In Progress", cards: 1 }),
  ]);

  // Batched board.create with listItems
  const createBatch: HistoryEvent[] = [
    ev("record.create", { path: "riftpipe-board.toml", batch: "b-init-li", fields: { name: "Roadmap" } }),
    ev("file.create", { path: "board.md", batch: "b-init-li", bytes: 40, heading: "Roadmap", listItems: ["Todo", "Done"] }),
  ];
  assert.deepEqual(projectEvents(createBatch), [
    ev("board.create", { name: "Roadmap", columns: ["Todo", "Done"] }),
  ]);

  // Batched board.rename where board.md also changed listItems keeps the column diff
  const renameAndCol: HistoryEvent[] = [
    ev("record.update", { path: "riftpipe-board.toml", batch: "b-ren-li", set: { name: { from: "Q1", to: "Q2" } } }),
    ev("file.update", {
      path: "board.md",
      batch: "b-ren-li",
      heading: { from: "Q1", to: "Q2" },
      listItems: { from: ["Todo", "Done"], to: ["Todo", "Review", "Done"] },
    }),
  ];
  assert.deepEqual(projectEvents(renameAndCol), [
    ev("board.rename", { name: "Q2" }),
    ev("column.add", { column: "Review" }),
  ]);

  // Standalone board.md file.create with listItems
  assert.deepEqual(
    projectSingleEvent(ev("file.create", { path: "board.md", heading: "My Board", listItems: ["Backlog"] })),
    [ev("board.create", { name: "My Board", columns: ["Backlog"] })],
  );
});

Deno.test("projectEvents — board.create and board.rename (batched and standalone)", () => {
  // Batched board.create
  const createBatch: HistoryEvent[] = [
    ev("record.create", { path: "riftpipe-board.toml", batch: "b-init", fields: { name: "Roadmap" } }),
    ev("file.create", { path: "board.md", batch: "b-init", bytes: 40, heading: "Roadmap", sections: ["Todo", "Done"] }),
  ];
  assert.deepEqual(projectEvents(createBatch), [
    ev("board.create", { name: "Roadmap", columns: ["Todo", "Done"] }),
  ]);

  // Batched board.rename (heading-only board.md absorbed)
  const renameBatch: HistoryEvent[] = [
    ev("record.update", { path: "riftpipe-board.toml", batch: "b-ren", set: { name: { from: "Roadmap", to: "Q1" } } }),
    ev("file.update", { path: "board.md", batch: "b-ren", heading: { from: "Roadmap", to: "Q1" } }),
  ];
  assert.deepEqual(projectEvents(renameBatch), [
    ev("board.rename", { name: "Q1" }),
  ]);

  // Batched board.rename where board.md also changed sections keeps the column diff
  const renameAndCol: HistoryEvent[] = [
    ev("record.update", { path: "riftpipe-board.toml", batch: "b-ren2", set: { name: { from: "Q1", to: "Q2" } } }),
    ev("file.update", {
      path: "board.md",
      batch: "b-ren2",
      heading: { from: "Q1", to: "Q2" },
      sections: { from: ["Todo", "Done"], to: ["Todo", "Review", "Done"] },
    }),
  ];
  assert.deepEqual(projectEvents(renameAndCol), [
    ev("board.rename", { name: "Q2" }),
    ev("column.add", { column: "Review" }),
  ]);

  // Standalone riftpipe-board.toml & board.md
  assert.deepEqual(
    projectSingleEvent(ev("record.create", { path: "riftpipe-board.toml", fields: { name: "Solo" } })),
    [ev("board.create", { name: "Solo" })],
  );
  assert.deepEqual(
    projectSingleEvent(ev("record.update", { path: "riftpipe-board.toml", set: { name: { to: "Renamed" } } })),
    [ev("board.rename", { name: "Renamed" })],
  );
  assert.deepEqual(
    projectSingleEvent(ev("file.create", { path: "board.md", heading: "My Board", sections: ["Backlog"] })),
    [ev("board.create", { name: "My Board", columns: ["Backlog"] })],
  );
});

Deno.test("projectEvents — unbatched temporal fallback merges adjacent card.md + row.toml within 2000ms", () => {
  // Within 2000ms (card.md then row.toml)
  const close: HistoryEvent[] = [
    ev("file.create", { path: "tickets/tk_9/card.md", heading: "Quick", bytes: 10 }, "2026-12-20T10:00:00.000Z", "dev1"),
    ev("record.create", { path: "tickets/tk_9/row.toml", fields: { column: "Todo" } }, "2026-12-20T10:00:01.500Z", "dev1"),
  ];
  assert.deepEqual(projectEvents(close), [
    ev("card.create", { id: "tk_9", column: "Todo", title: "Quick" }, "2026-12-20T10:00:00.000Z", "dev1"),
  ]);

  // Reverse order (row.toml then card.md)
  const reverse: HistoryEvent[] = [
    ev("record.create", { path: "tickets/tk_9/row.toml", fields: { column: "Todo" } }, "2026-12-20T10:00:00.000Z", "dev1"),
    ev("file.create", { path: "tickets/tk_9/card.md", heading: "Quick", bytes: 10 }, "2026-12-20T10:00:00.500Z", "dev1"),
  ];
  assert.deepEqual(projectEvents(reverse), [
    ev("card.create", { id: "tk_9", column: "Todo", title: "Quick" }, "2026-12-20T10:00:00.000Z", "dev1"),
  ]);

  // Beyond 2000ms -> not merged
  const far: HistoryEvent[] = [
    ev("file.create", { path: "tickets/tk_9/card.md", heading: "Quick", bytes: 10 }, "2026-12-20T10:00:00.000Z", "dev1"),
    ev("record.create", { path: "tickets/tk_9/row.toml", fields: { column: "Todo" } }, "2026-12-20T10:00:05.000Z", "dev1"),
  ];
  assert.equal(projectEvents(far).length, 2);

  // Different devices -> not merged
  const diffDev: HistoryEvent[] = [
    ev("file.create", { path: "tickets/tk_9/card.md", heading: "Quick", bytes: 10 }, "2026-12-20T10:00:00.000Z", "dev1"),
    ev("record.create", { path: "tickets/tk_9/row.toml", fields: { column: "Todo" } }, "2026-12-20T10:00:00.100Z", "dev2"),
  ];
  assert.equal(projectEvents(diffDev).length, 2);
});

Deno.test("projectEvents — mixed legacy + auto-captured timeline, interleaved batches, and unknown paths", () => {
  const legacyCreate = ev("card.create", { id: "tk_old", title: "Legacy", column: "Todo" }, "2026-12-20T09:00:00.000Z", "dev1");
  const authClaim = ev("auth.claim", {}, "2026-12-20T09:01:00.000Z", "dev1");
  const unknownFile = ev("file.create", { path: "notes/readme.txt", bytes: 5 }, "2026-12-20T09:05:00.000Z", "dev1");
  const orphanArchive = ev("file.delete", { path: "archive/tk_orphan/notes.txt" }, "2026-12-20T09:06:00.000Z", "dev1");

  const raw: HistoryEvent[] = [
    legacyCreate,
    authClaim,
    // Non-contiguous batch from dev1 interleaved with an event from dev2 sharing the same batch name "b1"
    ev("file.create", { path: "tickets/tk_new/card.md", batch: "b1", heading: "New Card", bytes: 20 }, "2026-12-20T09:02:00.000Z", "dev1"),
    ev("file.create", { path: "tickets/tk_other/comments/c1.md", batch: "b1", bytes: 5 }, "2026-12-20T09:02:01.000Z", "dev2"),
    ev("record.create", { path: "tickets/tk_new/row.toml", batch: "b1", fields: { column: "Doing" } }, "2026-12-20T09:02:02.000Z", "dev1"),
    unknownFile,
    orphanArchive,
  ];

  assert.deepEqual(projectEvents(raw), [
    legacyCreate,
    authClaim,
    ev("card.create", { id: "tk_new", column: "Doing", title: "New Card" }, "2026-12-20T09:02:00.000Z", "dev1"),
    ev("comment.add", { id: "tk_other", comment: "c1" }, "2026-12-20T09:02:01.000Z", "dev2"),
    unknownFile,
    orphanArchive,
  ]);
});
