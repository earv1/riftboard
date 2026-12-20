//! A card's assignee — pure helpers (parity with `src/assignee.ts`).
//!
//! Stored as `assignee = "<name>"` in `tickets/<id>/row.toml` (absent = unassigned).

use std::collections::BTreeSet;

/// The `row.toml` field holding the assignee.
pub const ASSIGNEE_FIELD: &str = "assignee";
/// The assignee meaning every session.
pub const EVERYONE: &str = "everyone";
pub const MAX_ASSIGNEE_LEN: usize = 64;

fn has_disallowed_control_char(raw: &str) -> bool {
    raw.chars().any(|c| {
        let code = c as u32;
        (code <= 0x08)
            || code == 0x0b
            || code == 0x0c
            || (0x0e..=0x1f).contains(&code)
            || code == 0x7f
    })
}

/// User input -> an assignee: trimmed, inner whitespace runs collapsed to one space;
/// `Ok(None)` for empty (= unassigned). Errors on control characters or `> MAX_ASSIGNEE_LEN` chars.
pub fn clean_assignee(raw: &str) -> Result<Option<String>, String> {
    if has_disallowed_control_char(raw) {
        return Err(format!("invalid assignee \u{201c}{raw}\u{201d}"));
    }
    let name = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if name.is_empty() {
        return Ok(None);
    }
    if name.chars().count() > MAX_ASSIGNEE_LEN {
        return Err(format!(
            "invalid assignee \u{201c}{raw}\u{201d} (at most {MAX_ASSIGNEE_LEN} characters)"
        ));
    }
    Ok(Some(name))
}

/// The names the assignee picker offers: `everyone`, then the device's board names
/// (sorted, unique, `everyone` not repeated).
pub fn assignee_choices<S: AsRef<str>>(board_names: &[S]) -> Vec<String> {
    let mut names = BTreeSet::new();
    for raw in board_names {
        let trimmed = raw.as_ref().trim();
        if !trimmed.is_empty() && trimmed != EVERYONE {
            names.insert(trimmed.to_string());
        }
    }
    let mut out = Vec::with_capacity(names.len() + 1);
    out.push(EVERYONE.to_string());
    out.extend(names);
    out
}
