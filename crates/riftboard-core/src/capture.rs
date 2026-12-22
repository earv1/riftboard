//! Canonical `RIFTBOARD_CAPTURE` ruleset shared by native Rust writers (`riftboard-tui`).
//!
//! Kept in exact parity with `src/captureConfig.ts` (10 rules, same glob patterns,
//! `ignore_fields`, and markdown extraction options).

use std::collections::BTreeMap;

use riftpipe_core::sync::capture::{
    CaptureConfig, CaptureFormat, CaptureRule, CaptureValue, MarkdownOptions,
};

/// Build the canonical 10-rule `RIFTBOARD_CAPTURE` configuration.
///
/// - `card_settle_ms` / `card_max_wait_ms`: trailing settle window for `tickets/*/card.md`
///   (`1500` / `5000` in Web live-typing; `0` / `0` in CLI and TUI).
/// - `context`: per-writer provenance fields merged into every captured event.
pub fn riftboard_capture_config(
    card_settle_ms: u64,
    card_max_wait_ms: u64,
    context: BTreeMap<String, CaptureValue>,
) -> CaptureConfig {
    let card_md = CaptureFormat::Markdown(MarkdownOptions {
        heading: true,
        sections: false,
        list_items: false,
        frontmatter: false,
    });
    let board_md = CaptureFormat::Markdown(MarkdownOptions {
        heading: true,
        sections: true,
        list_items: true,
        frontmatter: false,
    });
    let ignore_pos = vec!["position".to_string()];

    CaptureConfig {
        rules: vec![
            CaptureRule {
                pattern: "tickets/*/row.toml".to_string(),
                format: CaptureFormat::Record,
                ignore_fields: ignore_pos.clone(),
                settle_ms: 0,
                max_wait_ms: 0,
            },
            CaptureRule {
                pattern: "archive/*/row.toml".to_string(),
                format: CaptureFormat::Record,
                ignore_fields: ignore_pos,
                settle_ms: 0,
                max_wait_ms: 0,
            },
            CaptureRule {
                pattern: "tickets/*/card.md".to_string(),
                format: card_md.clone(),
                ignore_fields: Vec::new(),
                settle_ms: card_settle_ms,
                max_wait_ms: card_max_wait_ms,
            },
            CaptureRule {
                pattern: "archive/*/card.md".to_string(),
                format: card_md,
                ignore_fields: Vec::new(),
                settle_ms: 0,
                max_wait_ms: 0,
            },
            CaptureRule {
                pattern: "tickets/*/comments/*.md".to_string(),
                format: CaptureFormat::Blob,
                ignore_fields: Vec::new(),
                settle_ms: 0,
                max_wait_ms: 0,
            },
            CaptureRule {
                pattern: "tickets/*/attachments/*".to_string(),
                format: CaptureFormat::Blob,
                ignore_fields: Vec::new(),
                settle_ms: 0,
                max_wait_ms: 0,
            },
            CaptureRule {
                pattern: "archive/*/comments/*.md".to_string(),
                format: CaptureFormat::Blob,
                ignore_fields: Vec::new(),
                settle_ms: 0,
                max_wait_ms: 0,
            },
            CaptureRule {
                pattern: "archive/*/attachments/*".to_string(),
                format: CaptureFormat::Blob,
                ignore_fields: Vec::new(),
                settle_ms: 0,
                max_wait_ms: 0,
            },
            CaptureRule {
                pattern: "board.md".to_string(),
                format: board_md,
                ignore_fields: Vec::new(),
                settle_ms: 0,
                max_wait_ms: 0,
            },
            CaptureRule {
                pattern: "riftpipe-board.toml".to_string(),
                format: CaptureFormat::KvToml,
                ignore_fields: Vec::new(),
                settle_ms: 0,
                max_wait_ms: 0,
            },
        ],
        context,
    }
}

