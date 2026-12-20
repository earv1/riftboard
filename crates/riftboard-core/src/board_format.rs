//! Canonical kanban board file parsers and serializers (parity with `src/boardFormat.ts`,
//! `src/boardName.ts`, and `src/ticketRow.ts`).
//!
//! Pure, sans-I/O, wasm32-safe. Uses `riftpipe_core::file_types::record` for canonical `row.toml`
//! serialization and `riftpipe_core::sync::board_meta` for `riftpipe-board.toml` metadata.

use std::collections::BTreeMap;

use riftpipe_core::file_types::manifest::{FieldType, TableSpec};
use riftpipe_core::file_types::record::{self, Field, Fields};
use riftpipe_core::sync::board_meta;
use serde::{Deserialize, Serialize};

use crate::assignee::ASSIGNEE_FIELD;
use crate::subtasks::{subtask_progress, SubtaskProgress};
use crate::tags::tags_from_row;

/// Synced board metadata filename (`riftpipe-board.toml`).
pub const BOARD_NAME_FILE: &str = board_meta::BOARD_FILE;
pub const BOARD_MD_FILE: &str = "board.md";
pub const CARD_MD_FILE: &str = "card.md";
pub const ROW_FILE: &str = record::rows::ROW_FILE;
/// Default columns when `board.md` is absent.
pub const DEFAULT_COLUMNS: &[&str] = &["Todo", "Doing", "Done"];
/// Column name for cards whose `row.toml` does not place them on the board. Never written to disk.
pub const UNKNOWN_COLUMN: &str = "Unknown";

/// The `tickets` table specification (parity with `src/ticketRow.ts` `TICKETS`).
pub fn tickets_table_spec() -> TableSpec {
    let mut fields = BTreeMap::new();
    fields.insert("column".to_string(), FieldType::String);
    fields.insert("position".to_string(), FieldType::Int);
    fields.insert("done".to_string(), FieldType::Bool);
    fields.insert("assignee".to_string(), FieldType::String);
    TableSpec {
        name: "tickets".to_string(),
        dir: None,
        fields,
        text: vec!["card".to_string()],
        index: vec!["column".to_string()],
    }
}

/// Parsed `board.md` contents.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoardMd {
    pub title: String,
    pub columns: Vec<String>,
    pub repo: Option<String>,
}

/// Why a live card's `row.toml` does not place it on its board.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum RowProblem {
    RowMissing,
    RowUnreadable,
    ColumnMissing,
    ColumnUnknown { column: String },
}

/// One card's scalar fields parsed from `row.toml` (or legacy `meta.toml`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CardMeta {
    pub column: Option<String>,
    pub position: i64,
    pub done: bool,
    pub assignee: Option<String>,
}

/// One comment file (`comments/<ts>__<author>.md`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Comment {
    pub id: String,
    pub author: String,
    pub ts: String,
    pub text: String,
}

/// A parsed kanban card.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Card {
    pub id: String,
    pub title: String,
    pub column: String,
    pub position: i64,
    pub done: bool,
    pub tags: Vec<String>,
    pub assignee: Option<String>,
    pub description: String,
    pub subtasks: SubtaskProgress,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub row_problem: Option<RowProblem>,
}

/// Typed value for canonical `row.toml` serialization and patching.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RowFieldValue {
    Str(String),
    Int(i64),
    Bool(bool),
}

/// Structural fields a card patch may change (parity with `src/ticketRow.ts` `structuralChanges`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StructuralPatch {
    pub column: Option<String>,
    pub position: Option<i64>,
    pub done: Option<bool>,
}

impl StructuralPatch {
    pub fn to_changes(&self) -> BTreeMap<String, Option<RowFieldValue>> {
        let mut out = BTreeMap::new();
        if let Some(col) = &self.column {
            out.insert("column".to_string(), Some(RowFieldValue::Str(col.clone())));
        }
        if let Some(pos) = self.position {
            out.insert("position".to_string(), Some(RowFieldValue::Int(pos)));
        }
        if let Some(done) = self.done {
            out.insert("done".to_string(), Some(RowFieldValue::Bool(done)));
        }
        out
    }
}

/// The board's Done column: the one named `"Done"` (any case), else the last; `None` when empty.
pub fn done_column(columns: &[String]) -> Option<&str> {
    columns
        .iter()
        .find(|c| c.eq_ignore_ascii_case("done"))
        .or_else(|| columns.last())
        .map(String::as_str)
}

/// Whether `column` is `columns`' Done column.
pub fn is_done_column(columns: &[String], column: &str) -> bool {
    done_column(columns) == Some(column)
}

