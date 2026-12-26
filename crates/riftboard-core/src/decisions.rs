//! Structured `## Decision[: <slug>]` parser, answer comment formatter, and open/answered
//! matcher (`docs/tui-design.md` §3).
//!
//! Pure, sans-I/O, wasm32-safe.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::board_format::{comment_filename, parse_comment_name};
use crate::tags::OWNER_DECISION;

/// Directory holding first-class decision artifacts (`<board>/decisions/<dc_id>/`).
pub const DECISIONS_DIR: &str = "decisions";
/// Metadata file inside a decision directory (`decisions/<dc_id>/meta.toml`).
pub const DECISION_META_FILE: &str = "meta.toml";
/// Markdown prompt & options file inside a decision directory (`decisions/<dc_id>/decision.md`).
pub const DECISION_MD_FILE: &str = "decision.md";
/// Directory holding conflict-free answer files (`decisions/<dc_id>/answers/<ts>__<author>.md`).
pub const DECISION_ANSWERS_DIR: &str = "answers";
/// Board column name for tickets waiting on a decision.
pub const NEEDS_DECISION_COLUMN: &str = "Needs Decision";

/// One numbered option in a `## Decision` block.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DecisionOption {
    /// 1-based option number as written in the markdown list.
    pub number: usize,
    /// Raw option text after `<n>. `.
    pub text: String,
    /// Whether the option contains `(recommended)` (case-insensitive).
    pub recommended: bool,
}

/// One `## Decision` or `## Decision: <slug>` block parsed from `card.md`'s description.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DecisionBlock {
    /// Optional slug (`None` for an unnamed `## Decision` heading).
    pub slug: Option<String>,
    /// Question text (non-empty lines between heading and first numbered option).
    pub question: String,
    /// Numbered options (1-based).
    pub options: Vec<DecisionOption>,
    /// The recommended option number, or `None` when no option is marked `(recommended)`.
    pub recommended: Option<usize>,
}

