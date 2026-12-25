//! Non-TTY `riftboard-tui decisions [--json]` subcommand implementation.
//!
//! Lists open decisions across discovered boards so agents and scripts can inspect or poll
//! card decisions directly.

use riftboard_core::decisions::DecisionOption;
use serde::{Deserialize, Serialize};

use crate::store::BoardStore;

/// One open decision entry emitted by `riftboard-tui decisions [--json]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DecisionReportItem {
    pub board: String,
    pub card_id: String,
    pub card_title: String,
    pub column: String,
    pub slug: Option<String>,
    pub question: String,
    pub options: Vec<DecisionOption>,
    pub recommended: Option<usize>,
    pub fallback: bool,
}

fn is_markdown_heading(line: &str) -> bool {
    let hashes = line.bytes().take_while(|&b| b == b'#').count();
    hashes > 0
        && line
            .as_bytes()
            .get(hashes)
            .is_none_or(|&b| b == b' ' || b == b'\t')
}

fn is_horizontal_rule(line: &str) -> bool {
    let trimmed = line.trim();
    trimmed.len() >= 3 && trimmed.chars().all(|c| matches!(c, '-' | '*' | '_' | '─'))
}

/// Extract a concise single-paragraph excerpt from a fallback `#owner-decision` card description,
/// skipping bare markdown headings (`# ...`) and horizontal rules so output never ends on an
/// orphan heading like `## What`.
pub(crate) fn fallback_excerpt(description: &str) -> String {
    let lines: Vec<&str> = description
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !is_markdown_heading(l) && !is_horizontal_rule(l))
        .take(3)
        .collect();
    if !lines.is_empty() {
        return lines.join(" ");
    }
    description
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .map(|l| l.trim_start_matches('#').trim().to_string())
        .unwrap_or_default()
}

/// Collect all open decisions across boards (skipping done and archived cards).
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
        for stored in board.cards.values() {
            if stored.card.done || stored.archived {
                continue;
            }
            if !stored.open_decisions.is_empty() {
                for block in &stored.open_decisions {
                    items.push(DecisionReportItem {
                        board: slug.clone(),
                        card_id: stored.card.id.clone(),
                        card_title: stored.card.title.clone(),
                        column: stored.card.column.clone(),
                        slug: block.slug.clone(),
                        question: block.question.clone(),
                        options: block.options.clone(),
                        recommended: block.recommended,
                        fallback: false,
                    });
                }
            } else if stored.has_open_decision {
                items.push(DecisionReportItem {
                    board: slug.clone(),
                    card_id: stored.card.id.clone(),
                    card_title: stored.card.title.clone(),
                    column: stored.card.column.clone(),
                    slug: None,
                    question: fallback_excerpt(&stored.card.description),
                    options: Vec::new(),
                    recommended: None,
                    fallback: true,
                });
            }
        }
    }
    items
}

/// Format open decisions as pretty-printed JSON.
pub fn format_decisions_json(items: &[DecisionReportItem]) -> Result<String, String> {
    serde_json::to_string_pretty(items)
        .map_err(|e| format!("failed to serialize decisions json: {e}"))
}