/// First markdown `# ` heading, trimmed; `None` if none.
pub fn first_heading(text: &str) -> Option<String> {
    for raw in text.split('\n') {
        let line = raw.trim_end();
        if let Some(rest) = line.strip_prefix("# ") {
            let h = rest.trim();
            if !h.is_empty() {
                return Some(h.to_string());
            }
        }
    }
    None
}

/// A GitHub repository `owner/name` as GitHub allows them.
pub fn is_valid_repo(s: &str) -> bool {
    let Some((owner, name)) = s.split_once('/') else {
        return false;
    };
    if name.contains('/') {
        return false;
    }
    if owner.is_empty() || owner.len() > 39 {
        return false;
    }
    let ob = owner.as_bytes();
    if !ob[0].is_ascii_alphanumeric() {
        return false;
    }
    if !ob.iter().all(|&b| b.is_ascii_alphanumeric() || b == b'-') {
        return false;
    }
    if name.is_empty() || name.len() > 100 || name == "." || name == ".." {
        return false;
    }
    name.bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'_' || b == b'-')
}

/// Parse `board.md` -> title, ordered unique columns (case-insensitive dedup keeping first),
/// and optional `repo: owner/name`.
pub fn parse_board_md(text: &str) -> BoardMd {
    let title = first_heading(text).unwrap_or_else(|| "Board".to_string());
    let mut columns: Vec<String> = Vec::new();
    let mut repo: Option<String> = None;

    for raw in text.split('\n') {
        let line = raw.trim_end();
        if let Some(rest) = line.strip_prefix("- ") {
            let c = rest.trim();
            if !c.is_empty() && !columns.iter().any(|k| k.eq_ignore_ascii_case(c)) {
                columns.push(c.to_string());
            }
        }
        if repo.is_none() {
            if let Some(rest) = line.strip_prefix("repo:") {
                let candidate = rest.trim_start();
                if !candidate.is_empty()
                    && !candidate.chars().any(char::is_whitespace)
                    && is_valid_repo(candidate)
                {
                    repo = Some(candidate.to_string());
                }
            }
        }
    }

    BoardMd {
        title,
        columns,
        repo,
    }
}

/// Serialize title + columns -> `board.md` text (parity with `src/boardFormat.ts` `boardMd`).
pub fn board_md<S: AsRef<str>>(title: &str, columns: &[S]) -> String {
    let mut out = format!("# {title}\n\n");
    for c in columns {
        out.push_str("- ");
        out.push_str(c.as_ref());
        out.push('\n');
    }
    out
}

/// Serialize title + optional `repo: owner/name` + columns -> `board.md` text.
pub fn board_md_with_repo<S: AsRef<str>>(
    title: &str,
    columns: &[S],
    repo: Option<&str>,
) -> String {
    let mut out = format!("# {title}\n\n");
    if let Some(r) = repo.filter(|r| is_valid_repo(r)) {
        out.push_str("repo: ");
        out.push_str(r);
        out.push_str("\n\n");
    }
    for c in columns {
        out.push_str("- ");
        out.push_str(c.as_ref());
        out.push('\n');
    }
    out
}

/// Split `card.md` into `(title, description)`.
pub fn split_card_md(text: &str) -> (String, String) {
    let lines: Vec<&str> = text.split('\n').collect();
    let mut title = String::new();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i].trim_end();
        if let Some(rest) = line.strip_prefix("# ") {
            let trimmed = rest.trim();
            if !trimmed.is_empty() {
                title = trimmed.to_string();
                i += 1;
                break;
            }
        }
        i += 1;
    }
    let body = lines[i.min(lines.len())..].join("\n");
    let description = body.trim_start_matches('\n').trim_end().to_string();
    (title, description)
}

/// Serialize title + description -> `card.md` text.
pub fn card_md(title: &str, description: &str) -> String {
    if description.trim().is_empty() {
        format!("# {title}\n")
    } else {
        format!("# {title}\n\n{}\n", description.trim_end())
    }
}

/// `description` with a block appended after a blank line: `## <heading>\n\n<text>` when a
/// non-blank heading is given, else `<text>`.
pub fn append_section(description: &str, text: &str, heading: Option<&str>) -> String {
    let block = match heading.map(str::trim).filter(|h| !h.is_empty()) {
        Some(h) => format!("## {h}\n\n{}", text.trim()),
        None => text.trim().to_string(),
    };
    let base = description.trim_end();
    if base.is_empty() {
        block
    } else {
        format!("{base}\n\n{block}")
    }
}