/// Check if a slug matches `[a-z0-9][a-z0-9_-]*` (case-insensitive).
fn is_valid_slug(s: &str) -> bool {
    let bytes = s.as_bytes();
    if bytes.is_empty() || !bytes[0].is_ascii_alphanumeric() {
        return false;
    }
    bytes
        .iter()
        .all(|&b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// Match `^## Decision(?::\s*([a-z0-9][a-z0-9_-]*))?\s*$` (case-insensitive).
/// Returns `Some(slug)` where `slug` is `Option<String>`.
fn parse_decision_heading(line: &str) -> Option<Option<String>> {
    let trimmed = line.trim_end();
    let rest = trimmed.strip_prefix("## ")?;
    if !rest
        .get(.."decision".len())
        .is_some_and(|p| p.eq_ignore_ascii_case("decision"))
    {
        return None;
    }
    let tail = rest.get("decision".len()..).unwrap_or("");
    if tail.is_empty() {
        return Some(None);
    }
    let after_colon = tail.strip_prefix(':')?;
    let slug = after_colon.trim();
    if is_valid_slug(slug) {
        Some(Some(slug.to_string()))
    } else {
        None
    }
}

/// Match `^(\d+)\.\s+(.+)$` (1-based).
fn parse_option_line(line: &str) -> Option<(usize, &str)> {
    let bytes = line.as_bytes();
    let digits = bytes.iter().take_while(|b| b.is_ascii_digit()).count();
    if digits == 0 {
        return None;
    }
    if bytes.get(digits) != Some(&b'.') {
        return None;
    }
    let after_dot = &line[digits + 1..];
    let ws = after_dot.len() - after_dot.trim_start_matches([' ', '\t']).len();
    if ws == 0 {
        return None;
    }
    let text = after_dot[ws..].trim();
    if text.is_empty() {
        return None;
    }
    let number = line[..digits].parse::<usize>().ok()?;
    if number == 0 {
        return None;
    }
    Some((number, text))
}

fn contains_recommended_marker(text: &str) -> bool {
    text.to_ascii_lowercase().contains("(recommended)")
}

fn detect_fence_start(line: &str) -> Option<(u8, usize)> {
    let trimmed = line.trim_start_matches(' ');
    if line.len() - trimmed.len() >= 4 {
        return None;
    }
    let first = *trimmed.as_bytes().first()?;
    if first != b'`' && first != b'~' {
        return None;
    }
    let count = trimmed.bytes().take_while(|&b| b == first).count();
    if count >= 3 {
        Some((first, count))
    } else {
        None
    }
}

fn is_fence_close(line: &str, fchar: u8, flen: usize) -> bool {
    let trimmed = line.trim_start_matches(' ');
    if line.len() - trimmed.len() >= 4 {
        return false;
    }
    let count = trimmed.bytes().take_while(|&b| b == fchar).count();
    count >= flen && trimmed[count..].trim().is_empty()
}

/// Parse all `## Decision[: <slug>]` blocks in a card's description (skipping fenced code blocks).
pub fn parse_decisions(description: &str) -> Vec<DecisionBlock> {
    let mut blocks = Vec::new();
    let lines: Vec<&str> = description.lines().collect();
    let mut fence: Option<(u8, usize)> = None;
    let mut i = 0;

    while i < lines.len() {
        let line = lines[i];
        if let Some((fc, fl)) = fence {
            if is_fence_close(line, fc, fl) {
                fence = None;
            }
            i += 1;
            continue;
        }
        if let Some(f) = detect_fence_start(line) {
            fence = Some(f);
            i += 1;
            continue;
        }

        if let Some(slug) = parse_decision_heading(line) {
            i += 1;
            let mut question_lines: Vec<&str> = Vec::new();
            let mut options: Vec<DecisionOption> = Vec::new();
            let mut recommended: Option<usize> = None;
            let mut seen_option = false;
            let mut inner_fence: Option<(u8, usize)> = None;

            while i < lines.len() {
                let l = lines[i];
                if let Some((fc, fl)) = inner_fence {
                    if is_fence_close(l, fc, fl) {
                        inner_fence = None;
                    }
                    if !seen_option {
                        question_lines.push(l);
                    }
                    i += 1;
                    continue;
                }
                if let Some(f) = detect_fence_start(l) {
                    inner_fence = Some(f);
                    if !seen_option {
                        question_lines.push(l);
                    }
                    i += 1;
                    continue;
                }
                // Next level-1 or level-2 heading ends this decision section.
                let trimmed_end = l.trim_end();
                if trimmed_end.starts_with("## ") || trimmed_end.starts_with("# ") {
                    break;
                }

                if let Some((number, text)) = parse_option_line(l) {
                    seen_option = true;
                    let is_rec = contains_recommended_marker(text);
                    if is_rec && recommended.is_none() {
                        recommended = Some(number);
                    }
                    options.push(DecisionOption {
                        number,
                        text: text.to_string(),
                        recommended: is_rec,
                    });
                } else if !seen_option {
                    let trimmed = l.trim();
                    if !trimmed.is_empty() {
                        question_lines.push(trimmed);
                    }
                }
                i += 1;
            }

            blocks.push(DecisionBlock {
                slug,
                question: question_lines.join("\n"),
                options,
                recommended,
            });
            continue;
        }

        i += 1;
    }

    blocks
}

/// Strip a leading `(Recommended)` / `**(Recommended)**` / `*(Recommended)*` marker from an
/// option label for concise answer comments.
pub fn clean_option_label(text: &str) -> String {
    let mut s = text.trim();
    for prefix in ["**(recommended)**", "*(recommended)*", "(recommended)"] {
        if s.get(..prefix.len())
            .is_some_and(|p| p.eq_ignore_ascii_case(prefix))
        {
            s = s.get(prefix.len()..).unwrap_or("").trim_start();
            break;
        }
    }
    s.trim().to_string()
}

fn decision_prefix(slug: Option<&str>) -> String {
    match slug.map(str::trim).filter(|s| !s.is_empty()) {
        Some(s) => format!("Decision [{s}]:"),
        None => "Decision:".to_string(),
    }
}

/// Format an answer comment for choosing numbered option `number`:
/// - without note: `Decision [<slug>]: <n> (<label>)` (or `Decision: <n> (<label>)`)
/// - with note: `Decision [<slug>]: <n> — <note>`
pub fn format_decision_option(
    slug: Option<&str>,
    number: usize,
    label: &str,
    note: Option<&str>,
) -> String {
    let prefix = decision_prefix(slug);
    if let Some(n) = note.map(str::trim).filter(|s| !s.is_empty()) {
        return format!("{prefix} {number} \u{2014} {n}");
    }
    let clean = clean_option_label(label);
    if clean.is_empty() {
        format!("{prefix} {number}")
    } else {
        format!("{prefix} {number} ({clean})")
    }
}

/// Format a free-text answer comment: `Decision [<slug>]: <text>` (or `Decision: <text>`).
pub fn format_decision_text(slug: Option<&str>, text: &str) -> String {
    let prefix = decision_prefix(slug);
    let body = text.trim();
    if body.is_empty() {
        prefix
    } else {
        format!("{prefix} {body}")
    }
}

/// Whether a comment's first non-empty line answers a decision with `slug`
/// (`^Decision\s*\[<slug>\]:` when `Some`, `^Decision:` when `None`, case-insensitive).
pub fn comment_answers_decision(comment_text: &str, slug: Option<&str>) -> bool {
    let Some(first_line) = comment_text.lines().map(str::trim).find(|l| !l.is_empty()) else {
        return false;
    };
    if !first_line
        .get(.."decision".len())
        .is_some_and(|p| p.eq_ignore_ascii_case("decision"))
    {
        return false;
    }
    let rest = first_line.get("decision".len()..).unwrap_or("");
    match slug {
        None => rest.starts_with(':'),
        Some(expected_slug) => {
            let after_ws = rest.trim_start_matches([' ', '\t']);
            let Some(after_open) = after_ws.strip_prefix('[') else {
                return false;
            };
            let Some((found_slug, after_close)) = after_open.split_once("]:") else {
                return false;
            };
            let _ = after_close;
            found_slug.eq_ignore_ascii_case(expected_slug)
        }
    }
}

/// Whether `block` has been answered by any comment in `comments`.
pub fn is_decision_answered<S: AsRef<str>>(block: &DecisionBlock, comments: &[S]) -> bool {
    comments
        .iter()
        .any(|c| comment_answers_decision(c.as_ref(), block.slug.as_deref()))
}

/// All unanswered `## Decision` blocks in `description`.
pub fn open_decisions<S: AsRef<str>>(description: &str, comments: &[S]) -> Vec<DecisionBlock> {
    parse_decisions(description)
        .into_iter()
        .filter(|b| !is_decision_answered(b, comments))
        .collect()
}

/// Whether a card tagged `#owner-decision` has no `## Decision` blocks and no unnamed
/// `Decision:` answer comment yet (fallback mode in the Decisions view).
pub fn has_fallback_decision<S: AsRef<str>>(
    description: &str,
    tags: &[String],
    comments: &[S],
) -> bool {
    if !tags.iter().any(|t| t == OWNER_DECISION) {
        return false;
    }
    if !parse_decisions(description).is_empty() {
        return false;
    }
    !comments
        .iter()
        .any(|c| comment_answers_decision(c.as_ref(), None))
}

/// Whether a card currently has any open decision (either an open `## Decision` block or a
/// fallback `#owner-decision` tag with no `## Decision` blocks).
pub fn card_has_open_decision<S: AsRef<str>>(
    description: &str,
    tags: &[String],
    comments: &[S],
) -> bool {
    !open_decisions(description, comments).is_empty()
        || has_fallback_decision(description, tags, comments)
}

/// Whether answering `answering_slug` resolves the card's last open decision, meaning
/// `#owner-decision` should be automatically removed from `row.toml`.
pub fn resolves_last_open_decision<S: AsRef<str>>(
    description: &str,
    tags: &[String],
    comments: &[S],
    answering_slug: Option<&str>,
) -> bool {
    if !tags.iter().any(|t| t == OWNER_DECISION) {
        return false;
    }
    let blocks = parse_decisions(description);
    if blocks.is_empty() {
        return answering_slug.is_none();
    }
    let remaining_open = blocks.iter().filter(|b| {
        if is_decision_answered(b, comments) {
            return false;
        }
        let answered_now = match (&b.slug, answering_slug) {
            (None, None) => true,
            (Some(a), Some(b)) => a.eq_ignore_ascii_case(b),
            _ => false,
        };
        !answered_now
    });
    remaining_open.count() == 0
}

// ---------------------------------------------------------------------------
// First-class `decisions/<dc_id>/` artifacts
// ---------------------------------------------------------------------------

/// Whether `id` is a valid decision artifact ID (`dc_<8 lowercase hex chars>`).
pub fn is_valid_decision_id(id: &str) -> bool {
    let Some(hex) = id.strip_prefix("dc_") else {
        return false;
    };
    hex.len() == 8
        && hex
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Whether `column` is the `Needs Decision` column (case-insensitive, trimmed).
pub fn is_needs_decision_column(column: &str) -> bool {
    column.trim().eq_ignore_ascii_case(NEEDS_DECISION_COLUMN)
}

/// Ensure `Needs Decision` is present in `columns`.
///
/// If a matching column (case-insensitive) already exists, returns `(columns, false)`.
/// Otherwise inserts `"Needs Decision"` before `"Review"` (case-insensitive), else before
/// `"Done"` (case-insensitive), else at the end, and returns `(updated, true)`.
pub fn ensure_needs_decision_column(columns: &[String]) -> (Vec<String>, bool) {
    if columns.iter().any(|c| is_needs_decision_column(c)) {
        return (columns.to_vec(), false);
    }
    let mut out = columns.to_vec();
    let insert_idx = out
        .iter()
        .position(|c| c.trim().eq_ignore_ascii_case("review"))
        .or_else(|| out.iter().position(|c| c.trim().eq_ignore_ascii_case("done")))
        .unwrap_or(out.len());
    out.insert(insert_idx, NEEDS_DECISION_COLUMN.to_string());
    (out, true)
}

/// Kind of first-class decision artifact (`"decision"` or `"question"`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DecisionKind {
    #[default]
    Decision,
    Question,
}

impl DecisionKind {
    pub fn as_str(self) -> &'static str {
        match self {
            DecisionKind::Decision => "decision",
            DecisionKind::Question => "question",
        }
    }
}

impl fmt::Display for DecisionKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for DecisionKind {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "decision" => Ok(DecisionKind::Decision),
            "question" => Ok(DecisionKind::Question),
            other => Err(format!(
                "invalid decision kind \"{other}\" (expected \"decision\" or \"question\")"
            )),
        }
    }
}

