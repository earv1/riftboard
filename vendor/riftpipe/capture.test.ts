import assert from "node:assert/strict";
import {
  CaptureCoalescer,
  diffSnapshots,
  extractBlobSnapshot,
  extractKvTomlSnapshot,
  extractMarkdownSnapshot,
  extractRecordSnapshot,
  extractSnapshot,
  globMatch,
  isExcludedCapturePath,
  KIND_FILE_CREATE,
  KIND_FILE_DELETE,
  KIND_FILE_UPDATE,
  KIND_RECORD_CREATE,
  KIND_RECORD_DELETE,
  KIND_RECORD_UPDATE,
  matchRule,
  MAX_FIELDS_PER_EVENT,
  MAX_FRONTMATTER_BYTES,
  MAX_HEADING_CHARS,
  MAX_KV_TOML_BYTES,
  MAX_LIST_ITEM_CHARS,
  MAX_LIST_ITEMS,
  MAX_VALUE_CHARS,
  type CaptureConfig,
  type CaptureRule,
} from "./capture.ts";

const enc = (s: string): Uint8Array => new TextEncoder().encode(s);

function sampleConfig(): CaptureConfig {
  return {
    rules: [
      { pattern: "items/private/*", format: "off" },
      { pattern: "items/*/row.toml", format: "record", ignore_fields: ["rank"] },
      {
        pattern: "items/*/doc.md",
        format: { markdown: { heading: true, sections: false, frontmatter: false } },
        settle_ms: 1500,
        max_wait_ms: 5000,
      },
      { pattern: "items/*/notes/*.md", format: "blob" },
      { pattern: "items/*/files/*", format: "blob" },
      { pattern: "index.md", format: { markdown: { heading: true, sections: true, frontmatter: false } } },
      { pattern: "meta.toml", format: "kv_toml" },
    ],
    context: { client: "web", clientVersion: "0.2.0" },
  };
}

Deno.test("globMatch — *, **, **/, ?, character classes, and escapes", () => {
  assert.equal(globMatch("tickets/*/row.toml", "tickets/tk_1/row.toml"), true);
  assert.equal(globMatch("tickets/*/row.toml", "tickets/a/b/row.toml"), false);
  assert.equal(globMatch("tickets/**/*.md", "tickets/card.md"), true);
  assert.equal(globMatch("tickets/**/*.md", "tickets/tk_1/comments/c1.md"), true);
  assert.equal(globMatch("a/**/b", "a/b"), true);
  assert.equal(globMatch("a/**/b", "a/x/y/b"), true);
  assert.equal(globMatch("a**b", "a/x/y/b"), true);
  assert.equal(globMatch("file?.txt", "file1.txt"), true);
  assert.equal(globMatch("file?.txt", "file/.txt"), false);
  assert.equal(globMatch("file[0-9].txt", "file7.txt"), true);
  assert.equal(globMatch("file[!0-9].txt", "filea.txt"), true);
  assert.equal(globMatch("file[!0-9].txt", "file7.txt"), false);
  assert.equal(globMatch("a\\*b.txt", "a*b.txt"), true);
  assert.equal(globMatch("a\\*b.txt", "axb.txt"), false);
});

Deno.test("isExcludedCapturePath and matchRule — hardcoded exclusions and off rules", () => {
  for (const p of [
    "",
    "a\\b",
    "/leading",
    "trailing/",
    "a//b",
    ".git/HEAD",
    ".riftpipe/config",
    "tickets/.hidden/row.toml",
    "events",
    "events/abc.jsonl",
    "proj/events",
    "proj/events/abc.jsonl",
    "data/log.wal",
  ]) {
    assert.equal(isExcludedCapturePath(p), true, `expected excluded: ${p}`);
  }
  assert.equal(isExcludedCapturePath("tickets/tk_1/row.toml"), false);
  assert.equal(isExcludedCapturePath("board.md"), false);

  const cfg = sampleConfig();
  assert.equal(matchRule(cfg, "items/private/secret.txt"), null);
  assert.equal(matchRule(cfg, "events/123.jsonl"), null);
  assert.equal(matchRule(cfg, "unknown/file.txt"), null);
  assert.equal(matchRule(cfg, "items/i1/row.toml")?.format, "record");
  assert.equal(matchRule(cfg, "meta.toml")?.format, "kv_toml");
});

