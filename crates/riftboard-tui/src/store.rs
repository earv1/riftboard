//! Multi-board live store, `seen.json` atomic persistence, and debounced `notify` watcher.
//!
//! Uses `riftpipe` public library APIs directly for board discovery (`boards::list`), sync health
//! (`boards::run`, `sync::status`, `sync::control`), and event logs (`sync::events`), and
//! `riftboard-core` for all kanban domain parsing, incremental reload planning, and unread state.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use notify::{Config as NotifyConfig, Event as NotifyEvent, RecommendedWatcher, RecursiveMode, Watcher};
use riftboard_core::board_format::{
    card_from_files, card_md, comment_filename, done_column, is_done_column,
    live_card_from_files, parse_board_md, parse_comment, patch_row_text, split_card_md, Card,
    Comment, RowFieldValue, StructuralPatch, BOARD_MD_FILE, BOARD_NAME_FILE, CARD_MD_FILE,
    DEFAULT_COLUMNS, ROW_FILE,
};
use riftboard_core::capture::tui_capture_config;
use riftboard_core::decisions::{
    answer_filename, card_has_open_decision, format_decision_answer_option,
    format_decision_answer_text, format_decision_option, format_decision_text, open_decisions,
    parse_decision_answer, parse_decision_md, parse_decision_meta, render_decision_meta,
    resolves_last_open_decision, should_auto_return_ticket, Decision, DecisionAnswer,
    DecisionBlock, DECISIONS_DIR, DECISION_ANSWERS_DIR, DECISION_MD_FILE, DECISION_META_FILE,
};
use riftboard_core::reload::{plan_reload, ReloadPlan};
use riftboard_core::seen::{
    is_changed, last_change_by_card, last_change_by_others, parse_iso_ms, CardEvent, SeenStore,
};
use riftboard_core::subtasks::{parse_subtasks, set_subtask_done_matching};
use riftboard_core::tags::{clean_tags, tag_changes, TagChanges, OWNER_DECISION};
use riftboard_core::views::{CardViewItem, TuiConfig};
use riftboard_boards::list::{BoardEntry, BoardList, LIST_FILE};
use riftboard_boards::meta::read_name;
use riftboard_boards::run::{
    board_status_report, dir_topic, read_run_status, RunStatus, RUN_LOCK_FILE, RUN_STATUS_FILE,
};
use riftpipe::sync::capture_fs::CaptureStore;
use riftpipe::sync::control::{lock_held, peer_running, unix_now_secs, PEER_LOCK_FILE};
use riftpipe::sync::events::{append_event, device_id_for, install_id, read_events};
use riftpipe::sync::status::{read_sync_status, SYNC_FILE};
use riftpipe_core::sync::board_meta::topic_fingerprint;
use riftpipe_core::sync::capture::{diff_snapshots, extract_snapshot};
use riftpipe_core::sync::status::{sync_health, SyncHealth, SyncHealthInputs, SyncHealthState};

use crate::actions::card_share_link;
use crate::config::{effective_author, load_tui_config, ResolvedConfig};

/// Default watcher debounce window (ms) matching `docs/tui-design.md` §2.
pub const WATCH_DEBOUNCE_MS: u64 = 75;

/// Safety-net full rescan interval (seconds) in case the OS watcher drops an event.
pub const SAFETY_RESCAN_SECS: u64 = 30;

static TMP_COUNTER: AtomicU64 = AtomicU64::new(1);

/// Format Unix seconds + milliseconds as `YYYY-MM-DDTHH:MM:SS.mmmZ`.
pub fn unix_time_to_iso8601(secs: u64, millis: u32) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let hour = rem / 3_600;
    let min = (rem % 3_600) / 60;
    let sec = rem % 60;
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{min:02}:{sec:02}.{millis:03}Z")
}

/// Format Unix seconds as `YYYY-MM-DDTHH:MM:SS.000Z`.
pub fn unix_secs_to_iso8601(secs: u64) -> String {
    unix_time_to_iso8601(secs, 0)
}

/// Current UTC time as `YYYY-MM-DDTHH:MM:SS.mmmZ`.
pub fn now_iso8601() -> String {
    let dur = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    unix_time_to_iso8601(dur.as_secs(), dur.subsec_millis())
}

/// Howard Hinnant's civil-from-days algorithm (inverse of `days_from_civil`).
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    (year, m as u32, d as u32)
}

/// Discovered board source before loading its files.
#[derive(Debug, Clone)]
pub struct DiscoveredBoard {
    pub slug: String,
    pub dir: PathBuf,
    pub listed: Option<BoardEntry>,
}

/// Full in-memory record for one card on a board.
#[derive(Debug, Clone)]
pub struct StoredCard {
    pub card: Card,
    pub archived: bool,
    pub comments: Vec<Comment>,
    pub attachments: Vec<String>,
    pub open_decisions: Vec<DecisionBlock>,
    pub has_open_decision: bool,
    pub open_decision_count: usize,
    pub updated: Option<String>,
    pub last_change_by_others: Option<String>,
    pub unread: bool,
}

/// Full in-memory state for one board.
#[derive(Debug, Clone)]
pub struct BoardData {
    pub slug: String,
    pub name: String,
    pub dir: PathBuf,
    pub listed: Option<BoardEntry>,
    pub columns: Vec<String>,
    pub repo: Option<String>,
    /// 8-hex board topic fingerprint when synced via riftpipe.
    pub fingerprint: Option<String>,
    /// Board topic fingerprint (`topic_fingerprint`), or `slug:<slug>` fallback for unsynced local boards.
    pub seen_key: String,
    pub sync_health: SyncHealth,
    /// Live cards (`tickets/<id>/`), keyed by card id.
    pub cards: BTreeMap<String, StoredCard>,
    /// Archived cards (`archive/<id>/`), keyed by card id.
    pub archived_cards: BTreeMap<String, StoredCard>,
    /// First-class decision/question artifacts (`decisions/<dc_id>/`), keyed by decision id.
    pub decisions: BTreeMap<String, Decision>,
}

/// Aggregate sync badge across one or more boards.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SyncBadge {
    /// Connected to at least one peer (`●N`).
    Synced { peers: usize },
    /// Running peer(s), no neighbors connected yet (`○`).
    Offline,
    /// Local edits held (`!`).
    Held { reason: String },
    /// Sync daemon stopped or no peer running (`!`).
    Stopped,
}

impl SyncBadge {
    /// Compact badge text for the narrow-pane header.
    pub fn label(&self) -> String {
        match self {
            SyncBadge::Synced { peers } => format!("●{peers}"),
            SyncBadge::Offline => "○".to_string(),
            SyncBadge::Held { .. } | SyncBadge::Stopped => "!".to_string(),
        }
    }

    /// Short human-readable status note for the footer/status bar when not synced.
    pub fn short_status(&self) -> Option<&str> {
        match self {
            SyncBadge::Synced { .. } => None,
            SyncBadge::Offline => Some("offline"),
            SyncBadge::Held { .. } => Some("sync held"),
            SyncBadge::Stopped => Some("sync stopped"),
        }
    }
}

/// Compute a [`SyncBadge`] from a single board's [`SyncHealth`].
pub fn badge_from_health(h: &SyncHealth) -> SyncBadge {
    match h.state {
        SyncHealthState::Synced => SyncBadge::Synced { peers: h.peers },
        SyncHealthState::Offline => SyncBadge::Offline,
        SyncHealthState::Held => SyncBadge::Held {
            reason: h.why.clone().unwrap_or_else(|| "edits held".to_string()),
        },
        SyncHealthState::Stopped | SyncHealthState::Unknown => SyncBadge::Stopped,
    }
}

/// Compute an aggregate [`SyncBadge`] across all loaded boards.
pub fn aggregate_sync_badge<'a>(healths: impl IntoIterator<Item = &'a SyncHealth>) -> SyncBadge {
    let mut any = false;
    let mut max_peers = 0usize;
    let mut any_synced = false;
    let mut any_offline = false;
    let mut held_reason: Option<String> = None;

    for h in healths {
        any = true;
        match h.state {
            SyncHealthState::Synced => {
                any_synced = true;
                max_peers = max_peers.max(h.peers);
            }
            SyncHealthState::Offline => {
                any_offline = true;
            }
            SyncHealthState::Held => {
                if held_reason.is_none() {
                    held_reason = Some(h.why.clone().unwrap_or_else(|| "edits held".to_string()));
                }
            }
            SyncHealthState::Stopped | SyncHealthState::Unknown => {}
        }
    }

    if !any {
        return SyncBadge::Stopped;
    }
    if let Some(reason) = held_reason {
        return SyncBadge::Held { reason };
    }
    if any_synced {
        return SyncBadge::Synced { peers: max_peers };
    }
    if any_offline {
        return SyncBadge::Offline;
    }
    SyncBadge::Stopped
}

/// Result of applying a watcher batch to the store.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ApplyWatchOutcome {
    pub boards_changed: bool,
    pub cards_changed: bool,
    pub sync_changed: bool,
    pub tui_config_reloaded: bool,
    pub warning: Option<String>,
}

/// Coalesced watcher events ready to be applied to [`BoardStore`].
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct WatchBatch {
    pub reload_boards_list: bool,
    pub reload_sync_status: bool,
    pub reload_tui_config: bool,
    pub board_paths: BTreeMap<String, Vec<String>>,
}

impl WatchBatch {
    pub fn is_empty(&self) -> bool {
        !self.reload_boards_list
            && !self.reload_sync_status
            && !self.reload_tui_config
            && self.board_paths.is_empty()
    }
}

/// User answer payload for a card decision.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DecisionAnswerInput {
    /// Selected a numbered option (`y` or `1`–`9`).
    Option { number: usize, label: String },
    /// Typed a free-text answer or option+note (`a`).
    FreeText(String),
}

/// Record of a recently posted decision answer, enabling 10-second `u` undo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PostedDecision {
    pub board: String,
    pub card_id: String,
    pub slug: Option<String>,
    pub comment_id: String,
    pub comment_path: PathBuf,
    pub comment_text: String,
    pub auto_untagged: bool,
    pub summary: String,
}

/// Record of a recently answered `decisions/<dc_id>/` artifact, enabling 10-second `u` undo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PostedDecisionArtifact {
    pub board: String,
    pub decision_id: String,
    pub answer_filename: String,
    pub answer_text: String,
    pub prev_updated_at: String,
    /// If answering auto-returned a linked ticket out of `Needs Decision`, stores `(ticket_id, needs_decision_column)`.
    pub returned_ticket: Option<(String, String)>,
    pub summary: String,
}

/// Multi-board live store owning loaded boards, `seen.json`, and `tui.toml`.
pub struct BoardStore {
    pub config: ResolvedConfig,
    pub tui_config: TuiConfig,
    pub boards: BTreeMap<String, BoardData>,
    pub seen: SeenStore,
    pub author: String,
    pub device_id: String,
    pub last_warning: Option<String>,
}

impl BoardStore {
    /// Initialize the store from disk (non-blocking even if `riftpipe boards run` is stopped).
    pub fn load(config: ResolvedConfig) -> Self {
        let mut last_warning = None;
        let tui_config = match load_tui_config(&config.tui_config_path) {
            Ok(cfg) => cfg,
            Err(err) => {
                last_warning = Some(err);
                TuiConfig::default()
            }
        };

        let seen = load_seen_store(&config.seen_path);
        let author = effective_author(&config);
        let device_id = resolve_device_id(&config, &author);

        let mut store = Self {
            config,
            tui_config,
            boards: BTreeMap::new(),
            seen,
            author,
            device_id,
            last_warning,
        };
        store.reload_all();
        store
    }

    /// Rediscover all boards and reload all cards, events, and sync health.
    pub fn reload_all(&mut self) {
        let now_secs = unix_now_secs();
        let now_iso = unix_secs_to_iso8601(now_secs);
        let discovered = discover_boards(&self.config);
        let (run_alive, run_status) = read_run_state(&self.config.riftpipe_config_dir);

        let mut next_boards = BTreeMap::new();
        let mut seen_dirty = false;

        for disc in discovered {
            let board = load_board_data(
                &disc,
                run_alive,
                run_status.as_ref(),
                now_secs,
                &now_iso,
                &self.device_id,
                &mut self.seen,
                &mut seen_dirty,
            );
            next_boards.insert(board.slug.clone(), board);
        }

        self.boards = next_boards;
        if seen_dirty {
            if let Err(err) = save_seen_store_atomic(&self.config.seen_path, &self.seen) {
                self.last_warning = Some(format!("could not save seen.json: {err}"));
            }
        }
    }

    /// Refresh sync health for all loaded boards without re-reading cards.
    pub fn refresh_sync_status(&mut self) {
        let now_secs = unix_now_secs();
        let (run_alive, run_status) = read_run_state(&self.config.riftpipe_config_dir);
        for board in self.boards.values_mut() {
            board.sync_health = compute_board_sync_health(
                &board.slug,
                &board.dir,
                board.listed.as_ref(),
                run_alive,
                run_status.as_ref(),
                now_secs,
            );
        }
    }

    /// Hot-reload `tui.toml`. Keeps the previous valid config on parse error and returns the error.
    pub fn reload_tui_config(&mut self) -> Result<(), String> {
        let next = load_tui_config(&self.config.tui_config_path)?;
        self.tui_config = next;
        Ok(())
    }