/// Metadata stored in `decisions/<dc_id>/meta.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DecisionMeta {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub kind: DecisionKind,
    pub created_at: String,
    pub updated_at: String,
    pub author: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ticket: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub return_column: Option<String>,
}

/// Parse `decisions/<dc_id>/meta.toml`.
pub fn parse_decision_meta(text: &str) -> Result<DecisionMeta, toml::de::Error> {
    toml::from_str(text)
}

/// Serialize `decisions/<dc_id>/meta.toml`.
pub fn render_decision_meta(meta: &DecisionMeta) -> Result<String, toml::ser::Error> {
    toml::to_string(meta)
}

/// Parsed contents of `decisions/<dc_id>/decision.md`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParsedDecisionBody {
    /// Prompt/message explaining what decision needs to be made (or question to answer).
    pub message: String,
    /// Optional 1-based numbered options (`1. ...`, `2. ...`).
    pub options: Vec<DecisionOption>,
    /// The recommended option number, if any option contains `(recommended)` (case-insensitive).
    pub recommended: Option<usize>,
}

/// Parse `decisions/<dc_id>/decision.md` into message text, optional 1-based numbered options,
/// and optional recommended option number. Respects fenced code blocks.
pub fn parse_decision_md(text: &str) -> ParsedDecisionBody {
    let mut message_lines: Vec<&str> = Vec::new();
    let mut options: Vec<DecisionOption> = Vec::new();
    let mut recommended: Option<usize> = None;
    let mut seen_option = false;
    let mut fence: Option<(u8, usize)> = None;

    for raw in text.lines() {
        let line = raw.trim_end_matches('\r');
        if let Some((fc, fl)) = fence {
            if is_fence_close(line, fc, fl) {
                fence = None;
            }
            if !seen_option {
                message_lines.push(line);
            }
            continue;
        }
        if let Some(f) = detect_fence_start(line) {
            fence = Some(f);
            if !seen_option {
                message_lines.push(line);
            }
            continue;
        }

        if let Some((number, opt_text)) = parse_option_line(line) {
            seen_option = true;
            let is_rec = contains_recommended_marker(opt_text);
            if is_rec && recommended.is_none() {
                recommended = Some(number);
            }
            options.push(DecisionOption {
                number,
                text: opt_text.to_string(),
                recommended: is_rec,
            });
        } else if !seen_option {
            message_lines.push(line);
        }
    }

    // Trim leading/trailing blank lines from message while preserving internal blank lines.
    while message_lines.first().is_some_and(|l| l.trim().is_empty()) {
        message_lines.remove(0);
    }
    while message_lines.last().is_some_and(|l| l.trim().is_empty()) {
        message_lines.pop();
    }

    ParsedDecisionBody {
        message: message_lines.join("\n"),
        options,
        recommended,
    }
}