Deno.test("record — create, update with ignore_fields, no-op drop, delete, truncation & cap", () => {
  const rule: CaptureRule = {
    pattern: "items/*/row.toml",
    format: "record",
    ignore_fields: ["rank"],
  };

  const snap1 = extractRecordSnapshot(enc('column = "Todo"\nrank = 1\ntitle = "Alpha"\n'));
  const created = diffSnapshots(null, snap1, rule, "", "items/i1/row.toml", undefined, { client: "cli" });
  assert.ok(created !== null);
  assert.equal(created.kind, KIND_RECORD_CREATE);
  assert.deepEqual(created.payload, { fields: { column: "Todo", title: "Alpha" } });
  assert.deepEqual(created.data, {
    client: "cli",
    path: "items/i1/row.toml",
    fields: { column: "Todo", title: "Alpha" },
  });

  // Ignored-field-only update is a no-op
  const snap2 = extractRecordSnapshot(enc('column = "Todo"\nrank = 99\ntitle = "Alpha"\n'));
  assert.equal(diffSnapshots(snap1, snap2, rule, "", "items/i1/row.toml", undefined, {}), null);

  // Real update: change column, add tag, remove title
  const snap3 = extractRecordSnapshot(enc('column = "Doing"\nrank = 99\ntag-bug = true\n'));
  const updated = diffSnapshots(snap2, snap3, rule, "", "items/i1/row.toml", "b1", { client: "cli" });
  assert.ok(updated !== null);
  assert.equal(updated.kind, KIND_RECORD_UPDATE);
  assert.equal(updated.batch, "b1");
  assert.deepEqual(updated.payload, {
    set: {
      column: { from: "Todo", to: "Doing" },
      "tag-bug": { to: true },
    },
    removed: {
      title: "Alpha",
    },
  });

  // Delete
  const deleted = diffSnapshots(snap3, null, rule, "", "items/i1/row.toml", undefined, {});
  assert.ok(deleted !== null);
  assert.equal(deleted.kind, KIND_RECORD_DELETE);
  assert.deepEqual(deleted.payload, { fields: { column: "Doing", "tag-bug": true } });

  // Truncation respects Unicode scalar values (emoji = 1 scalar, not 2 UTF-16 units)
  const longEmoji = "🚀".repeat(MAX_VALUE_CHARS + 10);
  const truncSnap = extractRecordSnapshot(enc(`note = "${longEmoji}"\n`));
  assert.equal(Array.from(String(truncSnap.fields.get("note"))).length, MAX_VALUE_CHARS);

  // Cap at MAX_FIELDS_PER_EVENT
  const manyLines = Array.from({ length: MAX_FIELDS_PER_EVENT + 15 }, (_, i) => `k${String(i).padStart(3, "0")} = ${i}`).join("\n");
  const capped = diffSnapshots(null, extractRecordSnapshot(enc(manyLines)), rule, "", "items/i1/row.toml", undefined, {});
  assert.ok(capped !== null);
  assert.equal(Object.keys(capped.payload.fields as Record<string, unknown>).length, MAX_FIELDS_PER_EVENT);
});

Deno.test("kv_toml — quotes, comments, numeric underscores, table stop, and 8 KiB cap", () => {
  const toml = [
    "# top comment",
    'name = "Roadmap" # inline comment',
    "literal = 'C:\\path\\#not-comment'",
    "count = 1_000",
    "ratio = 3.14_15",
    "enabled = true",
    "[nested]",
    'name = "ShouldNotOverwrite"',
  ].join("\n");

  const snap = extractKvTomlSnapshot(enc(toml));
  assert.equal(snap.fields.get("name"), "Roadmap");
  assert.equal(snap.fields.get("literal"), "C:\\path\\#not-comment");
  assert.equal(snap.fields.get("count"), 1000);
  assert.equal(snap.fields.get("ratio"), 3.1415);
  assert.equal(snap.fields.get("enabled"), true);

  // Exceeding MAX_KV_TOML_BYTES returns empty snapshot
  const oversized = enc(`name = "${"a".repeat(MAX_KV_TOML_BYTES)}"\n`);
  const emptySnap = extractKvTomlSnapshot(oversized);
  assert.equal(emptySnap.fields.size, 0);
});

