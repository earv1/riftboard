//! Non-TTY `riftboard-tui decisions [--json]` subcommand implementation.
//!
//! Reads open decisions and questions strictly from `<board>/decisions/<dc_id>/` artifacts
//! (no ticket fallback or `## Decision` scraping).

use riftboard_core::decisions::{DecisionKind, DecisionOption};
use serde::{Deserialize, Serialize};

use crate::store::BoardStore;

/// One open decision/question entry emitted by `riftboard-tui decisions [--json]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DecisionReportItem {
    pub board: String,
    pub id: String,
    pub title: String,
    pub kind: DecisionKind,
    pub author: String,
    pub created_at: String,
    pub ticket: Option<String>,
    pub return_column: Option<String>,
    pub message: String,
    pub options: Vec<DecisionOption>,
    pub recommended: Option<usize>,
}

/// Collect all open decisions/questions across boards strictly from `decisions/`.
/// When `board_filter` is `Some(slug)`, only that board is inspected.
pub fn collect_open_decisions(
    store: &BoardStore,
    board_filter: Option<&str>,
) -> Vec<DecisionReportItem> {
    let mut items = Vec::new();
    for (slug, board) in &store.boards {
        if let Some(wanted) = board_filter {
            if slug != wanted {
                continue;
            }
        }
        let mut board_open: Vec<_> = board.decisions.values().filter(|d| d.is_open()).collect();
        board_open.sort_by(|a, b| {
            a.meta
                .created_at
                .cmp(&b.meta.created_at)
                .then_with(|| a.meta.id.cmp(&b.meta.id))
        });
        for dec in board_open {
            items.push(DecisionReportItem {
                board: slug.clone(),
                id: dec.meta.id.clone(),
                title: dec.meta.title.clone(),
                kind: dec.meta.kind,
                author: dec.meta.author.clone(),
                created_at: dec.meta.created_at.clone(),
                ticket: dec.meta.ticket.clone(),
                return_column: dec.meta.return_column.clone(),
                message: dec.message.clone(),
                options: dec.options.clone(),
                recommended: dec.recommended,
            });
        }
    }
    items
}

/// Format collected decisions as pretty-printed JSON.
pub fn format_decisions_json(items: &[DecisionReportItem]) -> Result<String, String> {
    let mut out =
        serde_json::to_string_pretty(items).map_err(|e| format!("failed to serialize JSON: {e}"))?;
    out.push('\n');
    Ok(out)
}

/// Format collected decisions as compact, human-readable text.
pub fn format_decisions_text(items: &[DecisionReportItem]) -> String {
    if items.is_empty() {
        return "No open decisions.\n".to_string();
    }
    let mut out = String::new();
    for item in items {
        let ticket_tag = item
            .ticket
            .as_deref()
            .map(|t| format!(" ({t})"))
            .unwrap_or_default();
        let hint = if let Some(rec) = item.recommended {
            format!(" [rec: #{rec}]")
        } else if !item.options.is_empty() {
            let first = item.options.first().map(|o| o.number).unwrap_or(1);
            let last = item.options.last().map(|o| o.number).unwrap_or(first);
            if first == last {
                format!(" [#{first}]")
            } else {
                format!(" [#{first}-{last}]")
            }
        } else {
            " [free]".to_string()
        };
        out.push_str(&format!(
            "{}/{}  [{}]  {}{}{}\n",
            item.board, item.id, item.kind, item.title, ticket_tag, hint
        ));
        if !item.message.is_empty() {
            for line in item.message.lines() {
                out.push_str(&format!("  {line}\n"));
            }
        }
        for opt in &item.options {
            let mark = if item.recommended == Some(opt.number) {
                "★"
            } else {
                " "
            };
            out.push_str(&format!("    [{}{}] {}\n", opt.number, mark, opt.text));
        }
    }
    out
}