/// Build the TUI auto-capture config (`settle_ms = 0`, `max_wait_ms = 0`, with TUI provenance).
pub fn tui_capture_config(author: &str, client_version: &str) -> CaptureConfig {
    let mut ctx = BTreeMap::new();
    if !author.is_empty() {
        ctx.insert("author".to_string(), CaptureValue::Str(author.to_string()));
    }
    ctx.insert("client".to_string(), CaptureValue::Str("tui".to_string()));
    ctx.insert(
        "clientVersion".to_string(),
        CaptureValue::Str(client_version.to_string()),
    );
    riftboard_capture_config(0, 0, ctx)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_ruleset_matches_all_ten_patterns_and_excludes_non_board_paths() {
        let cfg = riftboard_capture_config(1500, 5000, BTreeMap::new());
        assert_eq!(cfg.rules.len(), 10);

        let r_row = cfg.match_rule("tickets/tk_1/row.toml").unwrap();
        assert_eq!(r_row.format, CaptureFormat::Record);
        assert_eq!(r_row.ignore_fields, vec!["position".to_string()]);
        assert_eq!(r_row.settle_ms, 0);

        let r_arch_row = cfg.match_rule("archive/tk_1/row.toml").unwrap();
        assert_eq!(r_arch_row.format, CaptureFormat::Record);
        assert_eq!(r_arch_row.ignore_fields, vec!["position".to_string()]);

        let r_card = cfg.match_rule("tickets/tk_1/card.md").unwrap();
        assert_eq!(
            r_card.format,
            CaptureFormat::Markdown(MarkdownOptions {
                heading: true,
                sections: false,
                list_items: false,
                frontmatter: false,
            })
        );
        assert_eq!(r_card.settle_ms, 1500);
        assert_eq!(r_card.max_wait_ms, 5000);

        let r_arch_card = cfg.match_rule("archive/tk_1/card.md").unwrap();
        assert_eq!(r_arch_card.settle_ms, 0);
        assert_eq!(r_arch_card.max_wait_ms, 0);

        assert_eq!(
            cfg.match_rule("tickets/tk_1/comments/2026-01-01.md")
                .unwrap()
                .format,
            CaptureFormat::Blob
        );
        assert_eq!(
            cfg.match_rule("tickets/tk_1/attachments/img.png")
                .unwrap()
                .format,
            CaptureFormat::Blob
        );
        assert_eq!(
            cfg.match_rule("archive/tk_1/comments/2026-01-01.md")
                .unwrap()
                .format,
            CaptureFormat::Blob
        );
        assert_eq!(
            cfg.match_rule("archive/tk_1/attachments/img.png")
                .unwrap()
                .format,
            CaptureFormat::Blob
        );
        assert_eq!(
            cfg.match_rule("board.md").unwrap().format,
            CaptureFormat::Markdown(MarkdownOptions {
                heading: true,
                sections: true,
                list_items: true,
                frontmatter: false,
            })
        );
        assert_eq!(
            cfg.match_rule("riftpipe-board.toml").unwrap().format,
            CaptureFormat::KvToml
        );

        // Excluded / unmatched paths.
        assert!(cfg.match_rule("tickets/tk_1/meta.toml").is_none());
        assert!(cfg.match_rule("events/abc.jsonl").is_none());
        assert!(cfg.match_rule(".git/HEAD").is_none());
        assert!(cfg.match_rule("tickets/tk_1/notes.txt").is_none());
    }

    #[test]
    fn tui_capture_config_sets_immediate_flush_and_provenance() {
        let cfg = tui_capture_config("alice", "0.2.5");
        assert_eq!(cfg.match_rule("tickets/tk_1/card.md").unwrap().settle_ms, 0);
        assert_eq!(
            cfg.match_rule("tickets/tk_1/card.md").unwrap().max_wait_ms,
            0
        );
        assert_eq!(
            cfg.context.get("author"),
            Some(&CaptureValue::Str("alice".to_string()))
        );
        assert_eq!(
            cfg.context.get("client"),
            Some(&CaptureValue::Str("tui".to_string()))
        );
        assert_eq!(
            cfg.context.get("clientVersion"),
            Some(&CaptureValue::Str("0.2.5".to_string()))
        );
    }
}
