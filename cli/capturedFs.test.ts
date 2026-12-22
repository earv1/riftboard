import assert from "node:assert/strict";
import type { BoardFs } from "../src/boardCore.ts";
import type { CaptureConfig } from "../vendor/riftpipe/capture.ts";
import { capturedFs } from "./capturedFs.ts";

const dec = (b: Uint8Array): string => new TextDecoder().decode(b);
const enc = (s: string): Uint8Array => new TextEncoder().encode(s);

function memoryFs(opts?: { failWriteOn?: string }): BoardFs & { files: Map<string, Uint8Array>; readBytesCalls: string[] } {
  const files = new Map<string, Uint8Array>();
  const readBytesCalls: string[] = [];
  return {
    files,
    readBytesCalls,
    async read(p) {
      const b = files.get(p);
      return b === undefined ? null : dec(b);
    },
    async readBytes(p) {
      readBytesCalls.push(p);
      return files.get(p) ?? null;
    },
    async write(p, c) {
      if (opts?.failWriteOn === p) throw new Error(`simulated write error on ${p}`);
      files.set(p, enc(c));
    },
    async writeBytes(p, data) {
      if (opts?.failWriteOn === p) return false;
      files.set(p, new Uint8Array(data));
      return true;
    },
    async remove(p) {
      return files.delete(p);
    },
    async list(_p) {
      return [...files.keys()].sort();
    },
    async isDeleted(_p) {
      return false;
    },
    async isFile(p) {
      return files.has(p);
    },
  };
}

const TEST_CONFIG: CaptureConfig = {
  rules: [
    { pattern: "tickets/*/row.toml", format: "record", ignore_fields: ["position"] },
    { pattern: "tickets/*/card.md", format: { markdown: { heading: true, sections: false, frontmatter: false } } },
    { pattern: "tickets/*/comments/*.md", format: "blob" },
    { pattern: "tickets/*/attachments/*", format: "blob" },
    { pattern: "board.md", format: { markdown: { heading: true, sections: true, frontmatter: false } } },
    { pattern: "riftpipe-board.toml", format: "kv_toml" },
  ],
  context: { author: "agent", client: "cli", clientVersion: "0.2.5" },
};

Deno.test("capturedFs — single write, ignore_fields no-op, writeBytes, and delete", async () => {
  const inner = memoryFs();
  const logged: { kind: string; data: Record<string, unknown>; project: string }[] = [];
  const fs = capturedFs(inner, {
    project: "",
    config: TEST_CONFIG,
    logEvent: async (kind, data, project) => {
      logged.push({ kind, data, project });
    },
  });

  // Create row.toml (position ignored)
  await fs.write("tickets/tk_1/row.toml", 'column = "Todo"\nposition = 100\n');
  assert.equal(logged.length, 1);
  assert.equal(logged[0].kind, "record.create");
  assert.deepEqual(logged[0].data, {
    author: "agent",
    client: "cli",
    clientVersion: "0.2.5",
    path: "tickets/tk_1/row.toml",
    fields: { column: "Todo" },
  });

  // position-only update is a no-op
  await fs.write("tickets/tk_1/row.toml", 'column = "Todo"\nposition = 200\n');
  assert.equal(logged.length, 1);

  // column update emits record.update
  await fs.write("tickets/tk_1/row.toml", 'column = "Doing"\nposition = 200\n');
  assert.equal(logged.length, 2);
  assert.equal(logged[1].kind, "record.update");
  assert.deepEqual(logged[1].data.set, { column: { from: "Todo", to: "Doing" } });

  // writeBytes create + identical-bytes no-op + update
  assert.equal(await fs.writeBytes("tickets/tk_1/attachments/a.png", new Uint8Array([1, 2, 3])), true);
  assert.equal(logged.length, 3);
  assert.equal(logged[2].kind, "file.create");
  assert.equal(logged[2].data.bytes, 3);

  assert.equal(await fs.writeBytes("tickets/tk_1/attachments/a.png", new Uint8Array([1, 2, 3])), true);
  assert.equal(logged.length, 3);

  assert.equal(await fs.writeBytes("tickets/tk_1/attachments/a.png", new Uint8Array([1, 2, 3, 4])), true);
  assert.equal(logged.length, 4);
  assert.equal(logged[3].kind, "file.update");
  assert.equal(logged[3].data.bytes, 4);
  assert.equal(logged[3].data.changed, true);

  // remove existing emits delete; remove missing emits nothing
  assert.equal(await fs.remove("tickets/tk_1/row.toml"), true);
  assert.equal(logged.length, 5);
  assert.equal(logged[4].kind, "record.delete");
  assert.deepEqual(logged[4].data.fields, { column: "Doing" });

  assert.equal(await fs.remove("tickets/tk_1/row.toml"), false);
  assert.equal(logged.length, 5);
});