/// Execute the non-TTY `riftboard-tui decisions` subcommand and write output to `out`.
pub fn run_decisions<W: std::io::Write>(
    store: &BoardStore,
    board_filter: Option<&str>,
    json: bool,
    out: &mut W,
) -> Result<(), String> {
    let items = collect_open_decisions(store, board_filter);
    let rendered = if json {
        format_decisions_json(&items)?
    } else {
        format_decisions_text(&items)
    };
    out.write_all(rendered.as_bytes())
        .map_err(|e| format!("failed to write decisions output: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{ResolvedConfig, DEFAULT_WEB_URL};
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};

    static COUNTER: AtomicU64 = AtomicU64::new(1);

    fn temp_dir(label: &str) -> PathBuf {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "riftboard-tui-deccmd-{label}-{}-{n}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_file(path: &Path, content: &str) {
        if let Some(p) = path.parent() {
            fs::create_dir_all(p).unwrap();
        }
        fs::write(path, content).unwrap();
    }

    fn seed_store(root: &Path) -> BoardStore {
        let boards_dir = root.join("boards");
        let alpha = boards_dir.join("alpha");
        write_file(
            &alpha.join("board.md"),
            "# Alpha\n\n- Todo\n- Doing\n- Needs Decision\n- Done\n",
        );
        // Legacy ticket with ## Decision and #owner-decision MUST NOT appear.
        write_file(
            &alpha.join("tickets/tk_legacy/card.md"),
            "# Legacy card\n\n## Decision: old\n\nIgnore me?\n\n1. Yes\n",
        );
        write_file(
            &alpha.join("tickets/tk_legacy/row.toml"),
            "column = \"Doing\"\ndone = false\nposition = 0\ntag-owner-decision = true\n",
        );

        // Open decision artifact
        write_file(
            &alpha.join("decisions/dc_11111111/meta.toml"),
            "id = \"dc_11111111\"\ntitle = \"Stack choice\"\nkind = \"decision\"\ncreated_at = \"2026-12-26T10:00:00.000Z\"\nupdated_at = \"2026-12-26T10:00:00.000Z\"\nauthor = \"agent\"\nticket = \"tk_01\"\nreturn_column = \"Doing\"\n",
        );
        write_file(
            &alpha.join("decisions/dc_11111111/decision.md"),
            "Which stack?\n\n1. **(Recommended)** Rust ratatui\n2. Deno TUI\n",
        );

        // Answered decision artifact (must be excluded)
        write_file(
            &alpha.join("decisions/dc_22222222/meta.toml"),
            "id = \"dc_22222222\"\ntitle = \"Already answered\"\nkind = \"decision\"\ncreated_at = \"2026-12-26T09:00:00.000Z\"\nupdated_at = \"2026-12-26T09:05:00.000Z\"\nauthor = \"agent\"\n",
        );
        write_file(
            &alpha.join("decisions/dc_22222222/decision.md"),
            "Old question?\n\n1. Yes\n",
        );
        write_file(
            &alpha.join("decisions/dc_22222222/answers/2026-12-26T09-05-00.000Z__earv1.md"),
            "1 (Yes)\n",
        );

        let beta = boards_dir.join("beta");
        write_file(&beta.join("board.md"), "# Beta\n\n- Todo\n- Done\n");
        write_file(
            &beta.join("decisions/dc_33333333/meta.toml"),
            "id = \"dc_33333333\"\ntitle = \"Timing question\"\nkind = \"question\"\ncreated_at = \"2026-12-26T11:00:00.000Z\"\nupdated_at = \"2026-12-26T11:00:00.000Z\"\nauthor = \"agent\"\n",
        );
        write_file(
            &beta.join("decisions/dc_33333333/decision.md"),
            "Need your call on timing.\n",
        );

        let rb_cfg = root.join("config/riftboard");
        let rp_cfg = root.join("config/riftpipe");
        fs::create_dir_all(&rb_cfg).unwrap();
        fs::create_dir_all(&rp_cfg).unwrap();

        BoardStore::load(ResolvedConfig {
            boards_dir,
            author: Some("tester".to_string()),
            web_url: DEFAULT_WEB_URL.to_string(),
            config_path: rb_cfg.join("config.toml"),
            riftboard_config_dir: rb_cfg.clone(),
            tui_config_path: rb_cfg.join("tui.toml"),
            riftpipe_config_dir: rp_cfg,
            seen_path: rb_cfg.join("seen.json"),
            initial_board: None,
            locked_board: None,
            initial_view: None,
        })
    }

    #[test]
    fn collects_strictly_from_decisions_dir_ignoring_legacy_tickets() {
        let root = temp_dir("json-text");
        let store = seed_store(&root);

        let all = collect_open_decisions(&store, None);
        assert_eq!(all.len(), 2);

        let json = format_decisions_json(&all).unwrap();
        let parsed: Vec<DecisionReportItem> = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].board, "alpha");
        assert_eq!(parsed[0].id, "dc_11111111");
        assert_eq!(parsed[0].kind, DecisionKind::Decision);
        assert_eq!(parsed[0].ticket.as_deref(), Some("tk_01"));
        assert_eq!(parsed[0].return_column.as_deref(), Some("Doing"));
        assert_eq!(parsed[0].recommended, Some(1));
        assert_eq!(parsed[0].options.len(), 2);

        assert_eq!(parsed[1].board, "beta");
        assert_eq!(parsed[1].id, "dc_33333333");
        assert_eq!(parsed[1].kind, DecisionKind::Question);
        assert_eq!(parsed[1].ticket, None);
        assert_eq!(parsed[1].recommended, None);

        // Board filter narrows to one board.
        let alpha_only = collect_open_decisions(&store, Some("alpha"));
        assert_eq!(alpha_only.len(), 1);
        assert_eq!(alpha_only[0].id, "dc_11111111");

        let text = format_decisions_text(&all);
        assert!(text.contains("alpha/dc_11111111  [decision]  Stack choice (tk_01) [rec: #1]"));
        assert!(text.contains("[1★] **(Recommended)** Rust ratatui"));
        assert!(text.contains("beta/dc_33333333  [question]  Timing question [free]"));
        assert!(!text.contains("tk_legacy"));

        assert_eq!(format_decisions_text(&[]), "No open decisions.\n");

        let _ = fs::remove_dir_all(&root);
    }
}