/// Strip surrounding quotes from a TOML basic string and unescape `\\` / `\"` (any `\x` -> `x`).
fn unquote_meta_str(v: &str) -> String {
    let inner = if v.len() >= 2 && v.starts_with('"') && v.ends_with('"') {
        &v[1..v.len() - 1]
    } else {
        v
    };
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            if let Some(next) = chars.next() {
                out.push(next);
            } else {
                out.push('\\');
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Parse a card's `row.toml` (or legacy `meta.toml`) into its four scalar fields.
/// Uses `riftpipe_core::file_types::record::parse` for key/value extraction.
pub fn parse_meta(text: &str) -> CardMeta {
    let raw = record::parse(text.as_bytes());
    let column = raw.get("column").and_then(|v| {
        let s = unquote_meta_str(v);
        if s.is_empty() { None } else { Some(s) }
    });
    let position = raw
        .get("position")
        .and_then(|v| v.parse::<i64>().ok())
        .unwrap_or(0);
    let done = raw.get("done").is_some_and(|v| v == "true");
    let assignee = raw.get(ASSIGNEE_FIELD).and_then(|v| {
        let s = unquote_meta_str(v);
        if s.is_empty() { None } else { Some(s) }
    });
    CardMeta {
        column,
        position,
        done,
        assignee,
    }
}

/// Encode a [`RowFieldValue`] as a canonical `row.toml` value token.
pub fn encode_row_value(val: &RowFieldValue) -> String {
    match val {
        RowFieldValue::Bool(b) => b.to_string(),
        RowFieldValue::Int(i) => i.to_string(),
        RowFieldValue::Str(s) => {
            let mut out = String::with_capacity(s.len() + 2);
            out.push('"');
            for ch in s.chars() {
                match ch {
                    '\\' => out.push_str("\\\\"),
                    '"' => out.push_str("\\\""),
                    '\n' => out.push_str("\\n"),
                    '\r' => out.push_str("\\r"),
                    '\t' => out.push_str("\\t"),
                    c => out.push(c),
                }
            }
            out.push('"');
            out
        }
    }
}

/// Serialize a raw `key -> encoded value` map to canonical `row.toml` text using
/// `riftpipe_core::file_types::record::materialize` (sorted keys, `key = value\n`).
pub fn serialize_row_raw(raw: &BTreeMap<String, String>) -> String {
    let fields: Fields = raw
        .iter()
        .map(|(k, v)| {
            (
                k.clone(),
                Field {
                    value: Some(v.clone()),
                    version: 1,
                },
            )
        })
        .collect();
    String::from_utf8(record::materialize(&fields)).expect("row fields are valid UTF-8")
}

/// Apply a field patch (`Some(v)` = set, `None` = delete) onto existing `row.toml` text,
/// preserving untouched fields and returning canonical `row.toml` text.
pub fn patch_row_text(
    existing: &str,
    changes: &BTreeMap<String, Option<RowFieldValue>>,
) -> String {
    let mut raw = record::parse(existing.as_bytes());
    for (k, v) in changes {
        match v {
            Some(val) => {
                raw.insert(k.clone(), encode_row_value(val));
            }
            None => {
                raw.remove(k);
            }
        }
    }
    serialize_row_raw(&raw)
}

/// Build a card from its files' text on a board with `columns`.
/// `done` comes from the column (`is_done_column`), not the stored flag.
pub fn card_from_files(
    id: &str,
    card_md_text: &str,
    meta_text: &str,
    columns: &[String],
) -> Card {
    let meta = parse_meta(meta_text);
    let column = meta
        .column
        .unwrap_or_else(|| columns.first().cloned().unwrap_or_else(|| "Todo".to_string()));
    let (_parsed_title, description) = split_card_md(card_md_text);
    let title = first_heading(card_md_text).unwrap_or_else(|| id.to_string());
    let subtasks = subtask_progress(&description);
    let done = is_done_column(columns, &column);
    Card {
        id: id.to_string(),
        title,
        column,
        position: meta.position,
        done,
        tags: tags_from_row(meta_text),
        assignee: meta.assignee,
        description,
        subtasks,
        row_problem: None,
    }
}

fn is_valid_row_key(k: &str) -> bool {
    !k.is_empty()
        && k.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// Why `row_text` (`None` when the card has no `row.toml` or legacy `meta.toml`) doesn't place
/// the card on a board with `columns`, or `None` when its `column` is one of them.
pub fn row_problem(row_text: Option<&str>, columns: &[String]) -> Option<RowProblem> {
    let text = match row_text {
        None => return Some(RowProblem::RowMissing),
        Some(t) => t,
    };
    let meta = parse_meta(text);
    if let Some(col) = &meta.column {
        if columns.iter().any(|c| c == col) {
            return None;
        }
    }
    let mut malformed = false;
    for raw in text.split('\n') {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (key, value) = match line.split_once('=') {
            Some((k, v)) => (k.trim(), v.trim()),
            None => ("", ""),
        };
        let unclosed_column =
            key == "column" && value.starts_with('"') && (value.len() < 2 || !value.ends_with('"'));
        if !is_valid_row_key(key) || unclosed_column {
            malformed = true;
        }
    }
    if malformed {
        return Some(RowProblem::RowUnreadable);
    }
    match meta.column {
        None => Some(RowProblem::ColumnMissing),
        Some(column) => Some(RowProblem::ColumnUnknown { column }),
    }
}

/// Human-readable short reason for a card in the Unknown column (parity with `rowProblemText`).
pub fn row_problem_text(problem: &RowProblem) -> String {
    match problem {
        RowProblem::RowMissing => "row.toml missing".to_string(),
        RowProblem::RowUnreadable => "row.toml unreadable".to_string(),
        RowProblem::ColumnMissing => "column missing".to_string(),
        RowProblem::ColumnUnknown { column } => {
            format!("column \u{201c}{column}\u{201d} doesn't exist")
        }
    }
}

/// A live card (`tickets/<id>/`) from its files: places broken rows in [`UNKNOWN_COLUMN`], open,
/// with `row_problem` set.
pub fn live_card_from_files(
    id: &str,
    card_md_text: &str,
    row_text: Option<&str>,
    columns: &[String],
) -> Card {
    let mut card = card_from_files(id, card_md_text, row_text.unwrap_or(""), columns);
    if let Some(problem) = row_problem(row_text, columns) {
        card.column = UNKNOWN_COLUMN.to_string();
        card.done = false;
        card.row_problem = Some(problem);
    }
    card
}

/// Sanitize an author into a filename-safe slug `[a-z0-9-]+`, or `"anon"`.
pub fn sanitize_author(author: &str) -> String {
    let mut out = String::with_capacity(author.len());
    let mut prev_dash = false;
    for ch in author.to_lowercase().chars() {
        if ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '-' {
            out.push(ch);
            prev_dash = false;
        } else if !prev_dash {
            out.push('-');
            prev_dash = true;
        }
    }
    let slug = out.trim_matches('-');
    if slug.is_empty() {
        "anon".to_string()
    } else {
        slug.to_string()
    }
}

/// Parse a comment filename or stem `<ts>__<author>[.md]` -> `(ts, author)`.
pub fn parse_comment_name(name_or_stem: &str) -> Option<(String, String)> {
    let stem = name_or_stem.strip_suffix(".md").unwrap_or(name_or_stem);
    let (ts, author) = stem.split_once("__")?;
    Some((ts.to_string(), author.to_string()))
}

/// Format a comment filename `<ts-safe>__<author-slug>.md` from an explicit ISO-8601 timestamp
/// (`:` replaced with `-`) and author name.
pub fn comment_filename(now_iso: &str, author: &str) -> String {
    let safe_ts = now_iso.replace(':', "-");
    let slug = sanitize_author(author);
    format!("{safe_ts}__{slug}.md")
}

/// Parse a comment file into a [`Comment`] given its filename (or stem) and body text.
pub fn parse_comment(name_or_stem: &str, text: &str) -> Option<Comment> {
    let stem = name_or_stem.strip_suffix(".md").unwrap_or(name_or_stem);
    let (ts, author) = parse_comment_name(stem)?;
    Some(Comment {
        id: stem.to_string(),
        author,
        ts,
        text: text.to_string(),
    })
}

/// Make a user-supplied filename safe as one path segment (parity with `sanitizeFileName`).
pub fn sanitize_file_name(name: &str) -> String {
    let mapped: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let trimmed = mapped.trim_start_matches('.');
    let cut: String = trimmed.chars().take(100).collect();
    if cut.is_empty() {
        "file".to_string()
    } else {
        cut
    }
}

// ---------------------------------------------------------------------------
// `riftpipe-board.toml` helpers (delegating to `riftpipe_core::sync::board_meta`)
// ---------------------------------------------------------------------------

/// Clean and validate a board name (trimmed, whitespace collapsed, `<= 80` chars).
pub fn clean_board_name(raw: &str) -> Result<String, String> {
    board_meta::clean_name(raw)
}

/// Render `riftpipe-board.toml` text for a clean board name (`name = "<escaped>"\n`).
pub fn render_board_name(name: &str) -> String {
    board_meta::render(name)
}

/// Parse the board name from `riftpipe-board.toml` text, or `None` if absent/blank/invalid.
pub fn parse_board_name(text: &str) -> Option<String> {
    board_meta::parse(text)
}

/// 8-hex-char public board topic fingerprint.
pub fn topic_fingerprint(topic: &[u8; 32]) -> String {
    board_meta::topic_fingerprint(topic)
}

/// Whether `slug` is a valid board slug.
pub fn is_valid_board_slug(slug: &str) -> bool {
    board_meta::is_valid_slug(slug)
}

/// Slugify a board name into a valid board slug (or `""`).
pub fn slugify_board_name(name: &str) -> String {
    board_meta::slugify(name)
}
