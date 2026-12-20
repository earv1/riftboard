//! Card tags — pure helpers (parity with `src/tags.ts`).
//!
//! Each tag is one per-field LWW register in `tickets/<id>/row.toml`:
//! `tag-<name> = true` (removing a tag deletes the field).

use std::collections::{BTreeMap, BTreeSet};

/// The tag agents' new cards get; grooming a card removes it.
pub const UNGROOMED: &str = "ungroomed";
/// Tag marking a card that awaits an owner decision.
pub const OWNER_DECISION: &str = "owner-decision";
pub const TAG_FIELD_PREFIX: &str = "tag-";
pub const MAX_TAG_LEN: usize = 32;

/// User input -> a normalized tag name (`"#Needs Review"` -> `"needs-review"`); may be `""`.
pub fn normalize_tag(raw: &str) -> String {
    let trimmed = raw.trim().trim_start_matches('#');
    let mut out = String::with_capacity(trimmed.len().min(MAX_TAG_LEN));
    let mut prev_dash = true;
    for ch in trimmed.chars() {
        let lower = ch.to_ascii_lowercase();
        if lower.is_ascii_lowercase() || lower.is_ascii_digit() {
            out.push(lower);
            prev_dash = false;
        } else if !prev_dash {
            out.push('-');
            prev_dash = true;
        }
    }
    let trimmed = out.trim_matches('-');
    let cut = &trimmed[..trimmed.len().min(MAX_TAG_LEN)];
    cut.trim_end_matches('-').to_string()
}

/// Whether `t` is a valid normalized tag (`^[a-z0-9](?:[a-z0-9-]*[a-z0-9])?$`, `<= MAX_TAG_LEN`).
pub fn is_valid_tag(t: &str) -> bool {
    if t.is_empty() || t.len() > MAX_TAG_LEN {
        return false;
    }
    let bytes = t.as_bytes();
    let is_alnum = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit();
    if !is_alnum(bytes[0]) || !is_alnum(bytes[bytes.len() - 1]) {
        return false;
    }
    bytes.iter().all(|&b| is_alnum(b) || b == b'-')
}

/// The `row.toml` field name holding `tag`.
pub fn tag_field(tag: &str) -> String {
    format!("{TAG_FIELD_PREFIX}{tag}")
}

/// The tags in a `row.toml` text: every `tag-<valid> = true` line, sorted and unique.
pub fn tags_from_row(text: &str) -> Vec<String> {
    let mut out = BTreeSet::new();
    for line in text.lines() {
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let k = k.trim();
        let v = v.trim();
        if !k.starts_with(TAG_FIELD_PREFIX) || v != "true" {
            continue;
        }
        let t = &k[TAG_FIELD_PREFIX.len()..];
        if is_valid_tag(t) {
            out.insert(t.to_string());
        }
    }
    out.into_iter().collect()
}

/// Normalize + validate tag inputs (errors with `invalid tag “<raw>”`), unique and sorted.
pub fn clean_tags<S: AsRef<str>>(raw: &[S]) -> Result<Vec<String>, String> {
    let mut out = BTreeSet::new();
    for r in raw {
        let raw_s = r.as_ref();
        let t = normalize_tag(raw_s);
        if !is_valid_tag(&t) {
            return Err(format!("invalid tag \u{201c}{raw_s}\u{201d}"));
        }
        out.insert(t);
    }
    Ok(out.into_iter().collect())
}

/// Row fields for a new card's tags: `{ "tag-a": true, ... }`.
pub fn tag_row_fields<S: AsRef<str>>(tags: &[S]) -> Result<BTreeMap<String, bool>, String> {
    let cleaned = clean_tags(tags)?;
    Ok(cleaned.into_iter().map(|t| (tag_field(&t), true)).collect())
}

/// Patch returned by [`tag_changes`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TagChanges {
    /// `Some(true)` = add field, `None` = delete field.
    pub changes: BTreeMap<String, Option<bool>>,
    /// Tags actually added (sorted).
    pub added: Vec<String>,
    /// Tags actually removed (sorted).
    pub removed: Vec<String>,
}

/// Compute the row patch for adding `add` and removing `remove` on a card currently tagged `current`.
///
/// Errors if any tag is invalid or appears in both `add` and `remove`.
pub fn tag_changes<S1: AsRef<str>, S2: AsRef<str>>(
    current: &[String],
    add: &[S1],
    remove: &[S2],
) -> Result<TagChanges, String> {
    let a = clean_tags(add)?;
    let r = clean_tags(remove)?;
    if let Some(both) = a.iter().find(|t| r.contains(t)) {
        return Err(format!("tag \u{201c}{both}\u{201d} is both added and removed"));
    }
    let added: Vec<String> = a.into_iter().filter(|t| !current.contains(t)).collect();
    let removed: Vec<String> = r.into_iter().filter(|t| current.contains(t)).collect();
    let mut changes = BTreeMap::new();
    for t in &added {
        changes.insert(tag_field(t), Some(true));
    }
    for t in &removed {
        changes.insert(tag_field(t), None);
    }
    Ok(TagChanges {
        changes,
        added,
        removed,
    })
}

/// A tag filter: `""` = any card, `"<tag>"` = cards with it, `"!<tag>"` = cards without it.
pub fn matches_tag_filter(tags: &[String], filter: &str) -> bool {
    if filter.is_empty() {
        return true;
    }
    if let Some(neg) = filter.strip_prefix('!') {
        !tags.iter().any(|t| t == neg)
    } else {
        tags.iter().any(|t| t == filter)
    }
}

/// Every unique tag across all slices, sorted.
pub fn all_tags<'a>(tag_lists: impl IntoIterator<Item = &'a [String]>) -> Vec<String> {
    let mut out = BTreeSet::new();
    for list in tag_lists {
        for t in list {
            out.insert(t.clone());
        }
    }
    out.into_iter().collect()
}