Deno.test("markdown — heading, sections, frontmatter, fenced code blocks, and bodyChanged isolation", () => {
  const opts = { heading: true, sections: true, frontmatter: true };
  const rule: CaptureRule = { pattern: "doc.md", format: { markdown: opts } };

  const md1 = [
    "\uFEFF---",
    "status: open # trailing comment",
    "priority: 2",
    "empty_val: ~",
    "  nested: ignored",
    "---",
    "# Main Title ##",
    "",
    "## Todo",
    "",
    "```markdown",
    "# Fake H1 inside fence",
    "## Fake H2 inside fence",
    "```",
    "",
    "~~~",
    "## Fake H2 inside tilde fence",
    "~~~",
    "",
    "## Done",
    "Body line 1",
  ].join("\n");

  const s1 = extractMarkdownSnapshot(enc(md1), opts);
  assert.equal(s1.heading, "Main Title");
  assert.deepEqual(s1.sections, ["Todo", "Done"]);
  assert.equal(s1.frontmatter.get("status"), "open");
  assert.equal(s1.frontmatter.get("priority"), 2);
  assert.equal(s1.frontmatter.get("empty_val"), null);
  assert.equal(s1.frontmatter.has("nested"), false);

  // Heading-only change (plus blank line change after heading) does NOT set bodyChanged
  const md2 = md1.replace("# Main Title ##\n\n", "# Renamed Title\n");
  const s2 = extractMarkdownSnapshot(enc(md2), opts);
  const evHeading = diffSnapshots(s1, s2, rule, "", "doc.md", undefined, {});
  assert.ok(evHeading !== null);
  assert.equal(evHeading.kind, KIND_FILE_UPDATE);
  assert.deepEqual(evHeading.payload, { heading: { from: "Main Title", to: "Renamed Title" } });

  // Body-only change sets bodyChanged: true without heading/sections
  const md3 = md2.replace("Body line 1", "Body line 2");
  const s3 = extractMarkdownSnapshot(enc(md3), opts);
  const evBody = diffSnapshots(s2, s3, rule, "", "doc.md", undefined, {});
  assert.ok(evBody !== null);
  assert.deepEqual(evBody.payload, { bodyChanged: true });

  // Section-only change does NOT set bodyChanged
  const md4 = md3.replace("## Todo", "## Backlog");
  const s4 = extractMarkdownSnapshot(enc(md4), opts);
  const evSec = diffSnapshots(s3, s4, rule, "", "doc.md", undefined, {});
  assert.ok(evSec !== null);
  assert.deepEqual(evSec.payload, { sections: { from: ["Todo", "Done"], to: ["Backlog", "Done"] } });

  // Delete emits heading and sections
  const evDel = diffSnapshots(s4, null, rule, "", "doc.md", undefined, {});
  assert.ok(evDel !== null);
  assert.equal(evDel.kind, KIND_FILE_DELETE);
  assert.deepEqual(evDel.payload, { heading: "Renamed Title", sections: ["Backlog", "Done"] });

  // Oversized frontmatter (> 8 KiB) yields empty frontmatter but still parses body
  const hugeFm = `---\nbig: "${"x".repeat(MAX_FRONTMATTER_BYTES + 10)}"\n---\n# Still Parsed\n`;
  const sHuge = extractMarkdownSnapshot(enc(hugeFm), opts);
  assert.equal(sHuge.frontmatter.size, 0);
  assert.equal(sHuge.heading, "Still Parsed");

  // Long heading truncated to MAX_HEADING_CHARS
  const longH = extractMarkdownSnapshot(enc(`# ${"h".repeat(MAX_HEADING_CHARS + 50)}\n`), { heading: true });
  assert.equal(longH.heading?.length, MAX_HEADING_CHARS);
});

