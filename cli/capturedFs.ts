// Auto-capturing BoardFs wrapper for the riftboard CLI: intercepts local writes and deletes,
// diffs compact snapshots via vendor/riftpipe/capture.ts, and persists emitted events via logEvent.
import type { BoardFs } from "../src/boardCore.ts";
import {
  CaptureCoalescer,
  matchRule,
  type CaptureConfig,
  type CapturedEvent,
} from "../vendor/riftpipe/capture.ts";

const UTF8_ENCODER = new TextEncoder();

export interface CapturedBoardFs extends BoardFs {
  /** Group multi-file mutations under a single batch token; flushes buffered events on exit
   *  (including if `fn` throws after partial writes). */
  withBatch<T>(fn: () => Promise<T>): Promise<T>;
  /** Flush any pending settled/unsettled captured events for this board. */
  flushCapture(): Promise<void>;
}

export interface CapturedFsOptions {
  project: string;
  config: CaptureConfig;
  logEvent: (kind: string, data: Record<string, unknown>, project: string) => Promise<void>;
  nowMs?: () => number;
}

/** Wrap a {@link BoardFs} (e.g. {@link DiskFs}) with pure-TS auto-capture.
 *  Reads and listings pass straight through; writes and deletes pre-read existing bytes when a
 *  rule matches and emit captured events only after the underlying mutation succeeds. */
export function capturedFs(inner: BoardFs, opts: CapturedFsOptions): CapturedBoardFs {
  const coalescer = new CaptureCoalescer();
  const scope = opts.project;
  const nowMs = opts.nowMs ?? (() => Date.now());

  const emit = async (ev: CapturedEvent): Promise<void> => {
    await opts.logEvent(ev.kind, ev.data, opts.project);
  };

  return {
    read: (p) => inner.read(p),
    readBytes: (p) => inner.readBytes(p),
    list: (p) => inner.list(p),
    isDeleted: (p) => inner.isDeleted(p),
    isFile: (p) => inner.isFile(p),

    async write(p, content) {
      const matched = matchRule(opts.config, p) !== null;
      const beforeBytes = matched ? await inner.readBytes(p) : null;
      await inner.write(p, content);
      if (!matched) return;
      const afterBytes = UTF8_ENCODER.encode(content);
      const action = coalescer.recordWrite(
        opts.config,
        scope,
        opts.project,
        p,
        beforeBytes,
        afterBytes,
        nowMs(),
      );
      if (action.action === "emit_now") await emit(action.event);
    },

    async writeBytes(p, data) {
      const matched = matchRule(opts.config, p) !== null;
      const beforeBytes = matched ? await inner.readBytes(p) : null;
      const ok = await inner.writeBytes(p, data);
      if (!matched || !ok) return ok;
      const action = coalescer.recordWrite(
        opts.config,
        scope,
        opts.project,
        p,
        beforeBytes,
        data,
        nowMs(),
      );
      if (action.action === "emit_now") await emit(action.event);
      return ok;
    },

    async remove(p) {
      const matched = matchRule(opts.config, p) !== null;
      const beforeBytes = matched ? await inner.readBytes(p) : null;
      const removed = await inner.remove(p);
      if (!matched || !removed) return removed;
      const action = coalescer.recordDelete(
        opts.config,
        scope,
        opts.project,
        p,
        beforeBytes,
        nowMs(),
      );
      if (action.action === "emit_now") await emit(action.event);
      return removed;
    },

    async withBatch<T>(fn: () => Promise<T>): Promise<T> {
      const token = coalescer.beginBatch(scope);
      try {
        return await fn();
      } finally {
        const events = coalescer.endBatch(scope, token);
        for (const ev of events) await emit(ev);
      }
    },

    async flushCapture() {
      const events = coalescer.flushScope(scope);
      for (const ev of events) await emit(ev);
    },
  };
}