    /// Incrementally reload only the specified card ids on `slug`, or do nothing if unknown.
    pub fn reload_board_cards(&mut self, slug: &str, card_ids: &BTreeSet<String>) -> bool {
        let Some(board) = self.boards.get_mut(slug) else {
            return false;
        };
        let events = read_card_events(&board.dir);
        let other_changes = last_change_by_others(&events, &self.device_id);
        let all_updates = last_change_by_card(&events);
        let seen_state = self.seen.boards.get(&board.seen_key);

        for id in card_ids {
            let live_dir = board.dir.join("tickets").join(id);
            if live_dir.is_dir() {
                let stored = load_single_card(
                    &live_dir,
                    id,
                    false,
                    &board.columns,
                    other_changes.get(id).map(String::as_str),
                    all_updates.get(id).map(String::as_str),
                    seen_state,
                );
                board.cards.insert(id.clone(), stored);
            } else {
                board.cards.remove(id);
            }

            let arch_dir = board.dir.join("archive").join(id);
            if arch_dir.is_dir() {
                let stored = load_single_card(
                    &arch_dir,
                    id,
                    true,
                    &board.columns,
                    other_changes.get(id).map(String::as_str),
                    all_updates.get(id).map(String::as_str),
                    seen_state,
                );
                board.archived_cards.insert(id.clone(), stored);
            } else {
                board.archived_cards.remove(id);
            }
        }
        refresh_card_decision_flags(&mut board.cards, &board.decisions);
        true
    }

    /// Full reload of a single board (e.g. `board.md` changed or bulk resync).
    pub fn reload_single_board(&mut self, slug: &str) -> bool {
        let Some(existing) = self.boards.get(slug) else {
            return false;
        };
        let disc = DiscoveredBoard {
            slug: existing.slug.clone(),
            dir: existing.dir.clone(),
            listed: existing.listed.clone(),
        };
        let now_secs = unix_now_secs();
        let now_iso = unix_secs_to_iso8601(now_secs);
        let (run_alive, run_status) = read_run_state(&self.config.riftpipe_config_dir);
        let mut seen_dirty = false;
        let reloaded = load_board_data(
            &disc,
            run_alive,
            run_status.as_ref(),
            now_secs,
            &now_iso,
            &self.device_id,
            &mut self.seen,
            &mut seen_dirty,
        );
        self.boards.insert(slug.to_string(), reloaded);
        if seen_dirty {
            if let Err(err) = save_seen_store_atomic(&self.config.seen_path, &self.seen) {
                self.last_warning = Some(format!("could not save seen.json: {err}"));
            }
        }
        true
    }

    /// Apply a coalesced [`WatchBatch`] using `riftboard_core::reload::plan_reload`.
    pub fn apply_watch_batch(&mut self, batch: &WatchBatch) -> ApplyWatchOutcome {
        let mut out = ApplyWatchOutcome::default();

        if batch.reload_tui_config {
            match self.reload_tui_config() {
                Ok(()) => out.tui_config_reloaded = true,
                Err(err) => {
                    self.last_warning = Some(err.clone());
                    out.warning = Some(err);
                }
            }
        }

        if batch.reload_boards_list {
            self.reload_all();
            out.boards_changed = true;
            out.cards_changed = true;
            out.sync_changed = true;
            return out;
        }

        if batch.reload_sync_status {
            self.refresh_sync_status();
            out.sync_changed = true;
        }

        for (slug, rel_paths) in &batch.board_paths {
            let total_cards = self
                .boards
                .get(slug)
                .map(|b| b.cards.len() + b.archived_cards.len())
                .unwrap_or(0);
            match plan_reload(rel_paths, total_cards) {
                ReloadPlan::Noop => {}
                ReloadPlan::Cards(ids) => {
                    if self.reload_board_cards(slug, &ids) {
                        out.cards_changed = true;
                    }
                }
                ReloadPlan::Full => {
                    if self.reload_single_board(slug) {
                        out.cards_changed = true;
                        out.boards_changed = true;
                    }
                }
            }
        }

        out
    }

    /// Mark `(board_slug, card_id)` as seen and persist `seen.json` atomically.
    pub fn mark_card_seen(&mut self, board_slug: &str, card_id: &str) -> io::Result<bool> {
        let now_iso = now_iso8601();
        self.mark_card_seen_at(board_slug, card_id, &now_iso)
    }

    /// Mark `(board_slug, card_id)` as seen at an explicit ISO-8601 timestamp (deterministic for tests).
    pub fn mark_card_seen_at(
        &mut self,
        board_slug: &str,
        card_id: &str,
        now_iso: &str,
    ) -> io::Result<bool> {
        let Some(board) = self.boards.get_mut(board_slug) else {
            return Ok(false);
        };
        let keep_ids: BTreeSet<String> = board.cards.keys().cloned().collect();
        let last_change = board
            .cards
            .get(card_id)
            .and_then(|c| c.last_change_by_others.clone());
        let was_unread = board.cards.get(card_id).is_some_and(|c| c.unread);

        self.seen.mark_seen(
            &board.seen_key,
            card_id,
            now_iso,
            last_change.as_deref(),
            Some(&keep_ids),
        );

        if let Some(stored) = board.cards.get_mut(card_id) {
            stored.unread = false;
        }
        save_seen_store_atomic(&self.config.seen_path, &self.seen)?;
        Ok(was_unread)
    }

    /// Post a conflict-free `Decision` answer comment without editing `card.md`, log `comment.add`,
    /// and automatically remove `#owner-decision` from `row.toml` when answering the card's last
    /// open decision.
    pub fn answer_decision(
        &mut self,
        board_slug: &str,
        card_id: &str,
        slug: Option<&str>,
        answer: &DecisionAnswerInput,
    ) -> Result<PostedDecision, String> {
        let now_iso = now_iso8601();
        self.answer_decision_at(board_slug, card_id, slug, answer, &now_iso)
    }

    /// Deterministic variant of [`Self::answer_decision`] taking an explicit ISO-8601 timestamp.
    pub fn answer_decision_at(
        &mut self,
        board_slug: &str,
        card_id: &str,
        slug: Option<&str>,
        answer: &DecisionAnswerInput,
        now_iso: &str,
    ) -> Result<PostedDecision, String> {
        let (board_dir, should_untag, current_tags) = {
            let board = self
                .boards
                .get(board_slug)
                .ok_or_else(|| format!("unknown board {board_slug}"))?;
            let stored = board
                .cards
                .get(card_id)
                .ok_or_else(|| format!("card {board_slug}/{card_id} not found"))?;
            let comment_texts: Vec<&str> = stored.comments.iter().map(|c| c.text.as_str()).collect();
            let should_untag = resolves_last_open_decision(
                &stored.card.description,
                &stored.card.tags,
                &comment_texts,
                slug,
            );
            (board.dir.clone(), should_untag, stored.card.tags.clone())
        };

        let comment_text = match answer {
            DecisionAnswerInput::Option { number, label } => {
                format_decision_option(slug, *number, label, None)
            }
            DecisionAnswerInput::FreeText(raw) => {
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    return Err("decision answer cannot be empty".to_string());
                }
                format_decision_text(slug, trimmed)
            }
        };

        let summary = match answer {
            DecisionAnswerInput::Option { number, .. } => match slug.filter(|s| !s.is_empty()) {
                Some(s) => format!("Decision [{s}]: {number}"),
                None => format!("Decision: {number}"),
            },
            DecisionAnswerInput::FreeText(raw) => {
                let clean = raw.trim();
                let short: String = clean.chars().take(24).collect();
                let ellipsis = if clean.chars().count() > 24 { "…" } else { "" };
                match slug.filter(|s| !s.is_empty()) {
                    Some(s) => format!("Decision [{s}]: {short}{ellipsis}"),
                    None => format!("Decision: {short}{ellipsis}"),
                }
            }
        };

        let card_dir = board_dir.join("tickets").join(card_id);
        let comments_dir = card_dir.join("comments");
        let base_filename = comment_filename(now_iso, &self.author);
        let filename = unique_comment_filename(&comments_dir, &base_filename);
        let comment_id = filename
            .strip_suffix(".md")
            .unwrap_or(&filename)
            .to_string();
        let comment_path = comments_dir.join(&filename);

        let comment_rel = format!("tickets/{card_id}/comments/{filename}");
        let row_rel = format!("tickets/{card_id}/{ROW_FILE}");

        let mut auto_untagged = false;
        let mut next_row_opt: Option<String> = None;
        if should_untag {
            let changes = tag_changes(&current_tags, &[] as &[&str], &[OWNER_DECISION])?;
            if !changes.removed.is_empty() {
                let row_path = card_dir.join(ROW_FILE);
                let existing_row = fs::read_to_string(&row_path)
                    .or_else(|_| fs::read_to_string(card_dir.join("meta.toml")))
                    .unwrap_or_default();
                let patch: BTreeMap<String, Option<RowFieldValue>> = changes
                    .changes
                    .into_iter()
                    .map(|(k, v)| (k, v.map(RowFieldValue::Bool)))
                    .collect();
                next_row_opt = Some(patch_row_text(&existing_row, &patch));
                auto_untagged = true;
            }
        }

        let now_ms = Self::iso_to_ms(now_iso)?;
        let mut cs = self.capture_store(&board_dir)?;
        let comment_body = format!("{comment_text}\n");
        if let Some(ref next_row) = next_row_opt {
            cs.batch::<_, io::Error, _>(now_ms, |tx| {
                tx.write_text(&comment_rel, &comment_body, now_ms)?;
                tx.write_text(&row_rel, next_row, now_ms)?;
                Ok(())
            })
            .map_err(|e| format!("failed to write decision comment: {e}"))?;
        } else {
            cs.write_text(&comment_rel, &comment_body, now_ms)
                .map_err(|e| format!("failed to write decision comment: {e}"))?;
        }

        let mut reload_ids = BTreeSet::new();
        reload_ids.insert(card_id.to_string());
        self.reload_board_cards(board_slug, &reload_ids);
        let _ = self.mark_card_seen_at(board_slug, card_id, now_iso);