Deno.test("markdown — list_items extraction, fencing, bodyChanged isolation, and caps", () => {
  const opts = { heading: true, sections: false, list_items: true, frontmatter: false };
  const rule: CaptureRule = { pattern: "board.md", format: { markdown: opts } };

  const doc1 = [
    "# Board",
    "",
    "- Todo",
    "* Doing",
    "  - nested sub-bullet",
    "\t* tabbed sub-bullet",
    "-   ",
    "",
    "```md",
    "- fenced bullet",
    "* fenced star",
    "```",
    "",
    "- Done",
  ].join("\n") + "\n";

  const s1 = extractMarkdownSnapshot(enc(doc1), opts);
  assert.equal(s1.heading, "Board");
  assert.deepEqual(s1.list_items, ["Todo", "Doing", "Done"]);

  // Create emits listItems
  const created = diffSnapshots(null, s1, rule, "", "board.md", undefined, {});
  assert.ok(created !== null);
  assert.equal(created.kind, KIND_FILE_CREATE);
  assert.deepEqual(created.payload, { bytes: enc(doc1).byteLength, heading: "Board", listItems: ["Todo", "Doing", "Done"] });

  // List-only change emits listItems diff without bodyChanged
  const doc2 = doc1.replace("* Doing", "* In Progress") + "- Archived\n";
  const s2 = extractMarkdownSnapshot(enc(doc2), opts);
  const updList = diffSnapshots(s1, s2, rule, "", "board.md", undefined, {});
  assert.ok(updList !== null);
  assert.equal(updList.kind, KIND_FILE_UPDATE);
  assert.deepEqual(updList.payload, {
    listItems: { from: ["Todo", "Doing", "Done"], to: ["Todo", "In Progress", "Done", "Archived"] },
  });

  // Editing an indented sub-bullet sets bodyChanged without touching listItems
  const doc3 = doc2.replace("  - nested sub-bullet", "  - edited nested sub-bullet");
  const s3 = extractMarkdownSnapshot(enc(doc3), opts);
  const updSub = diffSnapshots(s2, s3, rule, "", "board.md", undefined, {});
  assert.ok(updSub !== null);
  assert.equal(updSub.kind, KIND_FILE_UPDATE);
  assert.deepEqual(updSub.payload, { bodyChanged: true });

  // Delete carries last-known listItems
  const deleted = diffSnapshots(s3, null, rule, "", "board.md", undefined, {});
  assert.ok(deleted !== null);
  assert.equal(deleted.kind, KIND_FILE_DELETE);
  assert.deepEqual(deleted.payload, { heading: "Board", listItems: ["Todo", "In Progress", "Done", "Archived"] });

  // Caps enforcement: MAX_LIST_ITEMS and MAX_LIST_ITEM_CHARS
  const manyLines: string[] = [];
  for (let i = 0; i < MAX_LIST_ITEMS + 20; i++) {
    manyLines.push(`- i${i}_${"é".repeat(MAX_LIST_ITEM_CHARS + 10)}`);
  }
  const capped = extractMarkdownSnapshot(enc(manyLines.join("\n") + "\n"), { list_items: true });
  assert.equal(capped.list_items.length, MAX_LIST_ITEMS);
  assert.ok(capped.list_items.every((item) => Array.from(item).length === MAX_LIST_ITEM_CHARS));
});

Deno.test("blob — create, identical-bytes no-op, update, and delete", () => {
  const rule: CaptureRule = { pattern: "files/*", format: "blob" };
  const b1 = extractBlobSnapshot(enc("hello"));
  const b1Same = extractBlobSnapshot(enc("hello"));
  const b2 = extractBlobSnapshot(enc("hello world"));

  const created = diffSnapshots(null, b1, rule, "", "files/a.bin", undefined, {});
  assert.equal(created?.kind, KIND_FILE_CREATE);
  assert.deepEqual(created?.payload, { bytes: 5 });

  assert.equal(diffSnapshots(b1, b1Same, rule, "", "files/a.bin", undefined, {}), null);

  const updated = diffSnapshots(b1, b2, rule, "", "files/a.bin", undefined, {});
  assert.equal(updated?.kind, KIND_FILE_UPDATE);
  assert.deepEqual(updated?.payload, { bytes: 11, changed: true });

  const deleted = diffSnapshots(b2, null, rule, "", "files/a.bin", undefined, {});
  assert.equal(deleted?.kind, KIND_FILE_DELETE);
  assert.deepEqual(deleted?.payload, {});
});