/// Render `decisions/<dc_id>/decision.md` from a message, optional options list, and optional
/// 1-based recommended option number.
pub fn render_decision_md(
    message: &str,
    options: &[String],
    recommended: Option<usize>,
) -> String {
    let body = message.trim();
    let mut out = String::new();
    if !body.is_empty() {
        out.push_str(body);
        out.push('\n');
    }
    if !options.is_empty() {
        if !out.is_empty() {
            out.push('\n');
        }
        for (idx, raw_opt) in options.iter().enumerate() {
            let num = idx + 1;
            let opt = raw_opt.trim();
            if recommended == Some(num) && !contains_recommended_marker(opt) {
                out.push_str(&format!("{num}. **(Recommended)** {opt}\n"));
            } else {
                out.push_str(&format!("{num}. {opt}\n"));
            }
        }
    }
    out
}

/// One conflict-free answer file (`decisions/<dc_id>/answers/<ts>__<author>.md`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DecisionAnswer {
    pub id: String,
    pub author: String,
    pub ts: String,
    pub text: String,
}

/// Format an answer filename `<ts-safe>__<author-slug>.md` (same convention as card comments).
pub fn answer_filename(now_iso: &str, author: &str) -> String {
    comment_filename(now_iso, author)
}

/// Parse an answer file into a [`DecisionAnswer`] given its filename (or stem) and body text.
pub fn parse_decision_answer(name_or_stem: &str, text: &str) -> Option<DecisionAnswer> {
    let stem = name_or_stem.strip_suffix(".md").unwrap_or(name_or_stem);
    let (ts, author) = parse_comment_name(stem)?;
    Some(DecisionAnswer {
        id: stem.to_string(),
        author,
        ts,
        text: text.to_string(),
    })
}