        Ok(PostedDecision {
            board: board_slug.to_string(),
            card_id: card_id.to_string(),
            slug: slug.map(str::to_string),
            comment_id,
            comment_path,
            comment_text,
            auto_untagged,
            summary,
        })
    }

    /// Undo a recently posted decision answer: delete the comment file, log `comment.delete`,
    /// restore `#owner-decision` if it was auto-removed, and reload the card immediately.
    pub fn undo_decision(&mut self, posted: &PostedDecision) -> Result<(), String> {
        let now_iso = now_iso8601();
        self.undo_decision_at(posted, &now_iso)
    }

    /// Deterministic variant of [`Self::undo_decision`] taking an explicit ISO-8601 timestamp.
    pub fn undo_decision_at(
        &mut self,
        posted: &PostedDecision,
        now_iso: &str,
    ) -> Result<(), String> {
        let board_dir = self
            .boards
            .get(&posted.board)
            .ok_or_else(|| format!("unknown board {}", posted.board))?
            .dir
            .clone();

        let comment_rel = format!("tickets/{}/comments/{}.md", posted.card_id, posted.comment_id);
        let row_rel = format!("tickets/{}/{ROW_FILE}", posted.card_id);

        let mut next_row_opt: Option<String> = None;
        if posted.auto_untagged {
            let card_dir = board_dir.join("tickets").join(&posted.card_id);
            let row_path = card_dir.join(ROW_FILE);
            let existing_row = fs::read_to_string(&row_path)
                .or_else(|_| fs::read_to_string(card_dir.join("meta.toml")))
                .unwrap_or_default();
            let current_tags = riftboard_core::tags::tags_from_row(&existing_row);
            let changes = tag_changes(&current_tags, &[OWNER_DECISION], &[] as &[&str])?;
            if !changes.added.is_empty() {
                let patch: BTreeMap<String, Option<RowFieldValue>> = changes
                    .changes
                    .into_iter()
                    .map(|(k, v)| (k, v.map(RowFieldValue::Bool)))
                    .collect();
                next_row_opt = Some(patch_row_text(&existing_row, &patch));
            }
        }

        let now_ms = Self::iso_to_ms(now_iso)?;
        let mut cs = self.capture_store(&board_dir)?;
        let remove_comment = |tx: &mut CaptureStore| -> io::Result<()> {
            match tx.remove_file(&comment_rel, now_ms) {
                Ok(_) => Ok(()),
                Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
                Err(e) => Err(e),
            }
        };
        if let Some(ref next_row) = next_row_opt {
            cs.batch::<_, io::Error, _>(now_ms, |tx| {
                remove_comment(tx)?;
                tx.write_text(&row_rel, next_row, now_ms)?;
                Ok(())
            })
            .map_err(|e| format!("failed to undo decision comment: {e}"))?;
        } else {
            remove_comment(&mut cs)
                .map_err(|e| format!("failed to remove decision comment: {e}"))?;
        }

        let mut reload_ids = BTreeSet::new();
        reload_ids.insert(posted.card_id.clone());
        self.reload_board_cards(&posted.board, &reload_ids);
        Ok(())
    }

    /// Reload `decisions/<dc_id>/` for a single board and refresh linked-decision badges on cards.
    pub fn reload_board_decisions(&mut self, slug: &str) -> bool {
        let Some(board) = self.boards.get_mut(slug) else {
            return false;
        };
        board.decisions = load_decisions_dir(&board.dir.join(DECISIONS_DIR));
        refresh_card_decision_flags(&mut board.cards, &board.decisions);
        true
    }

    /// Answer a first-class `decisions/<dc_id>/` artifact, writing `answers/<ts>__<author>.md`,
    /// updating `meta.toml`'s `updated_at`, and auto-returning any linked ticket out of
    /// `Needs Decision` to its `return_column` when no other open decisions remain for that ticket.
    pub fn answer_decision_artifact(
        &mut self,
        board_slug: &str,
        decision_id: &str,
        answer: &DecisionAnswerInput,
    ) -> Result<PostedDecisionArtifact, String> {
        let now_iso = now_iso8601();
        self.answer_decision_artifact_at(board_slug, decision_id, answer, &now_iso)
    }

    /// Deterministic variant of [`Self::answer_decision_artifact`] taking an explicit ISO-8601 timestamp.
    pub fn answer_decision_artifact_at(
        &mut self,
        board_slug: &str,
        decision_id: &str,
        answer: &DecisionAnswerInput,
        now_iso: &str,
    ) -> Result<PostedDecisionArtifact, String> {
        let (board_dir, decision) = {
            let board = self
                .boards
                .get(board_slug)
                .ok_or_else(|| format!("unknown board {board_slug}"))?;
            let dec = board
                .decisions
                .get(decision_id)
                .ok_or_else(|| format!("decision {board_slug}/{decision_id} not found"))?
                .clone();
            (board.dir.clone(), dec)
        };

        let answer_text = match answer {
            DecisionAnswerInput::Option { number, label } => {
                format_decision_answer_option(*number, label, None)
            }
            DecisionAnswerInput::FreeText(raw) => {
                let trimmed = format_decision_answer_text(raw);
                if trimmed.is_empty() {
                    return Err("decision answer cannot be empty".to_string());
                }
                trimmed
            }
        };

        let answers_dir = board_dir
            .join(DECISIONS_DIR)
            .join(decision_id)
            .join(DECISION_ANSWERS_DIR);
        let base_filename = answer_filename(now_iso, &self.author);
        let filename = unique_comment_filename(&answers_dir, &base_filename);
        let answer_rel = format!("{DECISIONS_DIR}/{decision_id}/{DECISION_ANSWERS_DIR}/{filename}");
        let meta_rel = format!("{DECISIONS_DIR}/{decision_id}/{DECISION_META_FILE}");

        let prev_updated_at = decision.meta.updated_at.clone();
        let mut next_meta = decision.meta.clone();
        next_meta.updated_at = now_iso.to_string();
        let next_meta_toml = render_decision_meta(&next_meta)
            .map_err(|e| format!("failed to render decision meta.toml: {e}"))?;

        let now_ms = Self::iso_to_ms(now_iso)?;
        let mut cs = self.capture_store(&board_dir)?;
        let answer_body = format!("{answer_text}\n");
        cs.batch::<_, io::Error, _>(now_ms, |tx| {
            tx.write_text(&answer_rel, &answer_body, now_ms)?;
            tx.write_text(&meta_rel, &next_meta_toml, now_ms)?;
            Ok(())
        })
        .map_err(|e| format!("failed to write decision answer: {e}"))?;

        self.reload_board_decisions(board_slug);

        // Auto-return linked ticket out of `Needs Decision` when no other open decisions remain.
        let mut returned_ticket: Option<(String, String)> = None;
        let mut returned_to_label: Option<String> = None;
        if let Some(ref ticket_id) = decision.meta.ticket {
            let auto_target = {
                let board = self.boards.get(board_slug);
                board.and_then(|b| {
                    let stored = b.cards.get(ticket_id)?;
                    let target = should_auto_return_ticket(
                        &decision,
                        b.decisions.values(),
                        &stored.card.column,
                    )?;
                    let exact_col = b
                        .columns
                        .iter()
                        .find(|c| c.eq_ignore_ascii_case(&target))?
                        .clone();
                    Some((stored.card.column.clone(), exact_col))
                })
            };
            if let Some((from_col, exact_col)) = auto_target {
                self.move_card_at(board_slug, ticket_id, &exact_col, now_iso)?;
                returned_ticket = Some((ticket_id.clone(), from_col));
                returned_to_label = Some(exact_col);
            }
        }

        let short: String = answer_text.chars().take(28).collect();
        let ellipsis = if answer_text.chars().count() > 28 { "…" } else { "" };
        let summary = match returned_to_label {
            Some(col) => format!("{short}{ellipsis} → {col}"),
            None => format!("{short}{ellipsis}"),
        };

        Ok(PostedDecisionArtifact {
            board: board_slug.to_string(),
            decision_id: decision_id.to_string(),
            answer_filename: filename,
            answer_text,
            prev_updated_at,
            returned_ticket,
            summary,
        })
    }

    /// Undo a recently posted `decisions/<dc_id>/` answer: delete the answer file, restore
    /// `meta.toml`'s `updated_at`, and move any auto-returned ticket back to `Needs Decision`.
    pub fn undo_decision_artifact(&mut self, posted: &PostedDecisionArtifact) -> Result<(), String> {
        let now_iso = now_iso8601();
        self.undo_decision_artifact_at(posted, &now_iso)
    }

    /// Deterministic variant of [`Self::undo_decision_artifact`] taking an explicit ISO-8601 timestamp.
    pub fn undo_decision_artifact_at(
        &mut self,
        posted: &PostedDecisionArtifact,
        now_iso: &str,
    ) -> Result<(), String> {
        let board_dir = self
            .boards
            .get(&posted.board)
            .ok_or_else(|| format!("unknown board {}", posted.board))?
            .dir
            .clone();

        let answer_rel = format!(
            "{DECISIONS_DIR}/{}/{DECISION_ANSWERS_DIR}/{}",
            posted.decision_id, posted.answer_filename
        );
        let meta_rel = format!("{DECISIONS_DIR}/{}/{DECISION_META_FILE}", posted.decision_id);
        let restored_meta = fs::read_to_string(board_dir.join(&meta_rel))
            .ok()
            .and_then(|raw| parse_decision_meta(&raw).ok())
            .and_then(|mut m| {
                m.updated_at = posted.prev_updated_at.clone();
                render_decision_meta(&m).ok()
            });

        let now_ms = Self::iso_to_ms(now_iso)?;
        let mut cs = self.capture_store(&board_dir)?;
        let remove_answer = |tx: &mut CaptureStore| -> io::Result<()> {
            match tx.remove_file(&answer_rel, now_ms) {
                Ok(_) => Ok(()),
                Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
                Err(e) => Err(e),
            }
        };
        if let Some(ref meta_toml) = restored_meta {
            cs.batch::<_, io::Error, _>(now_ms, |tx| {
                remove_answer(tx)?;
                tx.write_text(&meta_rel, meta_toml, now_ms)?;
                Ok(())
            })
            .map_err(|e| format!("failed to undo decision answer: {e}"))?;
        } else {
            remove_answer(&mut cs)
                .map_err(|e| format!("failed to remove decision answer: {e}"))?;
        }

        if let Some((ref ticket_id, ref needs_decision_col)) = posted.returned_ticket {
            self.move_card_at(&posted.board, ticket_id, needs_decision_col, now_iso)?;
        }
        self.reload_board_decisions(&posted.board);
        Ok(())
    }

    /// Add a plain comment to `(board_slug, card_id)` atomically, log `comment.add`, reload the
    /// card, and mark it seen.
    pub fn add_comment(
        &mut self,
        board_slug: &str,
        card_id: &str,
        text: &str,
    ) -> Result<Comment, String> {
        let now_iso = now_iso8601();
        self.add_comment_at(board_slug, card_id, text, &now_iso)
    }

    /// Deterministic variant of [`Self::add_comment`] taking an explicit ISO-8601 timestamp.
    pub fn add_comment_at(
        &mut self,
        board_slug: &str,
        card_id: &str,
        text: &str,
        now_iso: &str,
    ) -> Result<Comment, String> {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return Err("comment cannot be empty".to_string());
        }
        let board_dir = {
            let board = self
                .boards
                .get(board_slug)
                .ok_or_else(|| format!("unknown board {board_slug}"))?;
            if !board.cards.contains_key(card_id) {
                return Err(format!("card {board_slug}/{card_id} not found"));
            }
            board.dir.clone()
        };

        let comments_dir = board_dir.join("tickets").join(card_id).join("comments");
        let base_filename = comment_filename(now_iso, &self.author);
        let filename = unique_comment_filename(&comments_dir, &base_filename);
        let comment_id = filename
            .strip_suffix(".md")
            .unwrap_or(&filename)
            .to_string();
        let now_ms = Self::iso_to_ms(now_iso)?;
        let mut cs = self.capture_store(&board_dir)?;
        let comment_rel = format!("tickets/{card_id}/comments/{filename}");
        cs.write_text(&comment_rel, &format!("{trimmed}\n"), now_ms)
            .map_err(|e| format!("failed to write comment: {e}"))?;

        let mut reload_ids = BTreeSet::new();
        reload_ids.insert(card_id.to_string());
        self.reload_board_cards(board_slug, &reload_ids);
        let _ = self.mark_card_seen_at(board_slug, card_id, now_iso);

        Ok(Comment {
            id: comment_id,
            author: self.author.clone(),
            ts: now_iso.to_string(),
            text: trimmed.to_string(),
        })
    }

    /// Toggle subtask `subtask_index` (0-based) on `(board_slug, card_id)` using concurrent-safe
    /// matching (`set_subtask_done_matching`), write `card.md` atomically, log `card.edit`, and
    /// reload the card. Returns `(new_done_state, subtask_text)`.
    pub fn toggle_subtask(
        &mut self,
        board_slug: &str,
        card_id: &str,
        subtask_index: usize,
    ) -> Result<(bool, String), String> {
        let now_iso = now_iso8601();
        self.toggle_subtask_at(board_slug, card_id, subtask_index, &now_iso)
    }

    /// Deterministic variant of [`Self::toggle_subtask`] taking an explicit ISO-8601 timestamp.
    pub fn toggle_subtask_at(
        &mut self,
        board_slug: &str,
        card_id: &str,
        subtask_index: usize,
        now_iso: &str,
    ) -> Result<(bool, String), String> {
        let (board_dir, seen_desc) = {
            let board = self
                .boards
                .get(board_slug)
                .ok_or_else(|| format!("unknown board {board_slug}"))?;
            let stored = board
                .cards
                .get(card_id)
                .ok_or_else(|| format!("card {board_slug}/{card_id} not found"))?;
            (board.dir.clone(), stored.card.description.clone())
        };

        let seen_items = parse_subtasks(&seen_desc);
        let item = seen_items
            .get(subtask_index)
            .ok_or_else(|| format!("no subtask at index {subtask_index}"))?;
        let next_done = !item.done;
        let item_text = item.text.clone();

        let card_path = board_dir.join("tickets").join(card_id).join(CARD_MD_FILE);
        let disk_raw = fs::read_to_string(&card_path)
            .map_err(|e| format!("failed to read card.md: {e}"))?;
        let (disk_title, disk_desc) = split_card_md(&disk_raw);
        let title = if disk_title.is_empty() {
            card_id.to_string()
        } else {
            disk_title
        };
        let next_desc = set_subtask_done_matching(&disk_desc, &seen_desc, subtask_index, next_done);
        if next_desc != disk_desc {
            let now_ms = Self::iso_to_ms(now_iso)?;
            let mut cs = self.capture_store(&board_dir)?;
            let card_rel = format!("tickets/{card_id}/{CARD_MD_FILE}");
            cs.write_text(&card_rel, &card_md(&title, &next_desc), now_ms)
                .map_err(|e| format!("failed to write card.md: {e}"))?;
        }

        let mut reload_ids = BTreeSet::new();
        reload_ids.insert(card_id.to_string());
        self.reload_board_cards(board_slug, &reload_ids);
        let _ = self.mark_card_seen_at(board_slug, card_id, now_iso);
        Ok((next_done, item_text))
    }

    /// Move `(board_slug, card_id)` to `target_column`, updating `column`, `position`, and `done`
    /// in `row.toml` atomically, logging `card.move`, and reloading the card.
    /// Returns `Ok(true)` if moved, `Ok(false)` if already in `target_column` with a healthy row.
    pub fn move_card(
        &mut self,
        board_slug: &str,
        card_id: &str,
        target_column: &str,
    ) -> Result<bool, String> {
        let now_iso = now_iso8601();
        self.move_card_at(board_slug, card_id, target_column, &now_iso)
    }

    /// Deterministic variant of [`Self::move_card`] taking an explicit ISO-8601 timestamp.
    pub fn move_card_at(
        &mut self,
        board_slug: &str,
        card_id: &str,
        target_column: &str,
        now_iso: &str,
    ) -> Result<bool, String> {
        let (board_dir, position, done) = {
            let board = self
                .boards
                .get(board_slug)
                .ok_or_else(|| format!("unknown board {board_slug}"))?;
            if !board.columns.iter().any(|c| c == target_column) {
                return Err(format!(
                    "no column \"{target_column}\" (columns: {})",
                    board.columns.join(", ")
                ));
            }
            let stored = board
                .cards
                .get(card_id)
                .ok_or_else(|| format!("card {board_slug}/{card_id} not found"))?;
            if stored.card.column == target_column && stored.card.row_problem.is_none() {
                return Ok(false);
            }
            let max_pos = board
                .cards
                .values()
                .filter(|c| c.card.column == target_column && c.card.id != card_id)
                .map(|c| c.card.position)
                .max()
                .unwrap_or(0);
            let done = is_done_column(&board.columns, target_column);
            (board.dir.clone(), max_pos + 1, done)
        };

        let card_dir = board_dir.join("tickets").join(card_id);
        let row_path = card_dir.join(ROW_FILE);
        let existing_row = fs::read_to_string(&row_path)
            .or_else(|_| fs::read_to_string(card_dir.join("meta.toml")))
            .unwrap_or_default();
        let patch = StructuralPatch {
            column: Some(target_column.to_string()),
            position: Some(position),
            done: Some(done),
        }
        .to_changes();
        let next_row = patch_row_text(&existing_row, &patch);
        let now_ms = Self::iso_to_ms(now_iso)?;
        let mut cs = self.capture_store(&board_dir)?;
        let row_rel = format!("tickets/{card_id}/{ROW_FILE}");
        cs.write_text(&row_rel, &next_row, now_ms)
            .map_err(|e| format!("failed to write row.toml: {e}"))?;

        let mut reload_ids = BTreeSet::new();
        reload_ids.insert(card_id.to_string());
        self.reload_board_cards(board_slug, &reload_ids);
        let _ = self.mark_card_seen_at(board_slug, card_id, now_iso);
        Ok(true)
    }

    /// Move `(board_slug, card_id)` one column left (`delta = -1`) or right (`delta = 1`) within
    /// its board's `board.md` column order. Returns `Ok(Some(new_col))` if moved, `Ok(None)` if
    /// already at the boundary.
    pub fn move_card_step(
        &mut self,
        board_slug: &str,
        card_id: &str,
        delta: isize,
    ) -> Result<Option<String>, String> {
        let now_iso = now_iso8601();
        self.move_card_step_at(board_slug, card_id, delta, &now_iso)
    }

    /// Deterministic variant of [`Self::move_card_step`].
    pub fn move_card_step_at(
        &mut self,
        board_slug: &str,
        card_id: &str,
        delta: isize,
        now_iso: &str,
    ) -> Result<Option<String>, String> {
        let target = {
            let board = self
                .boards
                .get(board_slug)
                .ok_or_else(|| format!("unknown board {board_slug}"))?;
            let stored = board
                .cards
                .get(card_id)
                .ok_or_else(|| format!("card {board_slug}/{card_id} not found"))?;
            if board.columns.is_empty() {
                return Ok(None);
            }
            match board.columns.iter().position(|c| c == &stored.card.column) {
                Some(idx) => {
                    let next = idx as isize + delta;
                    if next < 0 || next >= board.columns.len() as isize {
                        return Ok(None);
                    }
                    board.columns[next as usize].clone()
                }
                None => {
                    // Card in Unknown column: step right -> first col, step left -> last col.
                    if delta >= 0 {
                        board.columns[0].clone()
                    } else {
                        board.columns[board.columns.len() - 1].clone()
                    }
                }
            }
        };
        self.move_card_at(board_slug, card_id, &target, now_iso)?;
        Ok(Some(target))
    }

    /// Toggle done / reopen on `(board_slug, card_id)` matching `cli/riftboard.ts` `done`/`reopen`:
    /// moves into the Done column (`done = true`) or out to the first non-Done column (`done = false`).
    /// Returns `(new_done, target_column)`.
    pub fn toggle_done(
        &mut self,
        board_slug: &str,
        card_id: &str,
    ) -> Result<(bool, String), String> {
        let now_iso = now_iso8601();
        self.toggle_done_at(board_slug, card_id, &now_iso)
    }

    /// Deterministic variant of [`Self::toggle_done`].
    pub fn toggle_done_at(
        &mut self,
        board_slug: &str,
        card_id: &str,
        now_iso: &str,
    ) -> Result<(bool, String), String> {
        let (next_done, target) = {
            let board = self
                .boards
                .get(board_slug)
                .ok_or_else(|| format!("unknown board {board_slug}"))?;
            let stored = board
                .cards
                .get(card_id)
                .ok_or_else(|| format!("card {board_slug}/{card_id} not found"))?;
            if is_done_column(&board.columns, &stored.card.column) {
                let open_col = board
                    .columns
                    .iter()
                    .find(|c| !is_done_column(&board.columns, c))
                    .cloned()
                    .ok_or_else(|| {
                        "board only has a Done column; cannot reopen card".to_string()
                    })?;
                (false, open_col)
            } else {
                let done_col = done_column(&board.columns)
                    .map(str::to_string)
                    .ok_or_else(|| "board has no columns".to_string())?;
                (true, done_col)
            }
        };
        self.move_card_at(board_slug, card_id, &target, now_iso)?;
        Ok((next_done, target))
    }

    /// Replace `(board_slug, card_id)`'s tags from a space-separated tag string (e.g. `"#bug ui"`),
    /// normalizing via `riftboard_core::tags`, writing `row.toml` atomically, logging `card.tag`,
    /// and reloading the card.
    pub fn set_card_tags(
        &mut self,
        board_slug: &str,
        card_id: &str,
        raw_input: &str,
    ) -> Result<TagChanges, String> {
        let now_iso = now_iso8601();
        self.set_card_tags_at(board_slug, card_id, raw_input, &now_iso)
    }

    /// Deterministic variant of [`Self::set_card_tags`].
    pub fn set_card_tags_at(
        &mut self,
        board_slug: &str,
        card_id: &str,
        raw_input: &str,
        now_iso: &str,
    ) -> Result<TagChanges, String> {
        let tokens: Vec<&str> = raw_input.split_whitespace().collect();
        let desired = clean_tags(&tokens)?;
        let (board_dir, current_tags) = {
            let board = self
                .boards
                .get(board_slug)
                .ok_or_else(|| format!("unknown board {board_slug}"))?;
            let stored = board
                .cards
                .get(card_id)
                .ok_or_else(|| format!("card {board_slug}/{card_id} not found"))?;
            (board.dir.clone(), stored.card.tags.clone())
        };

        let to_add: Vec<&str> = desired
            .iter()
            .filter(|t| !current_tags.contains(t))
            .map(String::as_str)
            .collect();
        let to_remove: Vec<&str> = current_tags
            .iter()
            .filter(|t| !desired.contains(t))
            .map(String::as_str)
            .collect();
        let changes = tag_changes(&current_tags, &to_add, &to_remove)?;
        if changes.added.is_empty() && changes.removed.is_empty() {
            return Ok(changes);
        }

        let card_dir = board_dir.join("tickets").join(card_id);
        let row_path = card_dir.join(ROW_FILE);
        let existing_row = fs::read_to_string(&row_path)
            .or_else(|_| fs::read_to_string(card_dir.join("meta.toml")))
            .unwrap_or_default();
        let patch: BTreeMap<String, Option<RowFieldValue>> = changes
            .changes
            .iter()
            .map(|(k, v)| (k.clone(), v.map(RowFieldValue::Bool)))
            .collect();
        let next_row = patch_row_text(&existing_row, &patch);
        let now_ms = Self::iso_to_ms(now_iso)?;
        let mut cs = self.capture_store(&board_dir)?;
        let row_rel = format!("tickets/{card_id}/{ROW_FILE}");
        cs.write_text(&row_rel, &next_row, now_ms)
            .map_err(|e| format!("failed to write row.toml: {e}"))?;

        let mut reload_ids = BTreeSet::new();
        reload_ids.insert(card_id.to_string());
        self.reload_board_cards(board_slug, &reload_ids);
        let _ = self.mark_card_seen_at(board_slug, card_id, now_iso);
        Ok(changes)
    }

    /// Create a new open card in `(board_slug, column)` with `title` (human TUI card: no forced
    /// `#ungroomed` tag, matching web UI), writing `card.md` and `row.toml` atomically, logging
    /// `card.create`, and reloading the card. Returns the newly generated `tk_<8hex>` card id.
    pub fn create_card(
        &mut self,
        board_slug: &str,
        column: &str,
        title: &str,
    ) -> Result<String, String> {
        let now_iso = now_iso8601();
        self.create_card_at(board_slug, column, title, &now_iso)
    }

    /// Deterministic-timestamp variant of [`Self::create_card`].
    pub fn create_card_at(
        &mut self,
        board_slug: &str,
        column: &str,
        title: &str,
        now_iso: &str,
    ) -> Result<String, String> {
        let trimmed = title.trim();
        if trimmed.is_empty() {
            return Err("card title cannot be empty".to_string());
        }
        let (board_dir, id, position, done) = {
            let board = self
                .boards
                .get(board_slug)
                .ok_or_else(|| format!("unknown board {board_slug}"))?;
            if !board.columns.iter().any(|c| c == column) {
                return Err(format!(
                    "no column \"{column}\" (columns: {})",
                    board.columns.join(", ")
                ));
            }
            let id = generate_unique_card_id(board);
            let max_pos = board
                .cards
                .values()
                .filter(|c| c.card.column == column)
                .map(|c| c.card.position)
                .max()
                .unwrap_or(-1);
            let done = is_done_column(&board.columns, column);
            (board.dir.clone(), id, max_pos + 1, done)
        };

        let row_patch = StructuralPatch {
            column: Some(column.to_string()),
            position: Some(position),
            done: Some(done),
        }
        .to_changes();
        let row_text = patch_row_text("", &row_patch);
        let card_text = card_md(trimmed, "");
        let card_rel = format!("tickets/{id}/{CARD_MD_FILE}");
        let row_rel = format!("tickets/{id}/{ROW_FILE}");
        let now_ms = Self::iso_to_ms(now_iso)?;
        let mut cs = self.capture_store(&board_dir)?;
        cs.batch::<_, io::Error, _>(now_ms, |tx| {
            tx.write_text(&card_rel, &card_text, now_ms)?;
            tx.write_text(&row_rel, &row_text, now_ms)?;
            Ok(())
        })
        .map_err(|e| format!("failed to create card: {e}"))?;

        let mut reload_ids = BTreeSet::new();
        reload_ids.insert(id.clone());
        self.reload_board_cards(board_slug, &reload_ids);
        let _ = self.mark_card_seen_at(board_slug, &id, now_iso);
        Ok(id)
    }

    /// Inspect `card.md` after an external `$EDITOR` session: if the file content changed relative
    /// to `before_raw`, log `card.edit` event(s) matching `src/boardCore.ts` (`title` and/or
    /// `description`), reload the card, and mark it seen. Returns `Ok(true)` if changed.
    pub fn record_external_card_edit(
        &mut self,
        board_slug: &str,
        card_id: &str,
        before_raw: &str,
    ) -> Result<bool, String> {
        let now_iso = now_iso8601();
        self.record_external_card_edit_at(board_slug, card_id, before_raw, &now_iso)
    }

    /// Deterministic variant of [`Self::record_external_card_edit`].
    pub fn record_external_card_edit_at(
        &mut self,
        board_slug: &str,
        card_id: &str,
        before_raw: &str,
        now_iso: &str,
    ) -> Result<bool, String> {
        let board_dir = self
            .boards
            .get(board_slug)
            .ok_or_else(|| format!("unknown board {board_slug}"))?
            .dir
            .clone();
        let card_path = board_dir.join("tickets").join(card_id).join(CARD_MD_FILE);
        let after_raw = fs::read_to_string(&card_path)
            .map_err(|e| format!("failed to read card.md: {e}"))?;
        if after_raw == before_raw {
            return Ok(false);
        }

        let config = tui_capture_config(&self.author, env!("CARGO_PKG_VERSION"));
        let card_rel = format!("tickets/{card_id}/{CARD_MD_FILE}");
        if let Some(rule) = config.match_rule(&card_rel) {
            let before_snap = extract_snapshot(before_raw.as_bytes(), &rule.format);
            let after_snap = extract_snapshot(after_raw.as_bytes(), &rule.format);
            if let Some(ev) = diff_snapshots(
                before_snap.as_ref(),
                after_snap.as_ref(),
                rule,
                "",
                &card_rel,
                None,
                &config.context,
            ) {
                let device_id = self.ensure_device_id()?;
                let data: serde_json::Value = serde_json::from_str(&ev.data_json())
                    .map_err(|e| format!("invalid captured event payload JSON: {e}"))?;
                append_event(&board_dir, &ev.log_dir, &device_id, ev.kind, &data, now_iso)
                    .map_err(|e| format!("failed to append {} event: {e}", ev.kind))?;
            }
        }

        let mut reload_ids = BTreeSet::new();
        reload_ids.insert(card_id.to_string());
        self.reload_board_cards(board_slug, &reload_ids);
        let _ = self.mark_card_seen_at(board_slug, card_id, now_iso);
        Ok(true)
    }

    /// Hot-reload `tui.toml` from disk. On parse error, retains the previous `tui_config` and
    /// returns the error string so the UI can display it in the status bar without crashing.
    pub fn reload_tui_config_from_disk(&mut self) -> Result<(), String> {
        match load_tui_config(&self.config.tui_config_path) {
            Ok(cfg) => {
                self.tui_config = cfg;
                self.last_warning = None;
                Ok(())
            }
            Err(err) => {
                self.last_warning = Some(err.clone());
                Err(err)
            }
        }
    }

    /// Compute the web card share link for `(board_slug, card_id)` matching `cli/riftboard.ts` `link`.
    pub fn card_link(&self, board_slug: &str, card_id: &str) -> Result<String, String> {
        let board = self
            .boards
            .get(board_slug)
            .ok_or_else(|| format!("unknown board {board_slug}"))?;
        if !board.cards.contains_key(card_id) && !board.archived_cards.contains_key(card_id) {
            return Err(format!("card {board_slug}/{card_id} not found"));
        }
        card_share_link(
            &self.config.web_url,
            board_slug,
            card_id,
            board.fingerprint.as_deref(),
        )
    }

    /// Path to `tickets/<card_id>/card.md` for a live card.
    pub fn card_md_path(&self, board_slug: &str, card_id: &str) -> Option<PathBuf> {
        let board = self.boards.get(board_slug)?;
        if !board.cards.contains_key(card_id) {
            return None;
        }
        Some(board.dir.join("tickets").join(card_id).join(CARD_MD_FILE))
    }

    fn ensure_device_id(&mut self) -> Result<String, String> {
        if !self.device_id.is_empty() {
            return Ok(self.device_id.clone());
        }
        let inst = install_id(&self.config.riftboard_config_dir)
            .map_err(|e| format!("failed to resolve install-id: {e}"))?;
        self.device_id = device_id_for("riftboard", &self.author, &inst);
        Ok(self.device_id.clone())
    }

    fn capture_store(&mut self, board_dir: &Path) -> Result<CaptureStore, String> {
        let device_id = self.ensure_device_id()?;
        let config = tui_capture_config(&self.author, env!("CARGO_PKG_VERSION"));
        CaptureStore::new(board_dir, device_id, config)
            .map_err(|e| format!("failed to open capture store: {e}"))
    }

    fn iso_to_ms(now_iso: &str) -> Result<u64, String> {
        let ms = parse_iso_ms(now_iso)
            .ok_or_else(|| format!("invalid ISO-8601 timestamp: {now_iso}"))?;
        u64::try_from(ms).map_err(|_| format!("negative timestamp: {now_iso}"))
    }

    /// Build the flat list of live [`CardViewItem`]s across all loaded boards for `views::apply_view`.
    pub fn view_items(&self) -> Vec<CardViewItem> {
        let mut out = Vec::new();
        for board in self.boards.values() {
            for stored in board.cards.values() {
                out.push(CardViewItem {
                    board: board.slug.clone(),
                    id: stored.card.id.clone(),
                    title: stored.card.title.clone(),
                    description: stored.card.description.clone(),
                    column: stored.card.column.clone(),
                    position: stored.card.position as f64,
                    done: stored.card.done,
                    archived: stored.archived,
                    tags: stored.card.tags.clone(),
                    assignee: stored.card.assignee.clone(),
                    updated: stored.updated.clone(),
                    has_open_decision: stored.has_open_decision,
                });
            }
        }
        out
    }

    /// Column ordering map (`board_slug -> columns`) for `views::apply_view`.
    pub fn column_order(&self) -> BTreeMap<String, Vec<String>> {
        self.boards
            .iter()
            .map(|(slug, b)| (slug.clone(), b.columns.clone()))
            .collect()
    }

    /// Lookup a live card by `(board_slug, card_id)`.
    pub fn get_card(&self, board_slug: &str, card_id: &str) -> Option<&StoredCard> {
        self.boards.get(board_slug)?.cards.get(card_id)
    }

    /// Locked single-board slug when running with `--only-board` / `--only`.
    pub fn locked_board(&self) -> Option<&str> {
        self.config.locked_board.as_deref()
    }

    /// Ordered list of board slugs.
    pub fn board_slugs(&self) -> Vec<String> {
        self.boards.keys().cloned().collect()
    }

    /// Aggregate sync badge across all boards.
    pub fn aggregate_sync_badge(&self) -> SyncBadge {
        aggregate_sync_badge(self.boards.values().map(|b| &b.sync_health))
    }

    /// Sync badge for a specific board, falling back to aggregate if not found.
    pub fn board_sync_badge(&self, slug: &str) -> SyncBadge {
        self.boards
            .get(slug)
            .map(|b| badge_from_health(&b.sync_health))
            .unwrap_or_else(|| self.aggregate_sync_badge())
    }

    /// Classify a list of changed filesystem paths into a [`WatchBatch`].
    pub fn classify_paths(&self, paths: &[PathBuf]) -> WatchBatch {
        let mut batch = WatchBatch::default();
        let boards_toml = self.config.riftpipe_config_dir.join(LIST_FILE);
        let boards_run_json = self.config.riftpipe_config_dir.join(RUN_STATUS_FILE);
        let boards_run_lock = self.config.riftpipe_config_dir.join(RUN_LOCK_FILE);

        let board_roots: Vec<(String, PathBuf, Option<PathBuf>)> = self
            .boards
            .values()
            .map(|b| (b.slug.clone(), b.dir.clone(), fs::canonicalize(&b.dir).ok()))
            .collect();

        for path in paths {
            if paths_match(path, &self.config.tui_config_path) {
                batch.reload_tui_config = true;
                continue;
            }
            if paths_match(path, &boards_toml) {
                batch.reload_boards_list = true;
                continue;
            }
            if paths_match(path, &boards_run_json) || paths_match(path, &boards_run_lock) {
                batch.reload_sync_status = true;
                continue;
            }

            let mut matched_board = false;
            for (slug, dir, canon_dir) in &board_roots {
                let rel = path.strip_prefix(dir).ok().or_else(|| {
                    canon_dir
                        .as_deref()
                        .and_then(|cd| path.strip_prefix(cd).ok())
                });
                if let Some(rel_path) = rel {
                    matched_board = true;
                    let rel_str = rel_path.to_string_lossy().replace('\\', "/");
                    if rel_str == SYNC_FILE || rel_str == PEER_LOCK_FILE {
                        batch.reload_sync_status = true;
                    } else if !rel_str.is_empty() {
                        batch
                            .board_paths
                            .entry(slug.clone())
                            .or_default()
                            .push(rel_str);
                    }
                    break;
                }
            }

            if !matched_board && is_direct_child_of(path, &self.config.boards_dir) {
                let relevant = self.config.locked_board.as_deref().is_none_or(|locked| {
                    path.file_name().and_then(|n| n.to_str()) == Some(locked)
                });
                if relevant {
                    batch.reload_boards_list = true;
                }
            }
        }

        batch
    }
}