Deno.test("CaptureCoalescer — settle_ms coalescing, max_wait_ms cap, cancel-on-delete, and nested batches", () => {
  const cfg = sampleConfig();
  const c = new CaptureCoalescer();

  // Immediate emit when settle_ms == 0
  const a1 = c.recordWrite(cfg, "s1", "", "items/i1/row.toml", null, enc('column = "Todo"\n'), 1000);
  assert.equal(a1.action, "emit_now");
  if (a1.action === "emit_now") {
    assert.equal(a1.event.kind, KIND_RECORD_CREATE);
    assert.equal(a1.event.data.client, "web");
  }

  // Coalesced markdown writes (settle_ms = 1500, max_wait_ms = 5000)
  const w1 = c.recordWrite(cfg, "s1", "", "items/i1/doc.md", enc("# A\nbody 1\n"), enc("# A\nbody 2\n"), 1000);
  assert.deepEqual(w1, { action: "schedule_wake", dueMs: 2500 });
  assert.equal(c.pendingLen(), 1);
  assert.equal(c.nextDueMs("s1"), 2500);

  // Subsequent writes push dueMs forward until capped by firstMs + max_wait_ms (6000)
  const w2 = c.recordWrite(cfg, "s1", "", "items/i1/doc.md", enc("# A\nbody 2\n"), enc("# B\nbody 3\n"), 2000);
  assert.deepEqual(w2, { action: "schedule_wake", dueMs: 3500 });
  const w3 = c.recordWrite(cfg, "s1", "", "items/i1/doc.md", enc("# B\nbody 3\n"), enc("# B\nbody 4\n"), 5500);
  assert.deepEqual(w3, { action: "schedule_wake", dueMs: 6000 });

  assert.deepEqual(c.pollDue("s1", 5999), []);
  const flushed = c.pollDue("s1", 6000);
  assert.equal(flushed.length, 1);
  assert.equal(flushed[0].kind, KIND_FILE_UPDATE);
  assert.deepEqual(flushed[0].payload, { heading: { from: "A", to: "B" }, bodyChanged: true });
  assert.equal(c.pendingLen(), 0);

  // Create then delete within settle_ms cancels cleanly
  const wc = c.recordWrite(cfg, "s1", "", "items/i2/doc.md", null, enc("# Temp\n"), 7000);
  assert.equal(wc.action, "schedule_wake");
  const wd = c.recordDelete(cfg, "s1", "", "items/i2/doc.md", enc("# Temp\n"), 7200);
  assert.deepEqual(wd, { action: "none" });
  assert.equal(c.pendingLen(), 0);

  // Re-entrant nested batching
  const outer = c.beginBatch("s1");
  const inner = c.beginBatch("s1");
  assert.equal(inner, outer);
  assert.deepEqual(
    c.recordWrite(cfg, "s1", "", "items/i3/doc.md", null, enc("# Batched\n"), 8000),
    { action: "none" },
  );
  assert.deepEqual(
    c.recordWrite(cfg, "s1", "", "items/i3/row.toml", null, enc('column = "Todo"\n'), 8000),
    { action: "none" },
  );
  assert.deepEqual(c.endBatch("s1", inner), []);
  const batchEvents = c.endBatch("s1", outer);
  assert.equal(batchEvents.length, 2);
  assert.equal(batchEvents[0].batch, outer);
  assert.equal(batchEvents[1].batch, outer);
  assert.equal(batchEvents[0].data.batch, outer);
  assert.equal(batchEvents[1].data.batch, outer);

  // Reserved fields in context cannot overwrite ts/device/kind/path/batch/payload
  const reservedCfg: CaptureConfig = {
    rules: [{ pattern: "meta.toml", format: "kv_toml" }],
    context: { ts: "bad", device: "bad", kind: "bad", path: "bad", fields: "bad", author: "alice" },
  };
  const evRes = c.recordWrite(reservedCfg, "s1", "", "meta.toml", null, enc('name = "X"\n'), 9000);
  assert.equal(evRes.action, "emit_now");
  if (evRes.action === "emit_now") {
    assert.deepEqual(evRes.event.data, {
      author: "alice",
      path: "meta.toml",
      fields: { name: "X" },
    });
  }
  assert.equal(extractSnapshot(enc("x"), "off"), null);
});