/// Format open decisions as concise human-readable text.
pub fn format_decisions_text(items: &[DecisionReportItem]) -> String {
    if items.is_empty() {
        return "No open decisions.\n".to_string();
    }
    let mut out = String::new();
    for (idx, item) in items.iter().enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        let slug_tag = item
            .slug
            .as_deref()
            .map(|s| format!(" [{s}]"))
            .unwrap_or_default();
        let hint = if item.fallback {
            " [fallback]".to_string()
        } else if let Some(rec) = item.recommended {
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
            "{}/{}  {}{}{}\n",
            item.board, item.card_id, item.card_title, slug_tag, hint
        ));
        if !item.question.is_empty() {
            for line in item.question.lines() {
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
    let body = if json {
        format!("{}\n", format_decisions_json(&items)?)
    } else {
        format_decisions_text(&items)
    };
    out.write_all(body.as_bytes())
        .map_err(|e| format!("failed to write output: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{ResolvedConfig, DEFAULT_WEB_URL};
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};

    static SEQ: AtomicU64 = AtomicU64::new(1);

    fn temp_dir(label: &str) -> PathBuf {
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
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
        write_file(&alpha.join("board.md"), "# Alpha\n\n- Todo\n- Doing\n- Done\n");
        write_file(
            &alpha.join("tickets/tk_01/card.md"),
            "# Stack choice\n\n## Decision: tui-stack\n\nWhich stack?\n\n1. **(Recommended)** Rust ratatui\n2. Deno TUI\n",
        );
        write_file(
            &alpha.join("tickets/tk_01/row.toml"),
            "column = \"Doing\"\ndone = false\nposition = 0\ntag-owner-decision = true\n",
        );
        // Done card with open decision should be excluded.
        write_file(
            &alpha.join("tickets/tk_done/card.md"),
            "# Already done\n\n## Decision\n\nOld question?\n\n1. Yes\n",
        );
        write_file(
            &alpha.join("tickets/tk_done/row.toml"),
            "column = \"Done\"\ndone = true\nposition = 0\ntag-owner-decision = true\n",
        );

        let beta = boards_dir.join("beta");
        write_file(&beta.join("board.md"), "# Beta\n\n- Todo\n- Done\n");
        write_file(
            &beta.join("tickets/tk_02/card.md"),
            "# Manual fallback\n\nNeed your call on timing.\n",
        );
        write_file(
            &beta.join("tickets/tk_02/row.toml"),
            "column = \"Todo\"\ndone = false\nposition = 0\ntag-owner-decision = true\n",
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
    fn collects_and_formats_decisions_json_and_text() {
        let root = temp_dir("json-text");
        let store = seed_store(&root);

        let all = collect_open_decisions(&store, None);
        assert_eq!(all.len(), 2);

        let json = format_decisions_json(&all).unwrap();
        let parsed: Vec<DecisionReportItem> = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].board, "alpha");
        assert_eq!(parsed[0].card_id, "tk_01");
        assert_eq!(parsed[0].slug.as_deref(), Some("tui-stack"));
        assert_eq!(parsed[0].recommended, Some(1));
        assert!(!parsed[0].fallback);
        assert_eq!(parsed[0].options.len(), 2);

        assert_eq!(parsed[1].board, "beta");
        assert_eq!(parsed[1].card_id, "tk_02");
        assert_eq!(parsed[1].slug, None);
        assert!(parsed[1].fallback);
        assert_eq!(parsed[1].recommended, None);

        // Board filter narrows to one board.
        let alpha_only = collect_open_decisions(&store, Some("alpha"));
        assert_eq!(alpha_only.len(), 1);
        assert_eq!(alpha_only[0].card_id, "tk_01");

        let text = format_decisions_text(&all);
        assert!(text.contains("alpha/tk_01  Stack choice [tui-stack] [rec: #1]"));
        assert!(text.contains("[1★] **(Recommended)** Rust ratatui"));
        assert!(text.contains("beta/tk_02  Manual fallback [fallback]"));

        assert_eq!(format_decisions_text(&[]), "No open decisions.\n");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn fallback_excerpt_skips_bare_markdown_headings_and_never_ends_on_orphan_heading() {
        let desc = "\
## Why
Removed devices still show up in peer lists after revocation.

## What
Decide whether to hard-delete or tombstone removed devices.

## How
See attached plan-provenance-v2.md.
";
        let excerpt = fallback_excerpt(desc);
        assert!(
            !excerpt.contains("## Why") && !excerpt.contains("## What") && !excerpt.contains("## How"),
            "excerpt should skip bare markdown headings: {excerpt}"
        );
        assert!(
            !excerpt.ends_with("## What"),
            "excerpt must never end on an orphan heading: {excerpt}"
        );
        assert!(excerpt.contains("Removed devices still show up"));
        assert!(excerpt.contains("Decide whether to hard-delete"));
    }
}
