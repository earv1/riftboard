//! Incremental board reload planner (parity with `src/boardCore.ts` `changedCardIds`/`cardsToReread`
//! and `docs/tui-design.md` §2).

use std::collections::BTreeSet;

/// Minimum card-count threshold before falling back to a full board reload.
pub const INCREMENTAL_CARD_FLOOR: usize = 16;

/// Result of planning a reload from a batch of board-relative changed paths.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReloadPlan {
    /// All paths were ignored (dot-temp, lock, `.riftpipe-sync/` internals); nothing to reload.
    Noop,
    /// Only these card ids need to be reread.
    Cards(BTreeSet<String>),
    /// Full board reload required (`board.md`, `riftpipe-board.toml`, bulk resync, or non-card path).
    Full,
}

/// Normalize a board-relative path to forward slashes with no leading `./` or `/`.
fn normalize_rel_path(raw: &str) -> String {
    let mut s = raw.replace('\\', "/");
    while let Some(stripped) = s.strip_prefix("./") {
        s = stripped.to_string();
    }
    while let Some(stripped) = s.strip_prefix('/') {
        s = stripped.to_string();
    }
    s
}

/// Whether a board-relative watcher path is internal/ephemeral and should be ignored:
/// - `.riftpipe-sync/...`, `.riftpipe-sync.json`, `.riftpipe-peer.lock`
/// - any path segment starting with `.riftboard-tmp`
/// - any dotfile lock (`.*.lock`) or macOS AppleDouble (`._*`)
pub fn is_ignored_watch_path(raw: &str) -> bool {
    let p = normalize_rel_path(raw);
    if p.is_empty() {
        return true;
    }
    if p == ".riftpipe-sync"
        || p.starts_with(".riftpipe-sync/")
        || p == ".riftpipe-sync.json"
        || p == ".riftpipe-peer.lock"
    {
        return true;
    }
    for segment in p.split('/') {
        if segment.starts_with(".riftboard-tmp")
            || segment.starts_with("._")
            || (segment.starts_with('.') && segment.ends_with(".lock"))
        {
            return true;
        }
    }
    false
}

/// Extract a card id from `tickets/<id>/...` or `archive/<id>/...`.
/// Returns `None` if the path is not inside a card directory or if `<id>` starts with `.`.
fn card_id_from_path(p: &str) -> Option<&str> {
    let rest = p
        .strip_prefix("tickets/")
        .or_else(|| p.strip_prefix("archive/"))?;
    let (id, tail) = rest.split_once('/')?;
    if id.is_empty() || id.starts_with('.') || tail.is_empty() {
        return None;
    }
    Some(id)
}

/// Plan an incremental reload from a batch of board-relative paths.
///
/// - Filters out dot-temp / lock / `.riftpipe-sync/` paths.
/// - Extracts card ids from `tickets/<id>/...` and `archive/<id>/...`.
/// - Falls back to `None` (full reload) on `board.md`, `riftpipe-board.toml`, any other non-ignored
///   non-card path, or when the number of changed cards exceeds `max(16, total_cards / 2)`.
/// - Returns `Some(empty)` when all paths were ignored (or `paths` was empty).
pub fn changed_card_ids<S: AsRef<str>>(
    paths: impl IntoIterator<Item = S>,
    total_cards: usize,
) -> Option<BTreeSet<String>> {
    let mut ids = BTreeSet::new();
    for raw in paths {
        let p = normalize_rel_path(raw.as_ref());
        if is_ignored_watch_path(&p) {
            continue;
        }
        if p == "board.md" || p == "riftpipe-board.toml" {
            return None;
        }
        let id = card_id_from_path(&p)?;
        ids.insert(id.to_string());
    }
    let threshold = INCREMENTAL_CARD_FLOOR.max(total_cards / 2);
    if ids.len() > threshold {
        return None;
    }
    Some(ids)
}

/// Convenience wrapper returning a typed [`ReloadPlan`].
pub fn plan_reload<S: AsRef<str>>(
    paths: impl IntoIterator<Item = S>,
    total_cards: usize,
) -> ReloadPlan {
    match changed_card_ids(paths, total_cards) {
        None => ReloadPlan::Full,
        Some(ids) if ids.is_empty() => ReloadPlan::Noop,
        Some(ids) => ReloadPlan::Cards(ids),
    }
}