/// Live filesystem watcher with 75 ms event coalescing.
pub struct BoardWatcher {
    watcher: RecommendedWatcher,
    rx: Receiver<notify::Result<NotifyEvent>>,
    watched_dirs: BTreeSet<PathBuf>,
    pending_paths: Vec<PathBuf>,
    last_event_at: Option<Instant>,
    debounce: Duration,
}

impl BoardWatcher {
    /// Start watching active boards and config directories.
    pub fn start(store: &BoardStore) -> notify::Result<Self> {
        let (tx, rx) = mpsc::channel();
        let watcher = RecommendedWatcher::new(
            move |res| {
                let _ = tx.send(res);
            },
            NotifyConfig::default(),
        )?;
        let mut bw = Self {
            watcher,
            rx,
            watched_dirs: BTreeSet::new(),
            pending_paths: Vec::new(),
            last_event_at: None,
            debounce: Duration::from_millis(WATCH_DEBOUNCE_MS),
        };
        bw.sync_watches(store);
        Ok(bw)
    }

    /// Ensure all active board directories and config parent directories are watched.
    pub fn sync_watches(&mut self, store: &BoardStore) {
        let mut desired: BTreeMap<PathBuf, RecursiveMode> = BTreeMap::new();

        for board in store.boards.values() {
            if board.dir.is_dir() {
                desired.insert(board.dir.clone(), RecursiveMode::Recursive);
            }
        }
        if store.config.boards_dir.is_dir() {
            desired
                .entry(store.config.boards_dir.clone())
                .or_insert(RecursiveMode::NonRecursive);
        }
        if store.config.riftpipe_config_dir.is_dir() {
            desired
                .entry(store.config.riftpipe_config_dir.clone())
                .or_insert(RecursiveMode::NonRecursive);
        }
        if let Some(parent) = store.config.tui_config_path.parent() {
            if parent.is_dir() {
                desired
                    .entry(parent.to_path_buf())
                    .or_insert(RecursiveMode::NonRecursive);
            }
        }

        // Unwatch removed directories.
        let to_remove: Vec<PathBuf> = self
            .watched_dirs
            .iter()
            .filter(|d| !desired.contains_key(*d))
            .cloned()
            .collect();
        for dir in to_remove {
            let _ = self.watcher.unwatch(&dir);
            self.watched_dirs.remove(&dir);
        }

        // Watch newly added directories.
        for (dir, mode) in desired {
            if !self.watched_dirs.contains(&dir) && self.watcher.watch(&dir, mode).is_ok() {
                self.watched_dirs.insert(dir);
            }
        }
    }