Deno.test("capturedFs — withBatch groups writes and still flushes partial writes on error", async () => {
  const inner = memoryFs({ failWriteOn: "tickets/tk_err/row.toml" });
  const logged: { kind: string; data: Record<string, unknown>; project: string }[] = [];
  const fs = capturedFs(inner, {
    project: "p1",
    config: TEST_CONFIG,
    logEvent: async (kind, data, project) => {
      logged.push({ kind, data, project });
    },
  });

  // Normal batch (including nested withBatch)
  await fs.withBatch(async () => {
    await fs.write("tickets/tk_1/card.md", "# Hello\n\nBody\n");
    await fs.withBatch(async () => {
      await fs.write("tickets/tk_1/row.toml", 'column = "Todo"\n');
    });
    // Not flushed until outer batch closes
    assert.equal(logged.length, 0);
  });

  assert.equal(logged.length, 2);
  assert.equal(logged[0].project, "p1");
  assert.equal(logged[0].kind, "file.create");
  assert.equal(logged[1].kind, "record.create");
  assert.ok(typeof logged[0].data.batch === "string");
  assert.equal(logged[0].data.batch, logged[1].data.batch);

  // Error mid-batch: card.md succeeded before row.toml threw — card.md must still flush
  await assert.rejects(
    () =>
      fs.withBatch(async () => {
        await fs.write("tickets/tk_err/card.md", "# Partial\n");
        await fs.write("tickets/tk_err/row.toml", 'column = "Todo"\n');
      }),
    /simulated write error/,
  );

  assert.equal(logged.length, 3);
  assert.equal(logged[2].kind, "file.create");
  assert.equal(logged[2].data.path, "tickets/tk_err/card.md");
  assert.ok(typeof logged[2].data.batch === "string");
  assert.notEqual(logged[2].data.batch, logged[0].data.batch);
});

Deno.test("capturedFs — excluded/unmatched paths never emit or pre-read, and flushCapture flushes settled writes", async () => {
  const inner = memoryFs();
  const logged: { kind: string; data: Record<string, unknown>; project: string }[] = [];
  const cfg: CaptureConfig = {
    rules: [
      {
        pattern: "tickets/*/card.md",
        format: { markdown: { heading: true } },
        settle_ms: 1500,
        max_wait_ms: 5000,
      },
    ],
    context: { client: "cli" },
  };
  let clock = 1000;
  const fs = capturedFs(inner, {
    project: "",
    config: cfg,
    logEvent: async (kind, data, project) => {
      logged.push({ kind, data, project });
    },
    nowMs: () => clock,
  });

  // Excluded and unmatched paths
  await fs.write("events/dev1.jsonl", '{"ts":"t"}\n');
  await fs.write(".hidden", "secret");
  await fs.write("unmatched.txt", "hello");
  assert.equal(logged.length, 0);
  assert.deepEqual(inner.readBytesCalls, []);

  // Settled write waits until flushCapture()
  await fs.write("tickets/tk_1/card.md", "# First\n");
  clock = 1500;
  await fs.write("tickets/tk_1/card.md", "# Second\n");
  assert.equal(logged.length, 0);

  await fs.flushCapture();
  assert.equal(logged.length, 1);
  assert.equal(logged[0].kind, "file.create");
  assert.equal(logged[0].data.heading, "Second");
});