/// Format the body of an answer file when choosing numbered option `number`.
pub fn format_decision_answer_option(number: usize, label: &str, note: Option<&str>) -> String {
    let clean = clean_option_label(label);
    if let Some(n) = note.map(str::trim).filter(|s| !s.is_empty()) {
        if clean.is_empty() {
            return format!("{number} \u{2014} {n}");
        }
        return format!("{number} ({clean}) \u{2014} {n}");
    }
    if clean.is_empty() {
        format!("{number}")
    } else {
        format!("{number} ({clean})")
    }
}

/// Format the body of an answer file for a free-text answer.
pub fn format_decision_answer_text(text: &str) -> String {
    text.trim().to_string()
}

/// A loaded first-class decision artifact from `<board>/decisions/<dc_id>/`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Decision {
    pub meta: DecisionMeta,
    pub raw_body: String,
    pub message: String,
    pub options: Vec<DecisionOption>,
    pub recommended: Option<usize>,
    pub answers: Vec<DecisionAnswer>,
}

impl Decision {
    /// Construct a [`Decision`] from its on-disk files.
    pub fn from_files(
        meta_text: &str,
        body_text: &str,
        mut answers: Vec<DecisionAnswer>,
    ) -> Result<Self, toml::de::Error> {
        let meta = parse_decision_meta(meta_text)?;
        let parsed = parse_decision_md(body_text);
        answers.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(Self {
            meta,
            raw_body: body_text.to_string(),
            message: parsed.message,
            options: parsed.options,
            recommended: parsed.recommended,
            answers,
        })
    }

