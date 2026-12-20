//! Structured `## Decision[: <slug>]` parser, answer comment formatter, and open/answered
//! matcher (`docs/tui-design.md` §3).
//!
//! Pure, sans-I/O, wasm32-safe.

use serde::{Deserialize, Serialize};

use crate::tags::OWNER_DECISION;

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
    if rest.len() < "decision".len() || !rest[.."decision".len()].eq_ignore_ascii_case("decision") {
        return None;
    }
    let tail = &rest["decision".len()..];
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
        if s.len() >= prefix.len() && s[..prefix.len()].eq_ignore_ascii_case(prefix) {
            s = s[prefix.len()..].trim_start();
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
    if first_line.len() < "decision".len()
        || !first_line[.."decision".len()].eq_ignore_ascii_case("decision")
    {
        return false;
    }
    let rest = &first_line["decision".len()..];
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