    /// Drain incoming notify events and return a coalesced [`WatchBatch`] once the debounce window
    /// has elapsed.
    pub fn poll_batch(&mut self, store: &BoardStore) -> Option<WatchBatch> {
        while let Ok(ev_res) = self.rx.try_recv() {
            if let Ok(ev) = ev_res {
                if !ev.paths.is_empty() {
                    self.pending_paths.extend(ev.paths);
                    self.last_event_at = Some(Instant::now());
                }
            }
        }

        let last = self.last_event_at?;
        if last.elapsed() < self.debounce {
            return None;
        }

        self.last_event_at = None;
        let paths = std::mem::take(&mut self.pending_paths);
        let batch = store.classify_paths(&paths);
        if batch.is_empty() {
            None
        } else {
            Some(batch)
        }
    }
}

// ---------------------------------------------------------------------------
// Internal helpers
// ---------------------------------------------------------------------------

fn paths_match(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    match (a.file_name(), b.file_name()) {
        (Some(fa), Some(fb)) if fa == fb => {
            match (a.parent().and_then(|p| fs::canonicalize(p).ok()), b.parent().and_then(|p| fs::canonicalize(p).ok())) {
                (Some(pa), Some(pb)) => pa == pb,
                _ => false,
            }
        }
        _ => false,
    }
}

fn is_direct_child_of(path: &Path, dir: &Path) -> bool {
    let Some(parent) = path.parent() else {
        return false;
    };
    if parent == dir {
        return true;
    }
    match (fs::canonicalize(parent).ok(), fs::canonicalize(dir).ok()) {
        (Some(a), Some(b)) => a == b,
        _ => false,
    }
}

fn resolve_device_id(config: &ResolvedConfig, author: &str) -> String {
    let Ok(inst) = install_id(&config.riftboard_config_dir) else {
        return String::new();
    };
    device_id_for("riftboard", author, &inst)
}

fn load_seen_store(path: &Path) -> SeenStore {
    match fs::read_to_string(path) {
        Ok(raw) => SeenStore::from_json_str(&raw),
        Err(_) => SeenStore::default(),
    }
}

/// Atomically write UTF-8 text to `path` via dot-temp `.riftboard-tmp.<pid>.<seq>` + rename.
pub fn atomic_write_text(path: &Path, content: &str) -> io::Result<()> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)?;
    }
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let seq = TMP_COUNTER.fetch_add(1, AtomicOrdering::Relaxed);
    let tmp = parent.join(format!(".riftboard-tmp.{}.{seq}", std::process::id()));
    fs::write(&tmp, content)?;
    if let Err(err) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }
    Ok(())
}
/// Generate a unique `tk_<8hex>` card id that does not collide with any live or archived card
/// in `board`.
fn generate_unique_card_id(board: &BoardData) -> String {
    let mut state = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0)
        ^ ((std::process::id() as u64).rotate_left(17))
        ^ TMP_COUNTER.fetch_add(1, AtomicOrdering::Relaxed).wrapping_mul(0x9E37_79B9_7F4A_7C15);

    loop {
        // SplitMix64 step for well-distributed 32-bit hex id.
        state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^= z >> 31;
        let id = format!("tk_{:08x}", (z & 0xFFFF_FFFF) as u32);
        if !board.cards.contains_key(&id)
            && !board.archived_cards.contains_key(&id)
            && !board.dir.join("tickets").join(&id).exists()
            && !board.dir.join("archive").join(&id).exists()
        {
            return id;
        }
    }
}

/// Atomically persist `seen.json` via dot-temp + rename.
pub fn save_seen_store_atomic(path: &Path, store: &SeenStore) -> io::Result<()> {
    let json = store
        .to_json_string()
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    atomic_write_text(path, &format!("{json}\n"))
}

fn read_run_state(riftpipe_config_dir: &Path) -> (bool, Option<RunStatus>) {
    let run_alive = lock_held(&riftpipe_config_dir.join(RUN_LOCK_FILE));
    let run_status = read_run_status(&riftpipe_config_dir.join(RUN_STATUS_FILE)).ok();
    (run_alive, run_status)
}

fn is_board_dir(dir: &Path) -> bool {
    dir.join(BOARD_MD_FILE).is_file() || dir.join(BOARD_NAME_FILE).is_file()
}

/// Discover boards from `<riftpipe_config_dir>/boards.toml` plus subdirectories of `boards_dir`.
pub fn discover_boards(config: &ResolvedConfig) -> Vec<DiscoveredBoard> {
    let list_path = config.riftpipe_config_dir.join(LIST_FILE);
    let listed_entries = BoardList::load(&list_path)
        .map(|l| l.boards)
        .unwrap_or_default();

    let mut by_slug: BTreeMap<String, DiscoveredBoard> = BTreeMap::new();
    let mut listed_canon_dirs: BTreeSet<PathBuf> = BTreeSet::new();

    let locked = config.locked_board.as_deref();

    for entry in listed_entries {
        if let Some(wanted) = locked {
            if entry.slug != wanted {
                continue;
            }
        }
        if let Ok(canon) = fs::canonicalize(&entry.dir) {
            listed_canon_dirs.insert(canon);
        }
        by_slug.insert(
            entry.slug.clone(),
            DiscoveredBoard {
                slug: entry.slug.clone(),
                dir: entry.dir.clone(),
                listed: Some(entry),
            },
        );
    }

    if let Ok(rd) = fs::read_dir(&config.boards_dir) {
        for entry in rd.flatten() {
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if !ft.is_dir() {
                continue;
            }
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            if name.starts_with('.') {
                continue;
            }
            if let Some(wanted) = locked {
                if name != wanted {
                    continue;
                }
            }
            let sub = entry.path();
            if !is_board_dir(&sub) {
                continue;
            }
            if by_slug.contains_key(&name) {
                continue;
            }
            if let Ok(canon) = fs::canonicalize(&sub) {
                if listed_canon_dirs.contains(&canon) {
                    continue;
                }
            }
            by_slug.insert(
                name.clone(),
                DiscoveredBoard {
                    slug: name,
                    dir: sub,
                    listed: None,
                },
            );
        }
    }

    by_slug.into_values().collect()
}

fn compute_board_sync_health(
    slug: &str,
    dir: &Path,
    listed: Option<&BoardEntry>,
    run_alive: bool,
    run_status: Option<&RunStatus>,
    now_secs: u64,
) -> SyncHealth {
    if let Some(entry) = listed {
        return board_status_report(entry, run_alive, run_status, now_secs).health;
    }

    // Unlisted board: check board dir first, then parent dir (for `riftpipe connect <link> ~/boards`).
    let peer_dir = if peer_running(dir) {
        dir.to_path_buf()
    } else if let Some(parent) = dir.parent() {
        if peer_running(parent) {
            parent.to_path_buf()
        } else if dir.join(SYNC_FILE).is_file() || dir.join(PEER_LOCK_FILE).is_file() {
            dir.to_path_buf()
        } else if parent.join(SYNC_FILE).is_file() || parent.join(PEER_LOCK_FILE).is_file() {
            parent.to_path_buf()
        } else {
            dir.to_path_buf()
        }
    } else {
        dir.to_path_buf()
    };

    let sync = read_sync_status(&peer_dir);
    let running = peer_running(&peer_dir);
    sync_health(&SyncHealthInputs {
        board: slug,
        listed: false,
        peer_running: running,
        file: sync.as_ref(),
        run_alive,
        run_board: None,
        now: now_secs,
    })
}