    /// Whether at least one answer file exists.
    pub fn is_answered(&self) -> bool {
        !self.answers.is_empty()
    }

    /// Whether the decision has no answer files yet.
    pub fn is_open(&self) -> bool {
        self.answers.is_empty()
    }
}

/// Determine whether answering `answered` should automatically return its linked ticket from
/// `Needs Decision` back to `return_column`.
///
/// Returns `Some(return_column)` when:
/// - `answered.meta.ticket` and `answered.meta.return_column` are both present and non-empty,
/// - `ticket_column` is `Needs Decision` (case-insensitive), and
/// - no other open decision in `all_board_decisions` is linked to the same ticket.
pub fn should_auto_return_ticket<'a>(
    answered: &Decision,
    all_board_decisions: impl IntoIterator<Item = &'a Decision>,
    ticket_column: &str,
) -> Option<String> {
    let ticket = answered
        .meta
        .ticket
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())?;
    let return_col = answered
        .meta
        .return_column
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())?;
    if !is_needs_decision_column(ticket_column) {
        return None;
    }
    let has_other_open = all_board_decisions.into_iter().any(|d| {
        d.meta.id != answered.meta.id
            && d.is_open()
            && d.meta
                .ticket
                .as_deref()
                .map(str::trim)
                .is_some_and(|t| t == ticket)
    });
    if has_other_open {
        None
    } else {
        Some(return_col.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_option_label_handles_multibyte_utf8_across_prefix_boundaries() {
        // Reproduces the exact crash: '—' (3 bytes: 15..18) straddling "**(recommended)**" (17 bytes).
        let em_dash = "Keep current UI — no change";
        assert!(!em_dash.is_char_boundary(17));
        assert_eq!(clean_option_label(em_dash), em_dash);

        // Multi-byte chars straddling offsets 12..19 (prefix lengths 13, 15, 17).
        let cases = [
            "123456789012—after",          // '—' at 12..15 (straddles 13)
            "12345678901234—after",        // '—' at 14..17 (straddles 15)
            "1234567890123456—after",      // '—' at 16..19 (straddles 17)
            "Move card → archive",         // '→' at 10..13
            "Switch route → fast path",    // '→' at 13..16 (straddles 15)
            "Deploy binary 🚀 immediately", // '🚀' (4 bytes) at 14..18 (straddles 15 & 17)
            "日本語のオプション説明テキスト", // CJK (3 bytes each) straddling 13, 15, 17
        ];
        for label in cases {
            assert_eq!(clean_option_label(label), label);
        }

        // Still strips leading recommended markers cleanly even when followed by multi-byte UTF-8.
        assert_eq!(
            clean_option_label("**(Recommended)** Ship it — now"),
            "Ship it — now"
        );
        assert_eq!(
            clean_option_label("*(recommended)* 移行 → 完了"),
            "移行 → 完了"
        );
        assert_eq!(
            clean_option_label("(Recommended) 🚀 Launch"),
            "🚀 Launch"
        );
    }

    #[test]
    fn format_decision_option_handles_multibyte_utf8_labels() {
        let label = "Keep current UI — no change";
        assert_eq!(
            format_decision_option(Some("ui"), 1, label, None),
            "Decision [ui]: 1 (Keep current UI — no change)"
        );
        assert_eq!(
            format_decision_option(None, 2, "Deploy binary 🚀 immediately", None),
            "Decision: 2 (Deploy binary 🚀 immediately)"
        );
        assert_eq!(
            format_decision_option(Some("lang"), 3, "日本語のオプション → 採用", None),
            "Decision [lang]: 3 (日本語のオプション → 採用)"
        );
    }

    #[test]
    fn heading_and_comment_parsers_handle_multibyte_utf8_at_byte_8() {
        // '—' at bytes 7..10 straddles "decision".len() == 8.
        let desc = "## Notes — overview\n\n## Decision: ok\nPick?\n\n1. Yes\n";
        let blocks = parse_decisions(desc);
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].slug.as_deref(), Some("ok"));

        // Comments with multi-byte UTF-8 straddling byte 8 must not panic.
        assert!(!comment_answers_decision("Option — yes", None));
        assert!(!comment_answers_decision("🚀✨🎉 comment", Some("ok")));
        assert!(!comment_answers_decision("日本語コメント", None));
        assert!(comment_answers_decision("Decision [ok]: 1", Some("ok")));
    }

    #[test]
    fn valid_decision_id_checks_dc_prefix_and_8_lower_hex() {
        assert!(is_valid_decision_id("dc_0123abcd"));
        assert!(is_valid_decision_id("dc_deadbeef"));
        assert!(!is_valid_decision_id("tk_0123abcd"));
        assert!(!is_valid_decision_id("dc_0123ABCD"));
        assert!(!is_valid_decision_id("dc_0123abc"));
        assert!(!is_valid_decision_id("dc_0123abcde"));
        assert!(!is_valid_decision_id("dc_0123abcg"));
    }

    #[test]
    fn ensure_needs_decision_column_inserts_in_canonical_position() {
        // Before Review
        let (cols, changed) = ensure_needs_decision_column(&[
            "Todo".into(),
            "Doing".into(),
            "Review".into(),
            "Done".into(),
        ]);
        assert!(changed);
        assert_eq!(cols, vec!["Todo", "Doing", "Needs Decision", "Review", "Done"]);

        // Idempotent (case-insensitive)
        let (cols2, changed2) = ensure_needs_decision_column(&[
            "Todo".into(),
            "needs decision".into(),
            "Done".into(),
        ]);
        assert!(!changed2);
        assert_eq!(cols2, vec!["Todo", "needs decision", "Done"]);

        // Before Done when no Review
        let (cols3, changed3) =
            ensure_needs_decision_column(&["Todo".into(), "Doing".into(), "Done".into()]);
        assert!(changed3);
        assert_eq!(cols3, vec!["Todo", "Doing", "Needs Decision", "Done"]);

        // At end when neither Review nor Done
        let (cols4, changed4) =
            ensure_needs_decision_column(&["Backlog".into(), "Active".into()]);
        assert!(changed4);
        assert_eq!(cols4, vec!["Backlog", "Active", "Needs Decision"]);
    }

    #[test]
    fn decision_meta_round_trips_toml_with_default_kind() {
        let meta = DecisionMeta {
            id: "dc_a1b2c3d4".into(),
            title: "Choose storage format".into(),
            kind: DecisionKind::Decision,
            created_at: "2026-12-26T10:00:00.000Z".into(),
            updated_at: "2026-12-26T10:00:00.000Z".into(),
            author: "worker".into(),
            ticket: Some("tk_12345678".into()),
            return_column: Some("Doing".into()),
        };
        let toml_text = render_decision_meta(&meta).unwrap();
        let parsed = parse_decision_meta(&toml_text).unwrap();
        assert_eq!(parsed, meta);

        // Missing kind defaults to Decision; optional ticket/return_column default to None.
        let minimal = r#"
id = "dc_00001111"
title = "Quick question"
created_at = "2026-12-26T10:00:00.000Z"
updated_at = "2026-12-26T10:00:00.000Z"
author = "alice"
"#;
        let p2 = parse_decision_meta(minimal).unwrap();
        assert_eq!(p2.kind, DecisionKind::Decision);
        assert_eq!(p2.ticket, None);
        assert_eq!(p2.return_column, None);
    }

    #[test]
    fn parse_and_render_decision_md_handles_options_and_code_fences() {
        let rendered = render_decision_md(
            "Should we migrate now?\n\n```sh\n1. not an option\n```",
            &["Migrate immediately".into(), "Wait for v0.4".into()],
            Some(1),
        );
        let parsed = parse_decision_md(&rendered);
        assert_eq!(
            parsed.message,
            "Should we migrate now?\n\n```sh\n1. not an option\n```"
        );
        assert_eq!(parsed.options.len(), 2);
        assert_eq!(parsed.options[0].number, 1);
        assert!(parsed.options[0].recommended);
        assert_eq!(parsed.options[0].text, "**(Recommended)** Migrate immediately");
        assert_eq!(parsed.options[1].number, 2);
        assert!(!parsed.options[1].recommended);
        assert_eq!(parsed.recommended, Some(1));
    }

    #[test]
    fn should_auto_return_ticket_respects_other_open_decisions_and_column() {
        let make = |id: &str, ticket: Option<&str>, ret: Option<&str>, answered: bool| {
            let meta = DecisionMeta {
                id: id.into(),
                title: "T".into(),
                kind: DecisionKind::Decision,
                created_at: "2026-12-26T10:00:00.000Z".into(),
                updated_at: "2026-12-26T10:00:00.000Z".into(),
                author: "a".into(),
                ticket: ticket.map(String::from),
                return_column: ret.map(String::from),
            };
            let answers = if answered {
                vec![DecisionAnswer {
                    id: "2026-12-26T10-01-00.000Z__earv1".into(),
                    author: "earv1".into(),
                    ts: "2026-12-26T10-01-00.000Z".into(),
                    text: "1 (Yes)".into(),
                }]
            } else {
                vec![]
            };
            Decision {
                meta,
                raw_body: "Pick?".into(),
                message: "Pick?".into(),
                options: vec![],
                recommended: None,
                answers,
            }
        };

        let d1 = make("dc_00000001", Some("tk_1"), Some("Doing"), false);
        let d2_open = make("dc_00000002", Some("tk_1"), Some("Doing"), false);
        let d2_ans = make("dc_00000002", Some("tk_1"), Some("Doing"), true);
        let d_other = make("dc_00000003", Some("tk_2"), Some("Todo"), false);

        // Another open decision on same ticket blocks auto-return.
        assert_eq!(
            should_auto_return_ticket(&d1, [&d1, &d2_open, &d_other], "Needs Decision"),
            None
        );
        // Once the other decision on tk_1 is answered, answering d1 returns tk_1 to Doing.
        assert_eq!(
            should_auto_return_ticket(&d1, [&d1, &d2_ans, &d_other], "needs decision"),
            Some("Doing".to_string())
        );
        // Ticket not in Needs Decision -> no auto-return.
        assert_eq!(
            should_auto_return_ticket(&d1, [&d1, &d2_ans], "Review"),
            None
        );
        // No return_column -> no auto-return.
        let d_noret = make("dc_00000004", Some("tk_1"), None, false);
        assert_eq!(
            should_auto_return_ticket(&d_noret, [&d_noret], "Needs Decision"),
            None
        );
    }
}
