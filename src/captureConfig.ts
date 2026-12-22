// Canonical `RIFTBOARD_CAPTURE` ruleset shared by Web (WASM `configureAutoCapture`)
// and CLI (`cli/capturedFs.ts`). Kept in exact parity with `crates/riftboard-core/src/capture.rs`.
import type {
  CaptureConfig,
  CaptureFormat,
  CaptureRule,
  CaptureValue,
  MarkdownOptions,
} from "../vendor/riftpipe/capture.ts";

export type {
  CaptureConfig,
  CaptureFormat,
  CaptureRule,
  CaptureValue,
  MarkdownOptions,
};

// Default trailing settle window (ms) for `tickets/*/card.md` in Web live-typing.
export const CARD_SETTLE_MS = 1500;
// Default upper bound (ms) before continuously-edited `tickets/*/card.md` flushes anyway.
export const CARD_MAX_WAIT_MS = 5000;

// Build the canonical 10-rule `RIFTBOARD_CAPTURE` configuration.
// - `cardSettleMs` / `cardMaxWaitMs`: settle window for `tickets/*/card.md`
//   (`1500` / `5000` in Web live-typing; `0` / `0` in CLI one-shot commands).
// - `context`: per-writer provenance fields merged into every captured event.
export function riftboardCaptureConfig(opts?: {
  cardSettleMs?: number;
  cardMaxWaitMs?: number;
  context?: Record<string, CaptureValue>;
}): CaptureConfig {
  const cardSettleMs = opts?.cardSettleMs ?? CARD_SETTLE_MS;
  const cardMaxWaitMs = opts?.cardMaxWaitMs ?? CARD_MAX_WAIT_MS;
  const config: CaptureConfig = {
    rules: [
      { pattern: "tickets/*/row.toml", format: "record", ignore_fields: ["position"], settle_ms: 0, max_wait_ms: 0 },
      { pattern: "archive/*/row.toml", format: "record", ignore_fields: ["position"], settle_ms: 0, max_wait_ms: 0 },
      {
        pattern: "tickets/*/card.md",
        format: { markdown: { heading: true, sections: false, list_items: false, frontmatter: false } },
        settle_ms: cardSettleMs,
        max_wait_ms: cardMaxWaitMs,
      },
      {
        pattern: "archive/*/card.md",
        format: { markdown: { heading: true, sections: false, list_items: false, frontmatter: false } },
        settle_ms: 0,
        max_wait_ms: 0,
      },
      { pattern: "tickets/*/comments/*.md", format: "blob", settle_ms: 0, max_wait_ms: 0 },
      { pattern: "tickets/*/attachments/*", format: "blob", settle_ms: 0, max_wait_ms: 0 },
      { pattern: "archive/*/comments/*.md", format: "blob", settle_ms: 0, max_wait_ms: 0 },
      { pattern: "archive/*/attachments/*", format: "blob", settle_ms: 0, max_wait_ms: 0 },
      {
        pattern: "board.md",
        format: { markdown: { heading: true, sections: true, list_items: true, frontmatter: false } },
        settle_ms: 0,
        max_wait_ms: 0,
      },
      { pattern: "riftpipe-board.toml", format: "kv_toml", settle_ms: 0, max_wait_ms: 0 },
    ],
  };
  if (opts?.context) {
    config.context = opts.context;
  }
  return config;
}