#[allow(clippy::too_many_arguments)]
fn load_board_data(
    disc: &DiscoveredBoard,
    run_alive: bool,
    run_status: Option<&RunStatus>,
    now_secs: u64,
    now_iso: &str,
    my_device_id: &str,
    seen: &mut SeenStore,
    seen_dirty: &mut bool,
) -> BoardData {
    let board_md_text = fs::read_to_string(disc.dir.join(BOARD_MD_FILE)).unwrap_or_default();
    let parsed_md = parse_board_md(&board_md_text);
    let columns = if parsed_md.columns.is_empty() {
        DEFAULT_COLUMNS.iter().map(|s| (*s).to_string()).collect()
    } else {
        parsed_md.columns
    };

    let (sync_health, fingerprint, report_name) = if let Some(ref entry) = disc.listed {
        let report = board_status_report(entry, run_alive, run_status, now_secs);
        (report.health, report.fingerprint, report.name)
    } else {
        let health = compute_board_sync_health(
            &disc.slug,
            &disc.dir,
            None,
            run_alive,
            run_status,
            now_secs,
        );
        let fp = dir_topic(&disc.dir).map(|t| topic_fingerprint(&t));
        let name = read_name(&disc.dir);
        (health, fp, name)
    };

    let name = report_name
        .or_else(|| {
            if !board_md_text.is_empty() && parsed_md.title != "Board" {
                Some(parsed_md.title.clone())
            } else {
                None
            }
        })
        .unwrap_or_else(|| disc.slug.clone());

    let seen_key = fingerprint
        .clone()
        .unwrap_or_else(|| format!("slug:{}", disc.slug));
    if !seen.boards.contains_key(&seen_key) {
        seen.get_or_init(&seen_key, now_iso);
        *seen_dirty = true;
    }

    let events = read_card_events(&disc.dir);
    let other_changes = last_change_by_others(&events, my_device_id);
    let all_updates = last_change_by_card(&events);
    let seen_state = seen.boards.get(&seen_key);

    let mut cards = load_cards_dir(
        &disc.dir.join("tickets"),
        false,
        &columns,
        &other_changes,
        &all_updates,
        seen_state,
    );
    let archived_cards = load_cards_dir(
        &disc.dir.join("archive"),
        true,
        &columns,
        &other_changes,
        &all_updates,
        seen_state,
    );
    let decisions = load_decisions_dir(&disc.dir.join(DECISIONS_DIR));
    refresh_card_decision_flags(&mut cards, &decisions);

    BoardData {
        slug: disc.slug.clone(),
        name,
        dir: disc.dir.clone(),
        listed: disc.listed.clone(),
        columns,
        repo: parsed_md.repo,
        fingerprint,
        seen_key,
        sync_health,
        cards,
        archived_cards,
        decisions,
    }
}

fn load_decisions_dir(dir: &Path) -> BTreeMap<String, Decision> {
    let mut out = BTreeMap::new();
    let Ok(rd) = fs::read_dir(dir) else {
        return out;
    };
    for entry in rd.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if !ft.is_dir() {
            continue;
        }
        let Ok(id) = entry.file_name().into_string() else {
            continue;
        };
        if id.starts_with('.') {
            continue;
        }
        if let Some(dec) = load_single_decision(&entry.path()) {
            out.insert(dec.meta.id.clone(), dec);
        }
    }
    out
}

fn load_single_decision(dec_dir: &Path) -> Option<Decision> {
    let meta_raw = fs::read_to_string(dec_dir.join(DECISION_META_FILE)).ok()?;
    let meta = parse_decision_meta(&meta_raw).ok()?;
    let raw_body = fs::read_to_string(dec_dir.join(DECISION_MD_FILE)).unwrap_or_default();
    let parsed = parse_decision_md(&raw_body);
    let mut answers: Vec<DecisionAnswer> = Vec::new();
    if let Ok(rd) = fs::read_dir(dec_dir.join(DECISION_ANSWERS_DIR)) {
        for entry in rd.flatten() {
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            if name.starts_with('.') || !name.ends_with(".md") {
                continue;
            }
            let Ok(text) = fs::read_to_string(entry.path()) else {
                continue;
            };
            if let Some(ans) = parse_decision_answer(&name, text.trim()) {
                answers.push(ans);
            }
        }
    }
    answers.sort_by(|a, b| a.id.cmp(&b.id));
    Some(Decision {
        meta,
        raw_body,
        message: parsed.message,
        options: parsed.options,
        recommended: parsed.recommended,
        answers,
    })
}

fn refresh_card_decision_flags(
    cards: &mut BTreeMap<String, StoredCard>,
    decisions: &BTreeMap<String, Decision>,
) {
    let mut open_by_ticket: BTreeMap<&str, usize> = BTreeMap::new();
    for dec in decisions.values() {
        if dec.is_open() {
            if let Some(ref ticket_id) = dec.meta.ticket {
                *open_by_ticket.entry(ticket_id.as_str()).or_insert(0) += 1;
            }
        }
    }
    for (card_id, stored) in cards.iter_mut() {
        let linked_open = open_by_ticket.get(card_id.as_str()).copied().unwrap_or(0);
        let comment_texts: Vec<&str> = stored.comments.iter().map(|c| c.text.as_str()).collect();
        let legacy_open = card_has_open_decision(
            &stored.card.description,
            &stored.card.tags,
            &comment_texts,
        );
        stored.open_decision_count = linked_open.max(stored.open_decisions.len());
        stored.has_open_decision = linked_open > 0 || legacy_open;
    }
}

fn load_cards_dir(
    dir: &Path,
    archived: bool,
    columns: &[String],
    other_changes: &BTreeMap<String, String>,
    all_updates: &BTreeMap<String, String>,
    seen_state: Option<&riftboard_core::seen::SeenState>,
) -> BTreeMap<String, StoredCard> {
    let mut out = BTreeMap::new();
    let Ok(rd) = fs::read_dir(dir) else {
        return out;
    };
    for entry in rd.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if !ft.is_dir() {
            continue;
        }
        let Ok(id) = entry.file_name().into_string() else {
            continue;
        };
        if id.starts_with('.') {
            continue;
        }
        let stored = load_single_card(
            &entry.path(),
            &id,
            archived,
            columns,
            other_changes.get(&id).map(String::as_str),
            all_updates.get(&id).map(String::as_str),
            seen_state,
        );
        out.insert(id, stored);
    }
    out
}

fn load_single_card(
    card_dir: &Path,
    id: &str,
    archived: bool,
    columns: &[String],
    last_other_change: Option<&str>,
    latest_event_ts: Option<&str>,
    seen_state: Option<&riftboard_core::seen::SeenState>,
) -> StoredCard {
    let card_md = fs::read_to_string(card_dir.join(CARD_MD_FILE)).unwrap_or_default();
    let row_text = fs::read_to_string(card_dir.join(ROW_FILE))
        .ok()
        .or_else(|| fs::read_to_string(card_dir.join("meta.toml")).ok());

    let card = if archived {
        card_from_files(id, &card_md, row_text.as_deref().unwrap_or(""), columns)
    } else {
        live_card_from_files(id, &card_md, row_text.as_deref(), columns)
    };

    let comments = load_comments(&card_dir.join("comments"));
    let attachments = load_attachments(&card_dir.join("attachments"));
    let comment_texts: Vec<&str> = comments.iter().map(|c| c.text.as_str()).collect();
    let open_dec = open_decisions(&card.description, &comment_texts);
    let has_open_dec = card_has_open_decision(&card.description, &card.tags, &comment_texts);

    let updated = latest_event_ts
        .map(str::to_string)
        .or_else(|| latest_comment_ts(&comments));

    let unread = !archived
        && seen_state.is_some_and(|st| is_changed(st, id, last_other_change));

    StoredCard {
        card,
        archived,
        comments,
        attachments,
        open_decisions: open_dec,
        has_open_decision: has_open_dec,
        open_decision_count: 0,
        updated,
        last_change_by_others: last_other_change.map(str::to_string),
        unread,
    }
}

fn load_comments(dir: &Path) -> Vec<Comment> {
    let Ok(rd) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut comments = Vec::new();
    for entry in rd.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if !ft.is_file() {
            continue;
        }
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if name.starts_with('.') || !name.ends_with(".md") {
            continue;
        }
        let Ok(text) = fs::read_to_string(entry.path()) else {
            continue;
        };
        if let Some(comment) = parse_comment(&name, &text) {
            comments.push(comment);
        }
    }
    comments.sort_by(|a, b| a.ts.cmp(&b.ts).then_with(|| a.id.cmp(&b.id)));
    comments
}
fn load_attachments(dir: &Path) -> Vec<String> {
    let Ok(rd) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut attachments = Vec::new();
    for entry in rd.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if !ft.is_file() {
            continue;
        }
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if name.starts_with('.') {
            continue;
        }
        attachments.push(name);
    }
    attachments.sort();
    attachments
}


fn latest_comment_ts(comments: &[Comment]) -> Option<String> {
    comments.last().map(|c| {
        // Comment filenames replace `:` with `-` in the time component (`2026-12-20T10-00-00.000Z`).
        restore_iso_colons(&c.ts)
    })
}

fn restore_iso_colons(ts: &str) -> String {
    if let Some((date, time)) = ts.split_once('T') {
        let mut fixed = String::with_capacity(ts.len());
        fixed.push_str(date);
        fixed.push('T');
        let mut replaced = 0;
        for ch in time.chars() {
            if ch == '-' && replaced < 2 {
                fixed.push(':');
                replaced += 1;
            } else {
                fixed.push(ch);
            }
        }
        fixed
    } else {
        ts.to_string()
    }
}

fn read_card_events(board_dir: &Path) -> Vec<CardEvent> {
    let Ok(raw_events) = read_events(board_dir, None) else {
        return Vec::new();
    };
    raw_events
        .into_iter()
        .filter_map(|v| serde_json::from_value::<CardEvent>(v).ok())
        .collect()
}

/// Pick a non-colliding comment filename inside `comments_dir`.
///
/// If `<stem>.md` does not exist yet, returns `<stem>.md`. Otherwise appends `-2`, `-3`, …
/// before `.md` so back-to-back writes within the same millisecond never overwrite an earlier
/// comment file.
fn unique_comment_filename(comments_dir: &Path, base_filename: &str) -> String {
    if !comments_dir.join(base_filename).exists() {
        return base_filename.to_string();
    }
    let stem = base_filename.strip_suffix(".md").unwrap_or(base_filename);
    let mut suffix = 2u32;
    loop {
        let candidate = format!("{stem}-{suffix}.md");
        if !comments_dir.join(&candidate).exists() {
            return candidate;
        }
        suffix += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::DEFAULT_WEB_URL;
    use riftboard_boards::list::Role;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(label: &str) -> Self {
            let seq = TMP_COUNTER.fetch_add(1, AtomicOrdering::Relaxed);
            let dir = std::env::temp_dir().join(format!(
                "riftboard-tui-store-{}-{label}-{seq}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn make_test_config(root: &Path) -> ResolvedConfig {
        let boards_dir = root.join("boards");
        let rb_cfg = root.join("config/riftboard");
        let rp_cfg = root.join("config/riftpipe");
        fs::create_dir_all(&boards_dir).unwrap();
        fs::create_dir_all(&rb_cfg).unwrap();
        fs::create_dir_all(&rp_cfg).unwrap();
        ResolvedConfig {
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
        }
    }

    fn write_board(dir: &Path, title: &str, cols: &[&str]) {
        fs::create_dir_all(dir.join("tickets")).unwrap();
        let mut md = format!("# {title}\n\n");
        for c in cols {
            md.push_str(&format!("- {c}\n"));
        }
        fs::write(dir.join("board.md"), md).unwrap();
    }

    fn write_card(board_dir: &Path, id: &str, title: &str, desc: &str, row_toml: &str) {
        let cdir = board_dir.join("tickets").join(id);
        fs::create_dir_all(&cdir).unwrap();
        fs::write(cdir.join("card.md"), format!("# {title}\n\n{desc}\n")).unwrap();
        fs::write(cdir.join("row.toml"), row_toml).unwrap();
    }

    #[test]
    fn discovers_listed_and_dir_boards_without_duplicates_and_handles_stopped_daemon() {
        let tmp = TempDir::new("discover");
        let cfg = make_test_config(tmp.path());

        let alpha_dir = cfg.boards_dir.join("alpha");
        let beta_dir = tmp.path().join("external/beta");
        write_board(&alpha_dir, "Alpha Board", &["Todo", "Doing", "Done"]);
        write_board(&beta_dir, "Beta Board", &["Todo", "Review", "Done"]);
        write_card(
            &alpha_dir,
            "tk_01",
            "First card",
            "- [x] one\n- [ ] two",
            "column = \"Todo\"\nposition = 0\ndone = false\n",
        );
        write_card(
            &beta_dir,
            "tk_02",
            "Review card",
            "Needs review",
            "column = \"Review\"\nposition = 0\ndone = false\ntags = \"for-owner\"\n",
        );

        // Register both alpha (same path as boards_dir/alpha) and external beta in boards.toml.
        let mut list = BoardList::new();
        list.add(BoardEntry {
            slug: "alpha".into(),
            dir: alpha_dir.clone(),
            role: Role::Host,
            access: None,
            restricted: false,
            request_name: None,
            link: None,
            name: None,
            telemetry: false,
            telemetry_cap_bytes: None,
        })
        .unwrap();
        list.add(BoardEntry {
            slug: "beta".into(),
            dir: beta_dir.clone(),
            role: Role::Join,
            access: None,
            restricted: false,
            request_name: None,
            link: None,
            name: Some("Beta Cached".into()),
            telemetry: false,
            telemetry_cap_bytes: None,
        })
        .unwrap();
        list.save(&cfg.riftpipe_config_dir.join(LIST_FILE)).unwrap();

        // Also add an unlisted board in boards_dir.
        let gamma_dir = cfg.boards_dir.join("gamma");
        write_board(&gamma_dir, "Gamma Local", &["Todo", "Done"]);

        let store = BoardStore::load(cfg);
        assert_eq!(store.board_slugs(), vec!["alpha", "beta", "gamma"]);
        assert_eq!(store.boards["alpha"].cards.len(), 1);
        assert_eq!(store.boards["beta"].cards.len(), 1);
        // Daemon is stopped: store loads cleanly without blocking and reports Stopped.
        assert_eq!(store.aggregate_sync_badge(), SyncBadge::Stopped);
    }

    #[test]
    fn incremental_card_reload_updates_only_changed_card() {
        let tmp = TempDir::new("incremental");
        let cfg = make_test_config(tmp.path());
        let alpha_dir = cfg.boards_dir.join("alpha");
        write_board(&alpha_dir, "Alpha", &["Todo", "Done"]);
        write_card(
            &alpha_dir,
            "tk_01",
            "Original title",
            "body",
            "column = \"Todo\"\nposition = 0\ndone = false\n",
        );
        write_card(
            &alpha_dir,
            "tk_02",
            "Untouched",
            "body",
            "column = \"Todo\"\nposition = 1\ndone = false\n",
        );

        let mut store = BoardStore::load(cfg);
        assert_eq!(store.get_card("alpha", "tk_01").unwrap().card.title, "Original title");

        // Edit tk_01 on disk and feed relative path via WatchBatch.
        write_card(
            &alpha_dir,
            "tk_01",
            "Updated title",
            "new body",
            "column = \"Done\"\nposition = 0\ndone = true\n",
        );
        let batch = store.classify_paths(&[alpha_dir.join("tickets/tk_01/card.md")]);
        let outcome = store.apply_watch_batch(&batch);
        assert!(outcome.cards_changed);
        assert!(!outcome.boards_changed);
        assert_eq!(store.get_card("alpha", "tk_01").unwrap().card.title, "Updated title");
        assert_eq!(store.get_card("alpha", "tk_01").unwrap().card.column, "Done");
        assert_eq!(store.get_card("alpha", "tk_02").unwrap().card.title, "Untouched");

        // Ignored dot-temp path triggers noop.
        let noop_batch = store.classify_paths(&[alpha_dir.join("tickets/tk_01/.riftboard-tmp.1")]);
        let noop = store.apply_watch_batch(&noop_batch);
        assert!(!noop.cards_changed);
    }

    #[test]
    fn seen_json_persists_atomically_and_clears_unread_dot() {
        let tmp = TempDir::new("seen");
        let cfg = make_test_config(tmp.path());
        let alpha_dir = cfg.boards_dir.join("alpha");
        write_board(&alpha_dir, "Alpha", &["Todo", "Done"]);
        write_card(
            &alpha_dir,
            "tk_01",
            "Unread card",
            "desc",
            "column = \"Todo\"\nposition = 0\ndone = false\n",
        );

        // Pre-seed seen.json with an older watermark, and write an event from another device.
        fs::write(
            &cfg.seen_path,
            r#"{"slug:alpha":{"since":"2026-12-01T00:00:00.000Z","cards":{}}}"#,
        )
        .unwrap();
        append_event(
            &alpha_dir,
            "",
            "other-device-hex",
            "card.edit",
            &serde_json::json!({ "id": "tk_01" }),
            "2026-12-20T10:00:00.000Z",
        )
        .unwrap();

        let mut store = BoardStore::load(cfg.clone());
        assert!(store.get_card("alpha", "tk_01").unwrap().unread);
        assert_eq!(
            store.get_card("alpha", "tk_01").unwrap().updated.as_deref(),
            Some("2026-12-20T10:00:00.000Z")
        );

        let cleared = store
            .mark_card_seen_at("alpha", "tk_01", "2026-12-20T12:00:00.000Z")
            .unwrap();
        assert!(cleared);
        assert!(!store.get_card("alpha", "tk_01").unwrap().unread);

        // Reloading from disk preserves seen state (no unread dot).
        let reloaded = BoardStore::load(cfg);
        assert!(!reloaded.get_card("alpha", "tk_01").unwrap().unread);
    }

    #[test]
    fn tui_toml_hot_reloads_and_preserves_previous_on_invalid_toml() {
        let tmp = TempDir::new("tui-hot");
        let cfg = make_test_config(tmp.path());
        let tui_path = cfg.tui_config_path.clone();

        let mut store = BoardStore::load(cfg);
        assert_eq!(store.tui_config.views.len(), 1);
        assert_eq!(store.tui_config.views[0].name, "Board");

        fs::write(
            &tui_path,
            "default_view = \"custom\"\n[[view]]\nid = \"custom\"\nname = \"Custom\"\n",
        )
        .unwrap();
        let batch = store.classify_paths(std::slice::from_ref(&tui_path));
        let outcome = store.apply_watch_batch(&batch);
        assert!(outcome.tui_config_reloaded);
        assert_eq!(store.tui_config.views.len(), 1);
        assert_eq!(store.tui_config.views[0].name, "Custom");

        // Broken TOML keeps the previous valid config and surfaces a warning.
        fs::write(&tui_path, "[[view]\nbroken = [").unwrap();
        let outcome2 = store.apply_watch_batch(&batch);
        assert!(!outcome2.tui_config_reloaded);
        assert!(outcome2.warning.is_some());
        assert_eq!(store.tui_config.views.len(), 1);
        assert_eq!(store.tui_config.views[0].name, "Custom");
    }

    #[test]
    fn answer_decision_writes_comment_logs_events_auto_untags_and_leaves_card_md_untouched() {
        let tmp = TempDir::new("decision-answer");
        let cfg = make_test_config(tmp.path());
        let alpha_dir = cfg.boards_dir.join("alpha");
        write_board(&alpha_dir, "Alpha", &["Todo", "Doing", "Done"]);
        let original_desc = "## Decision: tui-stack\n\nWhich stack?\n\n1. **(Recommended)** Rust ratatui\n2. Deno TUI";
        write_card(
            &alpha_dir,
            "tk_01",
            "TUI stack",
            original_desc,
            "column = \"Doing\"\ndone = false\nposition = 0\ntag-owner-decision = true\n",
        );
        let card_md_path = alpha_dir.join("tickets/tk_01/card.md");
        let card_md_before = fs::read_to_string(&card_md_path).unwrap();

        let mut store = BoardStore::load(cfg);
        assert_eq!(store.get_card("alpha", "tk_01").unwrap().open_decisions.len(), 1);

        let posted = store
            .answer_decision_at(
                "alpha",
                "tk_01",
                Some("tui-stack"),
                &DecisionAnswerInput::Option {
                    number: 1,
                    label: "**(Recommended)** Rust ratatui".to_string(),
                },
                "2026-12-20T14:00:00.123Z",
            )
            .unwrap();

        assert!(posted.auto_untagged);
        assert!(posted.comment_path.is_file());
        assert_eq!(
            fs::read_to_string(&posted.comment_path).unwrap(),
            "Decision [tui-stack]: 1 (Rust ratatui)\n"
        );
        // card.md MUST NOT be touched.
        assert_eq!(fs::read_to_string(&card_md_path).unwrap(), card_md_before);

        // #owner-decision auto-removed from row.toml and card reloaded cleanly.
        let card_after = store.get_card("alpha", "tk_01").unwrap();
        assert!(!card_after.has_open_decision);
        assert!(card_after.open_decisions.is_empty());
        assert!(!card_after.card.tags.iter().any(|t| t == OWNER_DECISION));
        let row_after = fs::read_to_string(alpha_dir.join("tickets/tk_01/row.toml")).unwrap();
        assert!(!row_after.contains("tag-owner-decision"));
        assert!(row_after.contains("column = \"Doing\""));

        // Event log contains batched file.create (comment) and record.update (row.toml untag).
        let events = read_events(&alpha_dir, None).unwrap();
        let expected_comment_path = format!("tickets/tk_01/comments/{}.md", posted.comment_id);
        let comment_ev = events
            .iter()
            .find(|e| {
                e.get("kind").and_then(|v| v.as_str()) == Some("file.create")
                    && e.get("path").and_then(|v| v.as_str()) == Some(expected_comment_path.as_str())
            })
            .expect("file.create comment event logged");
        assert_eq!(comment_ev["author"], "tester");

        let tag_ev = events
            .iter()
            .find(|e| {
                e.get("kind").and_then(|v| v.as_str()) == Some("record.update")
                    && e.get("path").and_then(|v| v.as_str()) == Some("tickets/tk_01/row.toml")
            })
            .expect("record.update row.toml event logged");
        assert_eq!(tag_ev["removed"]["tag-owner-decision"], serde_json::json!(true));
        assert_eq!(tag_ev["author"], "tester");
        assert!(comment_ev["batch"].is_string());
        assert_eq!(comment_ev["batch"], tag_ev["batch"]);

        // Undo deletes comment, restores #owner-decision, and brings decision back.
        store
            .undo_decision_at(&posted, "2026-12-20T14:00:05.000Z")
            .unwrap();
        assert!(!posted.comment_path.exists());
        let card_restored = store.get_card("alpha", "tk_01").unwrap();
        assert!(card_restored.has_open_decision);
        assert_eq!(card_restored.open_decisions.len(), 1);
        assert!(card_restored.card.tags.iter().any(|t| t == OWNER_DECISION));

        let events_after_undo = read_events(&alpha_dir, None).unwrap();
        let undo_del = events_after_undo
            .iter()
            .find(|e| {
                e.get("kind").and_then(|v| v.as_str()) == Some("file.delete")
                    && e.get("path").and_then(|v| v.as_str()) == Some(expected_comment_path.as_str())
            })
            .expect("file.delete comment event logged");
        let undo_retag = events_after_undo
            .iter()
            .find(|e| {
                e.get("kind").and_then(|v| v.as_str()) == Some("record.update")
                    && e.get("path").and_then(|v| v.as_str()) == Some("tickets/tk_01/row.toml")
                    && e.get("set")
                        .and_then(|s| s.get("tag-owner-decision"))
                        .and_then(|v| v.get("to"))
                        == Some(&serde_json::json!(true))
            })
            .expect("record.update retag event logged");
        assert!(undo_del["batch"].is_string());
        assert_eq!(undo_del["batch"], undo_retag["batch"]);
    }

    #[test]
    fn multi_decision_card_keeps_owner_decision_until_last_is_answered() {
        let tmp = TempDir::new("multi-decision");
        let cfg = make_test_config(tmp.path());
        let alpha_dir = cfg.boards_dir.join("alpha");
        write_board(&alpha_dir, "Alpha", &["Todo", "Done"]);
        let desc = "## Decision: first\n\nPick A or B?\n\n1. A (recommended)\n2. B\n\n## Decision: second\n\nPick C or D?\n\n1. C\n2. D";
        write_card(
            &alpha_dir,
            "tk_02",
            "Two decisions",
            desc,
            "column = \"Todo\"\ndone = false\nposition = 0\ntag-owner-decision = true\n",
        );

        let mut store = BoardStore::load(cfg);
        assert_eq!(store.get_card("alpha", "tk_02").unwrap().open_decisions.len(), 2);

        // Answering 1 of 2 keeps #owner-decision.
        let p1 = store
            .answer_decision_at(
                "alpha",
                "tk_02",
                Some("first"),
                &DecisionAnswerInput::Option {
                    number: 1,
                    label: "A (recommended)".to_string(),
                },
                "2026-12-20T14:01:00.000Z",
            )
            .unwrap();
        assert!(!p1.auto_untagged);
        let mid = store.get_card("alpha", "tk_02").unwrap();
        assert_eq!(mid.open_decisions.len(), 1);
        assert_eq!(mid.open_decisions[0].slug.as_deref(), Some("second"));
        assert!(mid.card.tags.iter().any(|t| t == OWNER_DECISION));

        // Answering 2 of 2 removes #owner-decision.
        let p2 = store
            .answer_decision_at(
                "alpha",
                "tk_02",
                Some("second"),
                &DecisionAnswerInput::Option {
                    number: 2,
                    label: "D".to_string(),
                },
                "2026-12-20T14:01:02.000Z",
            )
            .unwrap();
        assert!(p2.auto_untagged);
        let done = store.get_card("alpha", "tk_02").unwrap();
        assert!(done.open_decisions.is_empty());
        assert!(!done.has_open_decision);
        assert!(!done.card.tags.iter().any(|t| t == OWNER_DECISION));
    }

    #[test]
    fn same_millisecond_decision_answers_do_not_collide_and_undo_cleanly() {
        let tmp = TempDir::new("same-ms-decision");
        let cfg = make_test_config(tmp.path());
        let alpha_dir = cfg.boards_dir.join("alpha");
        write_board(&alpha_dir, "Alpha", &["Todo", "Done"]);
        let desc = "## Decision: first\n\nPick A or B?\n\n1. A (recommended)\n2. B\n\n## Decision: second\n\nPick C or D?\n\n1. C\n2. D";
        write_card(
            &alpha_dir,
            "tk_02",
            "Two decisions",
            desc,
            "column = \"Todo\"\ndone = false\nposition = 0\ntag-owner-decision = true\n",
        );

        let mut store = BoardStore::load(cfg);
        let ts = "2026-12-20T14:01:00.000Z";

        let p1 = store
            .answer_decision_at(
                "alpha",
                "tk_02",
                Some("first"),
                &DecisionAnswerInput::Option {
                    number: 1,
                    label: "A (recommended)".to_string(),
                },
                ts,
            )
            .unwrap();
        let p2 = store
            .answer_decision_at(
                "alpha",
                "tk_02",
                Some("second"),
                &DecisionAnswerInput::Option {
                    number: 2,
                    label: "D".to_string(),
                },
                ts,
            )
            .unwrap();

        assert_ne!(p1.comment_path, p2.comment_path);
        assert_ne!(p1.comment_id, p2.comment_id);
        assert!(p2.comment_id.ends_with("-2"));
        assert!(p1.comment_path.exists());
        assert!(p2.comment_path.exists());
        assert!(!p1.auto_untagged);
        assert!(p2.auto_untagged);

        let done = store.get_card("alpha", "tk_02").unwrap();
        assert!(done.open_decisions.is_empty());
        assert!(!done.has_open_decision);
        assert!(!done.card.tags.iter().any(|t| t == OWNER_DECISION));
        assert_eq!(done.comments.len(), 2);

        // Undoing the second answer removes only the `-2` file and keeps the first answered.
        store.undo_decision_at(&p2, ts).unwrap();
        assert!(p1.comment_path.exists());
        assert!(!p2.comment_path.exists());
        let after_undo = store.get_card("alpha", "tk_02").unwrap();
        assert_eq!(after_undo.open_decisions.len(), 1);
        assert_eq!(after_undo.open_decisions[0].slug.as_deref(), Some("second"));
        assert!(after_undo.card.tags.iter().any(|t| t == OWNER_DECISION));
        assert_eq!(after_undo.comments.len(), 1);

        // Verify event log recorded exact comment paths for both adds and the delete.
        let events = read_events(&alpha_dir, None).unwrap();
        let add_paths: Vec<&str> = events
            .iter()
            .filter(|e| e.get("kind").and_then(|v| v.as_str()) == Some("file.create"))
            .filter_map(|e| e.get("path").and_then(|v| v.as_str()))
            .collect();
        assert_eq!(
            add_paths,
            vec![
                format!("tickets/tk_02/comments/{}.md", p1.comment_id),
                format!("tickets/tk_02/comments/{}.md", p2.comment_id),
            ]
        );
        let del_paths: Vec<&str> = events
            .iter()
            .filter(|e| e.get("kind").and_then(|v| v.as_str()) == Some("file.delete"))
            .filter_map(|e| e.get("path").and_then(|v| v.as_str()))
            .collect();
        assert_eq!(
            del_paths,
            vec![format!("tickets/tk_02/comments/{}.md", p2.comment_id)]
        );
    }

    #[test]
    fn fallback_owner_decision_card_accepts_free_text_and_auto_untags() {
        let tmp = TempDir::new("fallback-decision");
        let cfg = make_test_config(tmp.path());
        let alpha_dir = cfg.boards_dir.join("alpha");
        write_board(&alpha_dir, "Alpha", &["Todo", "Done"]);
        write_card(
            &alpha_dir,
            "tk_03",
            "Fallback card",
            "Should we ship this week or next?",
            "column = \"Todo\"\ndone = false\nposition = 0\ntag-owner-decision = true\n",
        );

        let mut store = BoardStore::load(cfg);
        let card = store.get_card("alpha", "tk_03").unwrap();
        assert!(card.open_decisions.is_empty());
        assert!(card.has_open_decision);

        let posted = store
            .answer_decision_at(
                "alpha",
                "tk_03",
                None,
                &DecisionAnswerInput::FreeText("Ship next week".to_string()),
                "2026-12-20T14:02:00.000Z",
            )
            .unwrap();
        assert!(posted.auto_untagged);
        assert_eq!(posted.comment_text, "Decision: Ship next week");
        let after = store.get_card("alpha", "tk_03").unwrap();
        assert!(!after.has_open_decision);
        assert!(!after.card.tags.iter().any(|t| t == OWNER_DECISION));
    }

    #[test]
    fn tui_events_include_client_provenance_across_mutations() {
        let tmp = TempDir::new("tui-client-provenance");
        let cfg = make_test_config(tmp.path());
        let alpha_dir = cfg.boards_dir.join("alpha");
        write_board(&alpha_dir, "Alpha", &["Todo", "Doing", "Done"]);
        write_card(
            &alpha_dir,
            "tk_01",
            "Decision card",
            "## Decision\nPick one?\n\n1. Yes\n2. No\n\n- [ ] Step 1\n",
            "column = \"Todo\"\ndone = false\nposition = 0\ntag-owner-decision = true\n",
        );

        let mut store = BoardStore::load(cfg);
        let created_id = store
            .create_card_at("alpha", "Todo", "New card", "2026-12-20T15:00:00.000Z")
            .unwrap();
        store
            .move_card_at("alpha", &created_id, "Doing", "2026-12-20T15:00:01.000Z")
            .unwrap();
        store
            .set_card_tags_at("alpha", &created_id, "#tui", "2026-12-20T15:00:02.000Z")
            .unwrap();
        store
            .add_comment_at("alpha", &created_id, "hello", "2026-12-20T15:00:03.000Z")
            .unwrap();
        store
            .toggle_subtask_at("alpha", "tk_01", 0, "2026-12-20T15:00:04.000Z")
            .unwrap();
        let posted = store
            .answer_decision_at(
                "alpha",
                "tk_01",
                None,
                &DecisionAnswerInput::Option {
                    number: 1,
                    label: "Yes".to_string(),
                },
                "2026-12-20T15:00:05.000Z",
            )
            .unwrap();
        store
            .undo_decision_at(&posted, "2026-12-20T15:00:06.000Z")
            .unwrap();

        let card_path = store.card_md_path("alpha", &created_id).unwrap();
        let before_raw = fs::read_to_string(&card_path).unwrap();
        fs::write(&card_path, "# Renamed card\n\nUpdated body.\n").unwrap();
        store
            .record_external_card_edit_at(
                "alpha",
                &created_id,
                &before_raw,
                "2026-12-20T15:00:07.000Z",
            )
            .unwrap();

        let events = read_events(&alpha_dir, None).unwrap();
        let kinds: BTreeSet<&str> = events
            .iter()
            .filter_map(|e| e.get("kind").and_then(|v| v.as_str()))
            .collect();
        for expected in [
            "file.create",
            "file.update",
            "file.delete",
            "record.create",
            "record.update",
        ] {
            assert!(
                kinds.contains(expected),
                "expected event kind {expected} in {kinds:?}"
            );
        }
        // Verify create_card batched card.md + row.toml under one batch token.
        let created_card_path = format!("tickets/{created_id}/card.md");
        let created_row_path = format!("tickets/{created_id}/row.toml");
        let create_md = events
            .iter()
            .find(|e| {
                e.get("kind").and_then(|v| v.as_str()) == Some("file.create")
                    && e.get("path").and_then(|v| v.as_str()) == Some(created_card_path.as_str())
            })
            .expect("card.md file.create logged");
        let create_row = events
            .iter()
            .find(|e| {
                e.get("kind").and_then(|v| v.as_str()) == Some("record.create")
                    && e.get("path").and_then(|v| v.as_str()) == Some(created_row_path.as_str())
            })
            .expect("row.toml record.create logged");
        assert!(create_md["batch"].is_string());
        assert_eq!(create_md["batch"], create_row["batch"]);

        // Verify external $EDITOR edit captured both heading and bodyChanged.
        let ext_edit = events
            .iter()
            .find(|e| {
                e.get("kind").and_then(|v| v.as_str()) == Some("file.update")
                    && e.get("path").and_then(|v| v.as_str()) == Some(created_card_path.as_str())
            })
            .expect("external card.md file.update logged");
        assert_eq!(ext_edit["heading"]["to"], "Renamed card");
        assert_eq!(ext_edit["bodyChanged"], true);

        // Verify last_change_by_others detects unread changes from auto-captured events.
        let parsed_events: Vec<CardEvent> = events
            .iter()
            .filter_map(|v| serde_json::from_value(v.clone()).ok())
            .collect();
        let by_others = last_change_by_others(&parsed_events, "another-device");
        assert_eq!(
            by_others.get(&created_id).map(String::as_str),
            Some("2026-12-20T15:00:07.000Z")
        );
        assert_eq!(
            by_others.get("tk_01").map(String::as_str),
            Some("2026-12-20T15:00:06.000Z")
        );

        // Verify Store's updated timestamp reflects auto-captured events (not legacy id-only).
        assert_eq!(
            store.get_card("alpha", &created_id).unwrap().updated.as_deref(),
            Some("2026-12-20T15:00:07.000Z")
        );
        assert_eq!(
            store.get_card("alpha", "tk_01").unwrap().updated.as_deref(),
            Some("2026-12-20T15:00:06.000Z")
        );
        for ev in &events {
            assert_eq!(ev.get("author").and_then(|v| v.as_str()), Some("tester"));
            assert_eq!(ev.get("client").and_then(|v| v.as_str()), Some("tui"));
            assert_eq!(
                ev.get("clientVersion").and_then(|v| v.as_str()),
                Some(env!("CARGO_PKG_VERSION"))
            );
        }
    }
    #[test]
    fn discover_boards_and_classify_paths_respect_locked_board() {
        let tmp = TempDir::new("locked-board");
        let mut cfg = make_test_config(&tmp.0);
        let alpha = cfg.boards_dir.join("alpha");
        let beta = cfg.boards_dir.join("beta");
        write_board(&alpha, "Alpha", &["Todo", "Doing", "Done"]);
        write_board(&beta, "Beta", &["Todo", "Doing", "Done"]);
        write_card(&alpha, "tk_a1", "Alpha card", "Body", "column = \"Todo\"\nposition = 0\n");
        write_card(&beta, "tk_b1", "Beta card", "Body", "column = \"Todo\"\nposition = 0\n");

        // Also register both boards in boards.toml so listed-board filtering is covered.
        let list_toml = format!(
            "[[boards]]\nslug = \"alpha\"\ndir = \"{}\"\n\n[[boards]]\nslug = \"beta\"\ndir = \"{}\"\n",
            alpha.display(),
            beta.display()
        );
        fs::write(cfg.riftpipe_config_dir.join(LIST_FILE), list_toml).unwrap();

        cfg.initial_board = Some("beta".to_string());
        cfg.locked_board = Some("beta".to_string());
        let discovered = discover_boards(&cfg);
        assert_eq!(discovered.len(), 1);
        assert_eq!(discovered[0].slug, "beta");

        let store = BoardStore::load(cfg);
        assert_eq!(store.board_slugs(), vec!["beta".to_string()]);
        assert_eq!(store.locked_board(), Some("beta"));
        assert!(store.get_card("alpha", "tk_a1").is_none());
        assert!(store.get_card("beta", "tk_b1").is_some());

        // Unrelated sibling board directory events do not trigger a boards-list reload.
        let sibling_batch = store.classify_paths(std::slice::from_ref(&alpha));
        assert!(!sibling_batch.reload_boards_list);
        assert!(sibling_batch.board_paths.is_empty());

        // Locked board card changes still classify normally.
        let beta_batch = store.classify_paths(&[beta.join("tickets/tk_b1/card.md")]);
        assert_eq!(beta_batch.board_paths.get("beta").map(Vec::len), Some(1));
    }

    #[test]
    fn decision_artifact_answer_auto_returns_ticket_and_undo_restores_column() {
        let tmp = TempDir::new("decision-artifact-autoreturn");
        let cfg = make_test_config(&tmp.0);
        let alpha = cfg.boards_dir.join("alpha");
        write_board(&alpha, "Alpha", &["Todo", "Doing", "Needs Decision", "Done"]);
        write_card(
            &alpha,
            "tk_1",
            "Linked task",
            "Work in progress.",
            "column = \"Needs Decision\"\nposition = 0\n",
        );
        fs::create_dir_all(alpha.join("decisions/dc_1")).unwrap();
        fs::write(
            alpha.join("decisions/dc_1/meta.toml"),
            "id = \"dc_1\"\ntitle = \"First call\"\nkind = \"decision\"\ncreated_at = \"2026-12-20T01:00:00Z\"\nupdated_at = \"2026-12-20T01:00:00Z\"\nauthor = \"agent\"\nticket = \"tk_1\"\nreturn_column = \"Doing\"\n",
        )
        .unwrap();
        fs::write(
            alpha.join("decisions/dc_1/decision.md"),
            "Pick one?\n\n1. **(Recommended)** Yes\n2. No\n",
        )
        .unwrap();
        fs::create_dir_all(alpha.join("decisions/dc_2")).unwrap();
        fs::write(
            alpha.join("decisions/dc_2/meta.toml"),
            "id = \"dc_2\"\ntitle = \"Second call\"\nkind = \"decision\"\ncreated_at = \"2026-12-20T02:00:00Z\"\nupdated_at = \"2026-12-20T02:00:00Z\"\nauthor = \"agent\"\nticket = \"tk_1\"\nreturn_column = \"Doing\"\n",
        )
        .unwrap();
        fs::write(
            alpha.join("decisions/dc_2/decision.md"),
            "Pick two?\n\n1. Alpha\n2. Beta\n",
        )
        .unwrap();

        let mut store = BoardStore::load(cfg);
        let card0 = store.get_card("alpha", "tk_1").unwrap();
        assert_eq!(card0.open_decision_count, 2);
        assert!(card0.has_open_decision);

        // Answering first decision leaves ticket in Needs Decision because dc_2 is still open.
        let p1 = store
            .answer_decision_artifact_at(
                "alpha",
                "dc_1",
                &DecisionAnswerInput::Option {
                    number: 1,
                    label: "Yes".to_string(),
                },
                "2026-12-20T10:00:00.000Z",
            )
            .unwrap();
        assert!(p1.returned_ticket.is_none());
        let card1 = store.get_card("alpha", "tk_1").unwrap();
        assert_eq!(card1.card.column, "Needs Decision");
        assert_eq!(card1.open_decision_count, 1);

        // Answering second (last) decision auto-returns ticket from Needs Decision -> Doing.
        let p2 = store
            .answer_decision_artifact_at(
                "alpha",
                "dc_2",
                &DecisionAnswerInput::FreeText("Go with Beta".to_string()),
                "2026-12-20T10:01:00.000Z",
            )
            .unwrap();
        assert_eq!(
            p2.returned_ticket,
            Some(("tk_1".to_string(), "Needs Decision".to_string()))
        );
        let card2 = store.get_card("alpha", "tk_1").unwrap();
        assert_eq!(card2.card.column, "Doing");
        assert_eq!(card2.open_decision_count, 0);
        assert!(!card2.has_open_decision);

        // Undoing second decision removes the answer file and moves ticket back to Needs Decision.
        store
            .undo_decision_artifact_at(&p2, "2026-12-20T10:01:05.000Z")
            .unwrap();
        let card3 = store.get_card("alpha", "tk_1").unwrap();
        assert_eq!(card3.card.column, "Needs Decision");
        assert_eq!(card3.open_decision_count, 1);
        assert!(card3.has_open_decision);
        assert!(
            !alpha
                .join("decisions/dc_2/answers")
                .join(&p2.answer_filename)
                .exists()
        );
    }
}
