//! Pure TUI application state and keyboard handler, decoupled from TTY for headless testing.
//!
//! Structured so Phase 2 (Decisions 1-key answer/undo) and Phase 3 (mutations + `$EDITOR`)
//! plug directly into [`AppEffect`] without refactoring.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;
use riftboard_core::board_format::UNKNOWN_COLUMN;
use riftboard_core::decisions::{DecisionKind, DecisionOption};
use riftboard_core::views::{
    apply_view, card_needs_me, filter_cards, matches_search, sort_cards, GroupBy, SortBy,
    ViewConfig, ViewKind,
};

use crate::store::{BoardStore, DecisionAnswerInput, PostedDecision, PostedDecisionArtifact};

/// Undo window duration (seconds) after posting a decision answer.
pub const UNDO_TOAST_SECS: u64 = 10;
/// Top-level active screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Screen {
    List,
    Detail {
        board: String,
        card_id: String,
        scroll: u16,
        focused_subtask: Option<usize>,
    },
}

/// Modal overlay drawn above the active screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Overlay {
    None,
    Help,
    BoardPicker {
        selected: usize,
    },
    ColumnPicker {
        board: String,
        card_id: String,
        selected: usize,
    },
}

/// Input handling mode for inline prompts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InputMode {
    Normal,
    Search,
    DecisionAnswer {
        board: String,
        card_id: String,
        slug: Option<String>,
        buffer: String,
    },
    Comment {
        board: String,
        card_id: String,
        buffer: String,
    },
    EditTags {
        board: String,
        card_id: String,
        buffer: String,
    },
    NewCard {
        board: String,
        column: String,
        buffer: String,
    },
}

/// Pending `[y/N]` confirmation when `confirm_decision = true`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingDecisionConfirm {
    pub board: String,
    pub card_id: String,
    pub slug: Option<String>,
    pub decision_id: Option<String>,
    pub answer: DecisionAnswerInput,
}

impl PendingDecisionConfirm {
    pub fn target_id(&self) -> &str {
        self.decision_id.as_deref().unwrap_or(&self.card_id)
    }
}

/// Recently posted decision answer (either a legacy card comment or a `decisions/` artifact).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PostedUndo {
    Card(PostedDecision),
    Artifact(PostedDecisionArtifact),
}

impl PostedUndo {
    pub fn board(&self) -> &str {
        match self {
            Self::Card(p) => &p.board,
            Self::Artifact(p) => &p.board,
        }
    }

    pub fn target_id(&self) -> &str {
        match self {
            Self::Card(p) => &p.card_id,
            Self::Artifact(p) => &p.decision_id,
        }
    }

    pub fn summary(&self) -> &str {
        match self {
            Self::Card(p) => &p.summary,
            Self::Artifact(p) => &p.summary,
        }
    }

    pub fn into_effect(self) -> AppEffect {
        match self {
            Self::Card(p) => AppEffect::UndoDecision(p),
            Self::Artifact(p) => AppEffect::UndoDecisionArtifact(p),
        }
    }
}

/// Active 10-second undo toast after posting a decision answer.
#[derive(Debug, Clone)]
pub struct UndoDecisionToast {
    pub posted: PostedUndo,
    pub expires_at: Instant,
}
/// One visible row in the card list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ListRow {
    GroupHeader {
        key: String,
        count: usize,
        collapsed: bool,
    },
    Card {
        board: String,
        card_id: String,
        group_key: Option<String>,
    },
}

/// Side effect requested by [`App::handle_key`] for the runtime loop to perform.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppEffect {
    None,
    Quit,
    ForceRescan,
    MarkSeen {
        board: String,
        card_id: String,
    },
    AnswerDecision {
        board: String,
        card_id: String,
        slug: Option<String>,
        answer: DecisionAnswerInput,
    },
    UndoDecision(PostedDecision),
    AnswerDecisionArtifact {
        board: String,
        decision_id: String,
        answer: DecisionAnswerInput,
    },
    UndoDecisionArtifact(PostedDecisionArtifact),
    AddComment {
        board: String,
        card_id: String,
        text: String,
    },
    ToggleSubtask {
        board: String,
        card_id: String,
        subtask_index: usize,
    },
    MoveCard {
        board: String,
        card_id: String,
        column: String,
    },
    MoveCardStep {
        board: String,
        card_id: String,
        delta: isize,
    },
    ToggleDone {
        board: String,
        card_id: String,
    },
    SetTags {
        board: String,
        card_id: String,
        raw_tags: String,
    },
    CreateCard {
        board: String,
        column: String,
        title: String,
    },
    CopyCardLink {
        board: String,
        card_id: String,
    },
    OpenCardLink {
        board: String,
        card_id: String,
    },
    EditCard {
        board: String,
        card_id: String,
    },
    EditTuiConfig,
}

/// Map 0-based option index to uppercase display letter (`A`..=`Z`).
pub fn option_letter(idx: usize) -> Option<char> {
    if idx < 26 {
        Some((b'A' + idx as u8) as char)
    } else {
        None
    }
}

/// Kind filter tab in standalone `--decisions` mode (`Tab` cycles All -> Decisions -> Questions).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DecisionKindFilter {
    #[default]
    All,
    Decision,
    Question,
}

impl DecisionKindFilter {
    pub fn next(self) -> Self {
        match self {
            Self::All => Self::Decision,
            Self::Decision => Self::Question,
            Self::Question => Self::All,
        }
    }

    pub fn prev(self) -> Self {
        match self {
            Self::All => Self::Question,
            Self::Decision => Self::All,
            Self::Question => Self::Decision,
        }
    }

    pub fn matches(self, kind: DecisionKind) -> bool {
        match self {
            Self::All => true,
            Self::Decision => kind == DecisionKind::Decision,
            Self::Question => kind == DecisionKind::Question,
        }
    }
}

/// One open decision/question artifact (`decisions/<dc_id>/`) in standalone `--decisions` mode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecisionItem {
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

impl DecisionItem {
    /// Default highlighted option index: the recommended option if present, otherwise `0`
    /// (`A`, or `Something else…` when there are no structured options).
    pub fn default_highlight(&self) -> usize {
        if let Some(rec) = self.recommended {
            if let Some(idx) = self.options.iter().position(|o| o.number == rec) {
                return idx;
            }
        }
        0
    }
}

/// Cursor-aware single-line inline editor for the `[S] Something else…` custom answer.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CustomAnswerEditor {
    pub buffer: String,
    /// Byte offset into `buffer` (always on a UTF-8 char boundary).
    pub cursor: usize,
}

impl CustomAnswerEditor {
    pub fn new() -> Self {
        Self::default()
    }

    /// Return `cursor` clamped to a valid UTF-8 char boundary in `buffer`.
    pub fn safe_cursor(&self) -> usize {
        let mut idx = self.cursor.min(self.buffer.len());
        while idx > 0 && !self.buffer.is_char_boundary(idx) {
            idx -= 1;
        }
        idx
    }

    /// Split `buffer` cleanly at `safe_cursor()` without ever panicking on UTF-8 boundaries.
    pub fn split_at_cursor(&self) -> (&str, &str) {
        let idx = self.safe_cursor();
        self.buffer.split_at(idx)
    }

    pub fn insert_char(&mut self, ch: char) {
        let idx = self.safe_cursor();
        self.buffer.insert(idx, ch);
        self.cursor = idx + ch.len_utf8();
    }

    pub fn move_left(&mut self) {
        let idx = self.safe_cursor();
        if idx == 0 {
            self.cursor = 0;
            return;
        }
        if let Some(ch) = self.buffer[..idx].chars().next_back() {
            self.cursor = idx - ch.len_utf8();
        }
    }

    pub fn move_right(&mut self) {
        let idx = self.safe_cursor();
        if idx >= self.buffer.len() {
            self.cursor = self.buffer.len();
            return;
        }
        if let Some(ch) = self.buffer[idx..].chars().next() {
            self.cursor = idx + ch.len_utf8();
        }
    }

    pub fn move_home(&mut self) {
        self.cursor = 0;
    }

    pub fn move_end(&mut self) {
        self.cursor = self.buffer.len();
    }

    pub fn backspace(&mut self) {
        let idx = self.safe_cursor();
        if idx == 0 {
            self.cursor = 0;
            return;
        }
        if let Some(ch) = self.buffer[..idx].chars().next_back() {
            let start = idx - ch.len_utf8();
            self.buffer.replace_range(start..idx, "");
            self.cursor = start;
        }
    }

    pub fn delete(&mut self) {
        let idx = self.safe_cursor();
        if idx >= self.buffer.len() {
            self.cursor = self.buffer.len();
            return;
        }
        if let Some(ch) = self.buffer[idx..].chars().next() {
            let end = idx + ch.len_utf8();
            self.buffer.replace_range(idx..end, "");
            self.cursor = idx;
        }
    }

    pub fn clear_before_cursor(&mut self) {
        let idx = self.safe_cursor();
        if idx == 0 {
            self.cursor = 0;
            return;
        }
        self.buffer.replace_range(0..idx, "");
        self.cursor = 0;
    }

    pub fn delete_prev_word(&mut self) {
        let idx = self.safe_cursor();
        if idx == 0 {
            self.cursor = 0;
            return;
        }
        let prefix = &self.buffer[..idx];
        let trimmed_end = prefix.trim_end().len();
        let word_start = prefix[..trimmed_end]
            .rfind(char::is_whitespace)
            .map(|i| i + prefix[i..].chars().next().map_or(1, char::len_utf8))
            .unwrap_or(0);
        self.buffer.replace_range(word_start..idx, "");
        self.cursor = word_start;
    }
}

/// Clickable and scrollable screen regions recorded by the standalone Decisions renderer
/// for exact mouse hit-testing.
#[derive(Debug, Clone, Default)]
pub struct DecisionsHitMap {
    /// Kind filter pills in header: `(rect, kind_filter)` for All / Decisions / Questions.
    pub kind_pills: Vec<(Rect, DecisionKindFilter)>,
    /// Board filter pills in header: `(rect, board_slug)` where `None` means "All".
    pub board_pills: Vec<(Rect, Option<String>)>,
    /// Queue pane bounding rect (for mouse wheel scrolling).
    pub queue_area: Rect,
    /// Visible queue items: `(rect, item_index)`.
    pub queue_items: Vec<(Rect, usize)>,
    /// Detail pane bounding rect (for mouse wheel scrolling).
    pub detail_area: Rect,
    /// `[v] Card context` toggle button rect.
    pub context_toggle: Option<Rect>,
    /// Option card rects: `(rect, option_index)` where `option_index == options.len()` is `Something else…`.
    pub option_cards: Vec<(Rect, usize)>,
    /// Clickable undo toast bar rect.
    pub undo_toast: Option<Rect>,
    /// Card context modal rect (clicking outside closes it; wheel inside scrolls it).
    pub context_modal: Option<Rect>,
    /// Compact narrow-mode queue toggle bar (clicking toggles expanded queue list).
    pub queue_toggle_bar: Option<Rect>,
    /// Viewport height of the question stage from the last render (0 before first render).
    pub detail_viewport_h: u16,
    /// Maximum vertical scroll offset of the question stage from the last render.
    pub detail_max_scroll: u16,
    /// Effective vertical scroll offset rendered on screen.
    pub detail_effective_scroll: u16,
}

/// Dedicated state for `riftboard-tui --decisions` standalone full-screen mode.
#[derive(Debug, Clone)]
pub struct DecisionsState {
    pub items: Vec<DecisionItem>,
    pub kind_filter: DecisionKindFilter,
    /// `(all, decisions, questions)` counts for the active `board_filter`.
    pub kind_counts: (usize, usize, usize),
    pub board_counts: Vec<(String, usize)>,
    pub total_open_all_boards: usize,
    pub board_filter: Option<String>,
    pub selected_index: usize,
    /// Highlighted option card index: `0..item.options.len()` for `[A]..`, `item.options.len()` for `[S] Something else…`.
    pub highlighted_option: usize,
    pub custom_editor: Option<CustomAnswerEditor>,
    pub detail_scroll: u16,
    pub context_open: bool,
    pub context_scroll: u16,
    pub answered_session: usize,
    /// Whether the stacked queue list is expanded in narrow/split panes (`< WIDE_BREAKPOINT`).
    pub queue_expanded: bool,
    /// When true, the renderer auto-scrolls the question stage to keep `highlighted_option` visible.
    pub scroll_to_highlight: Cell<bool>,
    /// Last effective vertical scroll offset rendered on screen.
    pub rendered_scroll: Cell<u16>,
    pub hit_map: RefCell<DecisionsHitMap>,
}

impl DecisionsState {
    pub fn new(initial_board: Option<String>) -> Self {
        Self {
            items: Vec::new(),
            kind_filter: DecisionKindFilter::All,
            kind_counts: (0, 0, 0),
            board_counts: Vec::new(),
            total_open_all_boards: 0,
            board_filter: initial_board,
            selected_index: 0,
            highlighted_option: 0,
            custom_editor: None,
            detail_scroll: 0,
            context_open: false,
            context_scroll: 0,
            answered_session: 0,
            queue_expanded: false,
            scroll_to_highlight: Cell::new(false),
            rendered_scroll: Cell::new(0),
            hit_map: RefCell::new(DecisionsHitMap::default()),
        }
    }

    /// Scroll the detail question stage by `delta` lines (positive = down, negative = up),
    /// clamping to the last rendered `detail_max_scroll` when known.
    pub fn scroll_detail_by(&mut self, delta: i32) {
        let hit = self.hit_map.borrow();
        let base = if self.scroll_to_highlight.get() {
            self.rendered_scroll.get()
        } else if hit.detail_viewport_h > 0 {
            self.detail_scroll.min(hit.detail_max_scroll)
        } else {
            self.detail_scroll
        };
        let next = if delta >= 0 {
            let raw = base.saturating_add(delta as u16);
            if hit.detail_viewport_h > 0 {
                raw.min(hit.detail_max_scroll)
            } else {
                raw
            }
        } else {
            base.saturating_sub(delta.unsigned_abs() as u16)
        };
        drop(hit);
        self.detail_scroll = next;
        self.rendered_scroll.set(next);
        self.scroll_to_highlight.set(false);
    }

    /// Jump the detail question stage to the top.
    pub fn scroll_detail_to_top(&mut self) {
        self.detail_scroll = 0;
        self.rendered_scroll.set(0);
        self.scroll_to_highlight.set(false);
    }

    /// Jump the detail question stage to the bottom.
    pub fn scroll_detail_to_bottom(&mut self) {
        let hit = self.hit_map.borrow();
        let target = if hit.detail_viewport_h > 0 {
            hit.detail_max_scroll
        } else {
            u16::MAX
        };
        drop(hit);
        self.detail_scroll = target;
        self.rendered_scroll.set(target);
        self.scroll_to_highlight.set(false);
    }

    /// Half-page scroll step for `Ctrl+u` / `Ctrl+d`.
    pub fn detail_half_page(&self) -> u16 {
        let vh = self.hit_map.borrow().detail_viewport_h;
        if vh > 0 {
            (vh / 2).max(3)
        } else {
            5
        }
    }

    /// Full-page scroll step for `PgUp` / `PgDn`.
    pub fn detail_full_page(&self) -> u16 {
        let vh = self.hit_map.borrow().detail_viewport_h;
        if vh > 0 {
            vh.saturating_sub(2).max(5)
        } else {
            10
        }
    }

    pub fn selected_item(&self) -> Option<&DecisionItem> {
        self.items.get(self.selected_index)
    }

    /// Select a question by index, resetting per-question highlight/scroll/editor state.
    pub fn select_question(&mut self, idx: usize) {
        if self.items.is_empty() {
            self.selected_index = 0;
            self.highlighted_option = 0;
            self.custom_editor = None;
            self.detail_scroll = 0;
            self.rendered_scroll.set(0);
            self.scroll_to_highlight.set(false);
            self.context_open = false;
            self.context_scroll = 0;
            return;
        }
        let target = idx.min(self.items.len() - 1);
        self.selected_index = target;
        self.highlighted_option = self.items[target].default_highlight();
        self.custom_editor = None;
        self.detail_scroll = 0;
        self.rendered_scroll.set(0);
        self.scroll_to_highlight.set(false);
        self.context_open = false;
        self.context_scroll = 0;
    }

    /// Rebuild the flattened per-question queue from `store`, preserving selection when possible.
    pub fn rebuild(&mut self, store: &BoardStore) {
        let prev_identity = self.selected_item().map(|item| {
            (
                item.board.clone(),
                item.id.clone(),
            )
        });

        if let Some(locked) = store.locked_board() {
            self.board_filter = Some(locked.to_string());
        }

        let mut all_items: Vec<DecisionItem> = Vec::new();
        let mut counts_by_board: BTreeMap<String, usize> = BTreeMap::new();

        for (slug, board) in &store.boards {
            let mut board_open: Vec<_> = board.decisions.values().filter(|d| d.is_open()).collect();
            board_open.sort_by(|a, b| {
                a.meta
                    .created_at
                    .cmp(&b.meta.created_at)
                    .then_with(|| a.meta.id.cmp(&b.meta.id))
            });
            let open_count = board_open.len();
            for dec in board_open {
                all_items.push(DecisionItem {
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
            if open_count > 0 || self.board_filter.as_deref() == Some(slug.as_str()) {
                counts_by_board.insert(slug.clone(), open_count);
            }
        }

        // If user filtered to a board slug not currently in store.boards, still show its pill as (0).
        if let Some(ref filter) = self.board_filter {
            counts_by_board.entry(filter.clone()).or_insert(0);
        }

        self.total_open_all_boards = all_items.len();
        self.board_counts = counts_by_board.into_iter().collect();

        let board_items: Vec<DecisionItem> = match self.board_filter.as_deref() {
            Some(wanted) => all_items
                .into_iter()
                .filter(|item| item.board == wanted)
                .collect(),
            None => all_items,
        };

        let dec_count = board_items
            .iter()
            .filter(|i| i.kind == DecisionKind::Decision)
            .count();
        let q_count = board_items
            .iter()
            .filter(|i| i.kind == DecisionKind::Question)
            .count();
        self.kind_counts = (board_items.len(), dec_count, q_count);

        self.items = board_items
            .into_iter()
            .filter(|item| self.kind_filter.matches(item.kind))
            .collect();

        if let Some((prev_board, prev_id)) = prev_identity {
            if let Some(idx) = self
                .items
                .iter()
                .position(|item| item.board == prev_board && item.id == prev_id)
            {
                self.selected_index = idx;
                let max_opt = self.items[idx].options.len();
                if self.highlighted_option > max_opt {
                    self.highlighted_option = max_opt;
                }
                return;
            }
        }

        if self.items.is_empty() {
            self.selected_index = 0;
            self.highlighted_option = 0;
            self.custom_editor = None;
            self.detail_scroll = 0;
            self.rendered_scroll.set(0);
            self.scroll_to_highlight.set(false);
            self.context_open = false;
            self.context_scroll = 0;
        } else {
            let clamped = self.selected_index.min(self.items.len() - 1);
            self.select_question(clamped);
        }
    }
}

/// Pure TUI state.
#[derive(Debug, Clone)]
pub struct App {
    pub screen: Screen,
    pub overlay: Overlay,
    pub input_mode: InputMode,
    pub active_view: usize,
    pub active_board: Option<String>,
    pub active_column: usize,
    pub search_query: String,
    pub needs_me_only: bool,
    pub needs_me_count: usize,
    pub selected_row: usize,
    pub collapsed_groups: BTreeSet<(usize, String)>,
    pub rows: Vec<ListRow>,
    pub view_counts: Vec<Option<usize>>,
    pub status_message: Option<String>,
    pub pending_confirm: Option<PendingDecisionConfirm>,
    pub undo_state: Option<UndoDecisionToast>,
    pub decisions_mode: Option<DecisionsState>,
}
impl App {
    /// Construct initial app state from a loaded [`BoardStore`].
    pub fn new(store: &BoardStore) -> Self {
        let active_view = store
            .config
            .initial_view
            .as_deref()
            .and_then(|id| store.tui_config.views.iter().position(|v| v.id == id))
            .unwrap_or_else(|| {
                if store.locked_board().is_some() {
                    store
                        .tui_config
                        .views
                        .iter()
                        .position(|v| v.kind == ViewKind::Board)
                        .unwrap_or_else(|| store.tui_config.default_view_index())
                } else {
                    store.tui_config.default_view_index()
                }
            });

        let active_board = if let Some(locked) = store.locked_board() {
            Some(locked.to_string())
        } else {
            store
                .config
                .initial_board
                .as_deref()
                .filter(|slug| store.boards.contains_key(*slug))
                .map(str::to_string)
                .or_else(|| store.boards.keys().next().cloned())
        };

        let mut app = Self {
            screen: Screen::List,
            overlay: Overlay::None,
            input_mode: InputMode::Normal,
            active_view,
            active_board,
            active_column: 0,
            search_query: String::new(),
            needs_me_only: false,
            needs_me_count: 0,
            selected_row: 0,
            collapsed_groups: BTreeSet::new(),
            rows: Vec::new(),
            view_counts: Vec::new(),
            status_message: store.last_warning.clone(),
            pending_confirm: None,
            undo_state: None,
            decisions_mode: None,
        };
        app.rebuild(store);
        app.select_first_card();
        app
    }
    /// Construct standalone full-screen Decisions inbox state (`riftboard-tui --decisions`).
    pub fn new_decisions(store: &BoardStore) -> Self {
        let initial_board = store
            .locked_board()
            .map(str::to_string)
            .or_else(|| store.config.initial_board.clone());
        let mut app = Self {
            screen: Screen::List,
            overlay: Overlay::None,
            input_mode: InputMode::Normal,
            active_view: 0,
            active_board: initial_board.clone(),
            active_column: 0,
            search_query: String::new(),
            needs_me_only: false,
            needs_me_count: 0,
            selected_row: 0,
            collapsed_groups: BTreeSet::new(),
            rows: Vec::new(),
            view_counts: Vec::new(),
            status_message: store.last_warning.clone(),
            pending_confirm: None,
            undo_state: None,
            decisions_mode: Some(DecisionsState::new(initial_board)),
        };
        app.rebuild(store);
        app
    }

    /// Whether the app is running in standalone `--decisions` mode.
    pub fn is_standalone_decisions(&self) -> bool {
        self.decisions_mode.is_some()
    }

    /// Currently active [`ViewConfig`], if any.
    pub fn current_view<'a>(&self, store: &'a BoardStore) -> Option<&'a ViewConfig> {
        store.tui_config.views.get(self.active_view)
    }

    /// Whether the active view is a Decisions view (`ViewKind::Decisions`).
    pub fn is_decisions_view(&self, store: &BoardStore) -> bool {
        self.current_view(store).map(|v| v.kind) == Some(ViewKind::Decisions)
    }

    /// Record a newly posted card-comment decision answer for the 10-second `u` undo toast.
    pub fn record_posted_decision(&mut self, posted: PostedDecision, now: Instant) {
        self.undo_state = Some(UndoDecisionToast {
            posted: PostedUndo::Card(posted),
            expires_at: now + Duration::from_secs(UNDO_TOAST_SECS),
        });
        if let Some(ref mut dec) = self.decisions_mode {
            dec.answered_session += 1;
            dec.custom_editor = None;
        }
        self.status_message = None;
        self.pending_confirm = None;
    }

    /// Record a newly posted `decisions/<dc_id>/` artifact answer for the 10-second `u` undo toast.
    pub fn record_posted_decision_artifact(
        &mut self,
        posted: PostedDecisionArtifact,
        now: Instant,
    ) {
        self.undo_state = Some(UndoDecisionToast {
            posted: PostedUndo::Artifact(posted),
            expires_at: now + Duration::from_secs(UNDO_TOAST_SECS),
        });
        if let Some(ref mut dec) = self.decisions_mode {
            dec.answered_session += 1;
            dec.custom_editor = None;
        }
        self.status_message = None;
        self.pending_confirm = None;
    }

    /// Update session counters after a decision answer is undone.
    pub fn record_undone_decision(&mut self) {
        if let Some(ref mut dec) = self.decisions_mode {
            dec.answered_session = dec.answered_session.saturating_sub(1);
        }
    }

    /// Clear the undo toast if its 10-second window has elapsed. Returns `true` if cleared.
    pub fn expire_undo(&mut self, now: Instant) -> bool {
        if let Some(ref undo) = self.undo_state {
            if now > undo.expires_at {
                self.undo_state = None;
                return true;
            }
        }
        false
    }
    /// Columns available for `active_board` (including `"Unknown"` if any card has a broken row).
    pub fn active_board_columns(&self, store: &BoardStore) -> Vec<String> {
        let Some(slug) = self.active_board.as_deref() else {
            return Vec::new();
        };
        let Some(board) = store.boards.get(slug) else {
            return Vec::new();
        };
        let mut cols = board.columns.clone();
        let has_unknown = board
            .cards
            .values()
            .any(|c| c.card.column == UNKNOWN_COLUMN);
        if has_unknown && !cols.iter().any(|c| c == UNKNOWN_COLUMN) {
            cols.push(UNKNOWN_COLUMN.to_string());
        }
        cols
    }

    /// Recompute visible rows and tab counts from `store`, preserving selection where possible.
    pub fn rebuild(&mut self, store: &BoardStore) {
        // Standalone `--decisions` mode uses its own flattened per-question queue.
        if let Some(ref mut dec) = self.decisions_mode {
            if let Some(ref confirm) = self.pending_confirm {
                let missing = if let Some(ref dec_id) = confirm.decision_id {
                    store
                        .boards
                        .get(&confirm.board)
                        .and_then(|b| b.decisions.get(dec_id))
                        .is_none()
                } else {
                    store.get_card(&confirm.board, &confirm.card_id).is_none()
                };
                if missing {
                    self.pending_confirm = None;
                }
            }
            dec.rebuild(store);
            return;
        }

        let prev_selected_card = self.selected_card().map(|(b, c)| (b.to_string(), c.to_string()));

        // Clamp active_view.
        if store.tui_config.views.is_empty() || self.active_view >= store.tui_config.views.len() {
            self.active_view = 0;
        }

        // Ensure active_board stays locked when single-board lock mode is active, otherwise valid.
        if let Some(locked) = store.locked_board() {
            if self.active_board.as_deref() != Some(locked) {
                self.active_board = Some(locked.to_string());
                self.active_column = 0;
            }
        } else if self
            .active_board
            .as_deref()
            .is_none_or(|slug| !store.boards.contains_key(slug))
        {
            self.active_board = store.boards.keys().next().cloned();
            self.active_column = 0;
        }

        // Clamp active_column.
        let cols = self.active_board_columns(store);
        if cols.is_empty() {
            self.active_column = 0;
        } else if self.active_column >= cols.len() {
            self.active_column = cols.len() - 1;
        }

        // If detail card disappeared, return to list; otherwise keep focused_subtask in bounds.
        if let Screen::Detail {
            ref board,
            ref card_id,
            ref mut focused_subtask,
            ..
        } = self.screen
        {
            match store.get_card(board, card_id) {
                None => {
                    self.screen = Screen::List;
                }
                Some(stored) => {
                    let total = stored.card.subtasks.total;
                    if total == 0 {
                        *focused_subtask = None;
                    } else {
                        *focused_subtask = Some(focused_subtask.unwrap_or(0).min(total - 1));
                    }
                }
            }
        }

        // If a pending decision confirmation targets a vanished card, clear it.
        if let Some(ref confirm) = self.pending_confirm {
            if store.get_card(&confirm.board, &confirm.card_id).is_none() {
                self.pending_confirm = None;
            }
        }
        let items = store.view_items();
        let col_order = store.column_order();

        // Ambient count of cards on the active board that need the owner's attention.
        self.needs_me_count = match self.active_board.as_deref() {
            Some(slug) => items
                .iter()
                .filter(|c| c.board == slug && card_needs_me(c))
                .count(),
            None => 0,
        };

        // Tab counts (Board view omits count to stay compact, matching docs/tui-design.md §5).
        self.view_counts = store
            .tui_config
            .views
            .iter()
            .map(|v| {
                if v.kind == ViewKind::Board {
                    None
                } else {
                    Some(filter_cards(&items, v, "").len())
                }
            })
            .collect();

        // Build visible rows for the active view.
        self.rows.clear();
        if let Some(view) = store.tui_config.views.get(self.active_view) {
            if view.kind == ViewKind::Board {
                if let Some(slug) = self.active_board.as_deref() {
                    if self.needs_me_only {
                        let mut matched: Vec<_> = items
                            .iter()
                            .filter(|c| {
                                c.board == slug
                                    && card_needs_me(c)
                                    && matches_search(c, &self.search_query)
                            })
                            .collect();
                        sort_cards(&mut matched, SortBy::Updated, true, &col_order);
                        for card in matched {
                            self.rows.push(ListRow::Card {
                                board: card.board.clone(),
                                card_id: card.id.clone(),
                                group_key: None,
                            });
                        }
                    } else {
                        let active_col = cols.get(self.active_column).cloned();
                        let mut scoped = view.clone();
                        scoped.boards = vec![slug.to_string()];
                        scoped.group_by = GroupBy::None;
                        if let Some(col) = active_col {
                            scoped.columns = vec![col];
                        }
                        let groups = apply_view(&items, &scoped, &self.search_query, &col_order);
                        for g in groups {
                            for card in g.cards {
                                self.rows.push(ListRow::Card {
                                    board: card.board.clone(),
                                    card_id: card.id.clone(),
                                    group_key: None,
                                });
                            }
                        }
                    }
                }
            } else {
                let groups = apply_view(&items, view, &self.search_query, &col_order);
                let show_headers = view.group_by != GroupBy::None
                    && !(store.locked_board().is_some() && view.group_by == GroupBy::Board);
                for g in groups {
                    let collapsed = show_headers
                        && self
                            .collapsed_groups
                            .contains(&(self.active_view, g.key.clone()));
                    if show_headers {
                        self.rows.push(ListRow::GroupHeader {
                            key: g.key.clone(),
                            count: g.cards.len(),
                            collapsed,
                        });
                    }
                    if !collapsed {
                        for card in g.cards {
                            self.rows.push(ListRow::Card {
                                board: card.board.clone(),
                                card_id: card.id.clone(),
                                group_key: show_headers.then(|| g.key.clone()),
                            });
                        }
                    }
                }
            }
        }

        // Restore selection onto previously selected card if still present.
        if let Some((prev_b, prev_id)) = prev_selected_card {
            if let Some(idx) = self.rows.iter().position(|r| {
                matches!(r, ListRow::Card { board, card_id, .. } if board == &prev_b && card_id == &prev_id)
            }) {
                self.selected_row = idx;
                return;
            }
        }

        if self.rows.is_empty() {
            self.selected_row = 0;
        } else if self.selected_row >= self.rows.len() {
            self.selected_row = self.rows.len() - 1;
        }
    }

    /// Return `(board_slug, card_id)` if the currently selected row is a card.
    pub fn selected_card(&self) -> Option<(&str, &str)> {
        match self.rows.get(self.selected_row) {
            Some(ListRow::Card { board, card_id, .. }) => Some((board.as_str(), card_id.as_str())),
            _ => None,
        }
    }

    /// Number of visible card rows (excluding group headers).
    pub fn visible_card_count(&self) -> usize {
        self.rows
            .iter()
            .filter(|r| matches!(r, ListRow::Card { .. }))
            .count()
    }

    fn select_first_card(&mut self) {
        if let Some(idx) = self
            .rows
            .iter()
            .position(|r| matches!(r, ListRow::Card { .. }))
        {
            self.selected_row = idx;
        } else {
            self.selected_row = 0;
        }
    }

    /// Select `(board, card_id)` in `self.rows` if visible. Returns `true` if found.
    pub fn select_card(&mut self, board_slug: &str, card_id: &str) -> bool {
        if let Some(idx) = self.rows.iter().position(|r| {
            matches!(r, ListRow::Card { board, card_id: id, .. } if board == board_slug && id == card_id)
        }) {
            self.selected_row = idx;
            true
        } else {
            false
        }
    }

    /// Handle one keyboard event and return any side effect for the caller to execute.
    pub fn handle_key(&mut self, key: KeyEvent, store: &BoardStore) -> AppEffect {
        self.handle_key_at(key, store, Instant::now())
    }

    /// Deterministic variant of [`Self::handle_key`] taking an explicit `Instant` for undo expiry tests.
    pub fn handle_key_at(&mut self, key: KeyEvent, store: &BoardStore, now: Instant) -> AppEffect {
        // Ctrl-C always quits immediately.
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
            return AppEffect::Quit;
        }

        // Standalone `--decisions` mode owns its own keymap and overlays.
        if self.decisions_mode.is_some() {
            return self.handle_standalone_decisions_key(key, store, now);
        }

        // Overlays capture keys first.
        match self.overlay.clone() {
            Overlay::Help => {
                match key.code {
                    KeyCode::Esc | KeyCode::Char('?') | KeyCode::Enter | KeyCode::Char('q') => {
                        self.overlay = Overlay::None;
                    }
                    _ => {}
                }
                return AppEffect::None;
            }
            Overlay::BoardPicker { selected } => {
                return self.handle_board_picker_key(key, selected, store);
            }
            Overlay::ColumnPicker {
                board,
                card_id,
                selected,
            } => {
                return self.handle_column_picker_key(key, board, card_id, selected, store);
            }
            Overlay::None => {}
        }

        // Inline input prompts capture keys before screen-level navigation (so `c`/`t` work in Detail too).
        match self.input_mode {
            InputMode::Search => return self.handle_search_key(key, store),
            InputMode::DecisionAnswer { .. } => return self.handle_decision_answer_key(key),
            InputMode::Comment { .. } => return self.handle_comment_key(key),
            InputMode::EditTags { .. } => return self.handle_edit_tags_key(key),
            InputMode::NewCard { .. } => return self.handle_new_card_key(key),
            InputMode::Normal => {}
        }

        // Explicit `[y/N]` confirmation gate when `confirm_decision = true`.
        if self.pending_confirm.is_some() {
            return self.handle_decision_confirm_key(key);
        }

        // Detail screen keys.
        if matches!(self.screen, Screen::Detail { .. }) {
            return self.handle_detail_key(key, store);
        }

        // Normal list screen keys.
        self.handle_list_key(key, store, now)
    }
    fn handle_board_picker_key(
        &mut self,
        key: KeyEvent,
        selected: usize,
        store: &BoardStore,
    ) -> AppEffect {
        let slugs = store.board_slugs();
        if slugs.is_empty() {
            self.overlay = Overlay::None;
            return AppEffect::None;
        }
        match key.code {
            KeyCode::Esc | KeyCode::Char('b') => {
                self.overlay = Overlay::None;
            }
            KeyCode::Char('q') => return AppEffect::Quit,
            KeyCode::Char('j') | KeyCode::Down => {
                let next = (selected + 1).min(slugs.len() - 1);
                self.overlay = Overlay::BoardPicker { selected: next };
            }
            KeyCode::Char('k') | KeyCode::Up => {
                let next = selected.saturating_sub(1);
                self.overlay = Overlay::BoardPicker { selected: next };
            }
            KeyCode::Enter => {
                if let Some(slug) = slugs.get(selected) {
                    self.active_board = Some(slug.clone());
                    self.active_column = 0;
                    // Switch to a Board view if available and not already on one.
                    if self.current_view(store).map(|v| v.kind) != Some(ViewKind::Board) {
                        if let Some(idx) = store
                            .tui_config
                            .views
                            .iter()
                            .position(|v| v.kind == ViewKind::Board)
                        {
                            self.active_view = idx;
                        }
                    }
                    self.overlay = Overlay::None;
                    self.rebuild(store);
                    self.select_first_card();
                } else {
                    self.overlay = Overlay::None;
                }
            }
            _ => {}
        }
        AppEffect::None
    }

    fn handle_column_picker_key(
        &mut self,
        key: KeyEvent,
        board: String,
        card_id: String,
        selected: usize,
        store: &BoardStore,
    ) -> AppEffect {
        let cols: Vec<String> = store
            .boards
            .get(&board)
            .map(|b| b.columns.clone())
            .unwrap_or_default();
        if cols.is_empty() {
            self.overlay = Overlay::None;
            return AppEffect::None;
        }
        match key.code {
            KeyCode::Esc | KeyCode::Char('m') => {
                self.overlay = Overlay::None;
            }
            KeyCode::Char('q') => return AppEffect::Quit,
            KeyCode::Char('j') | KeyCode::Down => {
                let next = (selected + 1).min(cols.len() - 1);
                self.overlay = Overlay::ColumnPicker {
                    board,
                    card_id,
                    selected: next,
                };
            }
            KeyCode::Char('k') | KeyCode::Up => {
                let next = selected.saturating_sub(1);
                self.overlay = Overlay::ColumnPicker {
                    board,
                    card_id,
                    selected: next,
                };
            }
            KeyCode::Enter => {
                self.overlay = Overlay::None;
                if let Some(column) = cols.get(selected).cloned() {
                    return AppEffect::MoveCard {
                        board,
                        card_id,
                        column,
                    };
                }
            }
            KeyCode::Char(c @ '1'..='9') => {
                let idx = (c as usize) - ('1' as usize);
                if let Some(column) = cols.get(idx).cloned() {
                    self.overlay = Overlay::None;
                    return AppEffect::MoveCard {
                        board,
                        card_id,
                        column,
                    };
                }
            }
            _ => {}
        }
        AppEffect::None
    }

    /// Handle card-scoped quick actions shared between List and Detail screens.
    /// Returns `Some(effect)` if the key was consumed, `None` otherwise.
    fn handle_card_action_key(
        &mut self,
        key: KeyEvent,
        board: String,
        card_id: String,
        store: &BoardStore,
    ) -> Option<AppEffect> {
        match key.code {
            KeyCode::Char('c') => {
                self.status_message = None;
                self.input_mode = InputMode::Comment {
                    board,
                    card_id,
                    buffer: String::new(),
                };
                Some(AppEffect::None)
            }
            KeyCode::Char('[') => Some(AppEffect::MoveCardStep {
                board,
                card_id,
                delta: -1,
            }),
            KeyCode::Char(']') => Some(AppEffect::MoveCardStep {
                board,
                card_id,
                delta: 1,
            }),
            KeyCode::Char('m') => {
                if let Some(b) = store.boards.get(&board) {
                    if !b.columns.is_empty() {
                        let current = store
                            .get_card(&board, &card_id)
                            .and_then(|s| b.columns.iter().position(|c| c == &s.card.column))
                            .unwrap_or(0);
                        self.overlay = Overlay::ColumnPicker {
                            board,
                            card_id,
                            selected: current,
                        };
                    }
                }
                Some(AppEffect::None)
            }
            KeyCode::Char('x') => Some(AppEffect::ToggleDone { board, card_id }),
            KeyCode::Char('t') => {
                let prefill = store
                    .get_card(&board, &card_id)
                    .map(|s| s.card.tags.join(" "))
                    .unwrap_or_default();
                self.status_message = None;
                self.input_mode = InputMode::EditTags {
                    board,
                    card_id,
                    buffer: prefill,
                };
                Some(AppEffect::None)
            }
            KeyCode::Char('o') => Some(AppEffect::CopyCardLink { board, card_id }),
            KeyCode::Char('O') => Some(AppEffect::OpenCardLink { board, card_id }),
            KeyCode::Char('e') => Some(AppEffect::EditCard { board, card_id }),
            _ => None,
        }
    }

    fn handle_detail_key(&mut self, key: KeyEvent, store: &BoardStore) -> AppEffect {
        let (board, card_id) = match &self.screen {
            Screen::Detail { board, card_id, .. } => (board.clone(), card_id.clone()),
            Screen::List => return AppEffect::None,
        };

        // Shared card quick actions (`c`, `[`, `]`, `m`, `x`, `t`, `o`, `O`, `e`).
        if let Some(effect) = self.handle_card_action_key(key, board.clone(), card_id.clone(), store)
        {
            return effect;
        }

        let subtask_total = store
            .get_card(&board, &card_id)
            .map(|s| s.card.subtasks.total)
            .unwrap_or(0);

        let Screen::Detail {
            ref mut scroll,
            ref mut focused_subtask,
            ..
        } = self.screen
        else {
            return AppEffect::None;
        };
        match key.code {
            KeyCode::Esc | KeyCode::Backspace => {
                self.screen = Screen::List;
            }
            KeyCode::Char('q') => return AppEffect::Quit,
            KeyCode::Char('?') => {
                self.overlay = Overlay::Help;
            }
            KeyCode::Char('r') => {
                self.status_message = Some("Reloading…".to_string());
                return AppEffect::ForceRescan;
            }
            KeyCode::Tab => {
                if subtask_total > 0 {
                    let next = match *focused_subtask {
                        Some(idx) => (idx + 1) % subtask_total,
                        None => 0,
                    };
                    *focused_subtask = Some(next);
                }
            }
            KeyCode::BackTab => {
                if subtask_total > 0 {
                    let next = match *focused_subtask {
                        Some(idx) => (idx + subtask_total - 1) % subtask_total,
                        None => subtask_total - 1,
                    };
                    *focused_subtask = Some(next);
                }
            }
            KeyCode::Char(' ') => {
                if subtask_total == 0 {
                    self.status_message = Some("No subtasks on this card".to_string());
                } else {
                    let idx = focused_subtask.unwrap_or(0).min(subtask_total - 1);
                    *focused_subtask = Some(idx);
                    return AppEffect::ToggleSubtask {
                        board,
                        card_id,
                        subtask_index: idx,
                    };
                }
            }
            KeyCode::Char('j') | KeyCode::Down => {
                *scroll = scroll.saturating_add(1);
            }
            KeyCode::Char('k') | KeyCode::Up => {
                *scroll = scroll.saturating_sub(1);
            }
            KeyCode::PageDown => {
                *scroll = scroll.saturating_add(10);
            }
            KeyCode::PageUp => {
                *scroll = scroll.saturating_sub(10);
            }
            KeyCode::Char('d') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                *scroll = scroll.saturating_add(10);
            }
            KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                *scroll = scroll.saturating_sub(10);
            }
            KeyCode::Char('g') | KeyCode::Home => {
                *scroll = 0;
            }
            KeyCode::Char('G') | KeyCode::End => {
                *scroll = u16::MAX;
            }
            _ => {}
        }
        AppEffect::None
    }

    fn handle_comment_key(&mut self, key: KeyEvent) -> AppEffect {
        match key.code {
            KeyCode::Esc => {
                self.input_mode = InputMode::Normal;
                self.status_message = Some("Cancelled".to_string());
            }
            KeyCode::Enter => {
                let InputMode::Comment {
                    board,
                    card_id,
                    buffer,
                } = std::mem::replace(&mut self.input_mode, InputMode::Normal)
                else {
                    return AppEffect::None;
                };
                let trimmed = buffer.trim().to_string();
                if trimmed.is_empty() {
                    self.status_message = Some("Empty comment cancelled".to_string());
                    return AppEffect::None;
                }
                return AppEffect::AddComment {
                    board,
                    card_id,
                    text: trimmed,
                };
            }
            KeyCode::Backspace => {
                if let InputMode::Comment { ref mut buffer, .. } = self.input_mode {
                    buffer.pop();
                }
            }
            KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                if let InputMode::Comment { ref mut buffer, .. } = self.input_mode {
                    buffer.push(c);
                }
            }
            _ => {}
        }
        AppEffect::None
    }

    fn handle_edit_tags_key(&mut self, key: KeyEvent) -> AppEffect {
        match key.code {
            KeyCode::Esc => {
                self.input_mode = InputMode::Normal;
                self.status_message = Some("Cancelled".to_string());
            }
            KeyCode::Enter => {
                let InputMode::EditTags {
                    board,
                    card_id,
                    buffer,
                } = std::mem::replace(&mut self.input_mode, InputMode::Normal)
                else {
                    return AppEffect::None;
                };
                return AppEffect::SetTags {
                    board,
                    card_id,
                    raw_tags: buffer,
                };
            }
            KeyCode::Backspace => {
                if let InputMode::EditTags { ref mut buffer, .. } = self.input_mode {
                    buffer.pop();
                }
            }
            KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                if let InputMode::EditTags { ref mut buffer, .. } = self.input_mode {
                    buffer.push(c);
                }
            }
            _ => {}
        }
        AppEffect::None
    }

    fn handle_new_card_key(&mut self, key: KeyEvent) -> AppEffect {
        match key.code {
            KeyCode::Esc => {
                self.input_mode = InputMode::Normal;
                self.status_message = Some("Cancelled".to_string());
            }
            KeyCode::Enter => {
                let InputMode::NewCard {
                    board,
                    column,
                    buffer,
                } = std::mem::replace(&mut self.input_mode, InputMode::Normal)
                else {
                    return AppEffect::None;
                };
                let trimmed = buffer.trim().to_string();
                if trimmed.is_empty() {
                    self.status_message = Some("Empty title cancelled".to_string());
                    return AppEffect::None;
                }
                return AppEffect::CreateCard {
                    board,
                    column,
                    title: trimmed,
                };
            }
            KeyCode::Backspace => {
                if let InputMode::NewCard { ref mut buffer, .. } = self.input_mode {
                    buffer.pop();
                }
            }
            KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                if let InputMode::NewCard { ref mut buffer, .. } = self.input_mode {
                    buffer.push(c);
                }
            }
            _ => {}
        }
        AppEffect::None
    }

    fn handle_search_key(&mut self, key: KeyEvent, store: &BoardStore) -> AppEffect {
        match key.code {
            KeyCode::Esc => {
                self.search_query.clear();
                self.input_mode = InputMode::Normal;
                self.rebuild(store);
                self.select_first_card();
            }
            KeyCode::Enter => {
                self.input_mode = InputMode::Normal;
            }
            KeyCode::Backspace => {
                self.search_query.pop();
                self.rebuild(store);
                self.select_first_card();
            }
            KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.search_query.push(c);
                self.rebuild(store);
                self.select_first_card();
            }
            _ => {}
        }
        AppEffect::None
    }

    fn handle_decision_answer_key(&mut self, key: KeyEvent) -> AppEffect {
        match key.code {
            KeyCode::Esc => {
                self.input_mode = InputMode::Normal;
                self.status_message = Some("Cancelled".to_string());
            }
            KeyCode::Enter => {
                let InputMode::DecisionAnswer {
                    board,
                    card_id,
                    slug,
                    buffer,
                } = std::mem::replace(&mut self.input_mode, InputMode::Normal)
                else {
                    return AppEffect::None;
                };
                let trimmed = buffer.trim().to_string();
                if trimmed.is_empty() {
                    self.status_message = Some("Empty answer cancelled".to_string());
                    return AppEffect::None;
                }
                return AppEffect::AnswerDecision {
                    board,
                    card_id,
                    slug,
                    answer: DecisionAnswerInput::FreeText(trimmed),
                };
            }
            KeyCode::Backspace => {
                if let InputMode::DecisionAnswer { ref mut buffer, .. } = self.input_mode {
                    buffer.pop();
                }
            }
            KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                if let InputMode::DecisionAnswer { ref mut buffer, .. } = self.input_mode {
                    buffer.push(c);
                }
            }
            _ => {}
        }
        AppEffect::None
    }

    fn handle_decision_confirm_key(&mut self, key: KeyEvent) -> AppEffect {
        match key.code {
            KeyCode::Char('y') | KeyCode::Char('Y') | KeyCode::Enter => {
                if let Some(confirm) = self.pending_confirm.take() {
                    if let Some(decision_id) = confirm.decision_id {
                        return AppEffect::AnswerDecisionArtifact {
                            board: confirm.board,
                            decision_id,
                            answer: confirm.answer,
                        };
                    }
                    return AppEffect::AnswerDecision {
                        board: confirm.board,
                        card_id: confirm.card_id,
                        slug: confirm.slug,
                        answer: confirm.answer,
                    };
                }
            }
            KeyCode::Char('n') | KeyCode::Char('N') | KeyCode::Esc => {
                self.pending_confirm = None;
                self.status_message = Some("Cancelled".to_string());
            }
            _ => {}
        }
        AppEffect::None
    }

    fn submit_decision_option(
        &mut self,
        board: String,
        card_id: String,
        slug: Option<String>,
        number: usize,
        label: String,
        confirm_decision: bool,
    ) -> AppEffect {
        let answer = DecisionAnswerInput::Option { number, label };
        self.submit_decision_answer_with_confirm(board, card_id, slug, answer, confirm_decision)
    }

    fn submit_decision_answer_with_confirm(
        &mut self,
        board: String,
        card_id: String,
        slug: Option<String>,
        answer: DecisionAnswerInput,
        confirm_decision: bool,
    ) -> AppEffect {
        if confirm_decision {
            self.pending_confirm = Some(PendingDecisionConfirm {
                board,
                card_id,
                slug,
                decision_id: None,
                answer,
            });
            self.status_message = None;
            AppEffect::None
        } else {
            AppEffect::AnswerDecision {
                board,
                card_id,
                slug,
                answer,
            }
        }
    }

    fn submit_decision_artifact_answer(
        &mut self,
        store: &BoardStore,
        board: String,
        decision_id: String,
        answer: DecisionAnswerInput,
    ) -> AppEffect {
        if store.tui_config.confirm_decision {
            self.pending_confirm = Some(PendingDecisionConfirm {
                board,
                card_id: String::new(),
                slug: None,
                decision_id: Some(decision_id),
                answer,
            });
            self.status_message = None;
            AppEffect::None
        } else {
            AppEffect::AnswerDecisionArtifact {
                board,
                decision_id,
                answer,
            }
        }
    }

    fn handle_list_key(&mut self, key: KeyEvent, store: &BoardStore, now: Instant) -> AppEffect {
        let num_views = store.tui_config.views.len();
        let view_kind = self.current_view(store).map(|v| v.kind);
        let is_board_view = view_kind == Some(ViewKind::Board);
        let is_decisions_view = view_kind == Some(ViewKind::Decisions);

        match key.code {
            KeyCode::Char('q') => return AppEffect::Quit,
            KeyCode::Char('?') => {
                self.overlay = Overlay::Help;
            }
            KeyCode::Char('r') => {
                self.status_message = Some("Reloading…".to_string());
                return AppEffect::ForceRescan;
            }
            KeyCode::Char('/') => {
                self.input_mode = InputMode::Search;
            }
            KeyCode::Char('f') if is_board_view => {
                self.needs_me_only = !self.needs_me_only;
                self.rebuild(store);
                self.select_first_card();
            }
            KeyCode::Esc => {
                if !self.search_query.is_empty() {
                    self.search_query.clear();
                    self.rebuild(store);
                    self.select_first_card();
                } else if is_board_view && self.needs_me_only {
                    self.needs_me_only = false;
                    self.rebuild(store);
                    self.select_first_card();
                } else {
                    self.status_message = None;
                }
            }
            KeyCode::Tab => {
                if num_views > 1 {
                    self.pending_confirm = None;
                    self.active_view = (self.active_view + 1) % num_views;
                    self.rebuild(store);
                    self.select_first_card();
                }
            }
            KeyCode::BackTab => {
                if num_views > 1 {
                    self.pending_confirm = None;
                    self.active_view = (self.active_view + num_views - 1) % num_views;
                    self.rebuild(store);
                    self.select_first_card();
                }
            }
            KeyCode::Char('y') if is_decisions_view => {
                if let Some((board, card_id)) = self
                    .selected_card()
                    .map(|(b, c)| (b.to_string(), c.to_string()))
                {
                    if let Some(stored) = store.get_card(&board, &card_id) {
                        if let Some(dec) = stored.open_decisions.first() {
                            if let Some(rec_num) = dec.recommended {
                                if let Some(opt) = dec.options.iter().find(|o| o.number == rec_num)
                                {
                                    return self.submit_decision_option(
                                        board,
                                        card_id,
                                        dec.slug.clone(),
                                        opt.number,
                                        opt.text.clone(),
                                        store.tui_config.confirm_decision,
                                    );
                                }
                            } else {
                                self.status_message =
                                    Some("No recommended option — press 1-9 or a".to_string());
                            }
                        } else {
                            self.status_message =
                                Some("No structured options — press a to answer".to_string());
                        }
                    }
                }
            }
            KeyCode::Char('a') if is_decisions_view => {
                if let Some((board, card_id)) = self
                    .selected_card()
                    .map(|(b, c)| (b.to_string(), c.to_string()))
                {
                    let slug = store
                        .get_card(&board, &card_id)
                        .and_then(|s| s.open_decisions.first())
                        .and_then(|d| d.slug.clone());
                    self.pending_confirm = None;
                    self.status_message = None;
                    self.input_mode = InputMode::DecisionAnswer {
                        board,
                        card_id,
                        slug,
                        buffer: String::new(),
                    };
                }
            }
            KeyCode::Char('u') if is_decisions_view => {
                if let Some(ref undo) = self.undo_state {
                    if now <= undo.expires_at {
                        let undo = self.undo_state.take().unwrap();
                        return undo.posted.into_effect();
                    } else {
                        self.undo_state = None;
                        self.status_message = Some("Undo window expired".to_string());
                    }
                }
            }
            KeyCode::Char(c @ '1'..='9') => {
                if is_decisions_view {
                    // In Decisions view, `1`..`9` picks option N instead of jumping view tabs.
                    let picked = (c as usize) - ('0' as usize);
                    if let Some((board, card_id)) = self
                        .selected_card()
                        .map(|(b, c)| (b.to_string(), c.to_string()))
                    {
                        if let Some(stored) = store.get_card(&board, &card_id) {
                            if let Some(dec) = stored.open_decisions.first() {
                                if let Some(opt) = dec.options.iter().find(|o| o.number == picked) {
                                    return self.submit_decision_option(
                                        board,
                                        card_id,
                                        dec.slug.clone(),
                                        opt.number,
                                        opt.text.clone(),
                                        store.tui_config.confirm_decision,
                                    );
                                }
                            }
                        }
                    }
                } else if num_views > 1 {
                    let idx = (c as usize) - ('1' as usize);
                    if idx < num_views {
                        self.pending_confirm = None;
                        self.active_view = idx;
                        self.rebuild(store);
                        self.select_first_card();
                    }
                }
            }
            KeyCode::Char('j') | KeyCode::Down => {
                if !self.rows.is_empty() {
                    self.selected_row = (self.selected_row + 1).min(self.rows.len() - 1);
                }
            }
            KeyCode::Char('k') | KeyCode::Up => {
                self.selected_row = self.selected_row.saturating_sub(1);
            }
            KeyCode::Char('g') | KeyCode::Home => {
                self.selected_row = 0;
            }
            KeyCode::Char('G') | KeyCode::End => {
                if !self.rows.is_empty() {
                    self.selected_row = self.rows.len() - 1;
                }
            }
            KeyCode::Char('h') | KeyCode::Left => {
                if is_board_view {
                    if !self.needs_me_only {
                        let cols = self.active_board_columns(store);
                        if !cols.is_empty() {
                            self.active_column = if self.active_column == 0 {
                                cols.len() - 1
                            } else {
                                self.active_column - 1
                            };
                            self.rebuild(store);
                            self.select_first_card();
                        }
                    }
                } else {
                    self.set_selected_group_collapsed(true, store);
                }
            }
            KeyCode::Char('l') | KeyCode::Right => {
                if is_board_view {
                    if !self.needs_me_only {
                        let cols = self.active_board_columns(store);
                        if !cols.is_empty() {
                            self.active_column = (self.active_column + 1) % cols.len();
                            self.rebuild(store);
                            self.select_first_card();
                        }
                    }
                } else {
                    self.set_selected_group_collapsed(false, store);
                }
            }
            KeyCode::Char('b') => {
                if store.locked_board().is_none() {
                    let slugs = store.board_slugs();
                    if !slugs.is_empty() {
                        let current = self
                            .active_board
                            .as_deref()
                            .and_then(|s| slugs.iter().position(|x| x == s))
                            .unwrap_or(0);
                        self.overlay = Overlay::BoardPicker { selected: current };
                    }
                }
            }
            KeyCode::Enter => {
                match self.rows.get(self.selected_row).cloned() {
                    Some(ListRow::GroupHeader { key, collapsed, .. }) => {
                        let k = (self.active_view, key);
                        if collapsed {
                            self.collapsed_groups.remove(&k);
                        } else {
                            self.collapsed_groups.insert(k);
                        }
                        self.rebuild(store);
                    }
                    Some(ListRow::Card { board, card_id, .. }) => {
                        let focused_subtask = store
                            .get_card(&board, &card_id)
                            .and_then(|s| (s.card.subtasks.total > 0).then_some(0));
                        self.screen = Screen::Detail {
                            board: board.clone(),
                            card_id: card_id.clone(),
                            scroll: 0,
                            focused_subtask,
                        };
                        return AppEffect::MarkSeen { board, card_id };
                    }
                    None => {}
                }
            }
            KeyCode::Char('n') => {
                if let Some((board, column)) = self.new_card_target(store) {
                    self.status_message = None;
                    self.input_mode = InputMode::NewCard {
                        board,
                        column,
                        buffer: String::new(),
                    };
                } else {
                    self.status_message =
                        Some("No board available to create a card".to_string());
                }
            }
            KeyCode::Char('E') => {
                return AppEffect::EditTuiConfig;
            }
            _ => {
                if let Some((board, card_id)) = self
                    .selected_card()
                    .map(|(b, c)| (b.to_string(), c.to_string()))
                {
                    if let Some(effect) =
                        self.handle_card_action_key(key, board, card_id, store)
                    {
                        return effect;
                    }
                }
            }
        }

        AppEffect::None
    }

    /// Resolve the default `(board_slug, column)` target for creating a new card (`n`).
    fn new_card_target(&self, store: &BoardStore) -> Option<(String, String)> {
        let is_board_view = self.current_view(store).map(|v| v.kind) == Some(ViewKind::Board);
        if is_board_view {
            if let Some(slug) = self.active_board.as_deref() {
                if let Some(board) = store.boards.get(slug) {
                    let cols = self.active_board_columns(store);
                    let col = cols
                        .get(self.active_column)
                        .filter(|c| c.as_str() != UNKNOWN_COLUMN)
                        .cloned()
                        .or_else(|| board.columns.first().cloned())?;
                    return Some((slug.to_string(), col));
                }
            }
        }
        let slug = self
            .selected_card()
            .map(|(b, _)| b.to_string())
            .or_else(|| self.active_board.clone())
            .or_else(|| store.boards.keys().next().cloned())?;
        let board = store.boards.get(&slug)?;
        let col = board.columns.first()?.clone();
        Some((slug, col))
    }

    fn set_selected_group_collapsed(&mut self, collapse: bool, store: &BoardStore) {
        let group_key = match self.rows.get(self.selected_row) {
            Some(ListRow::GroupHeader { key, .. }) => Some(key.clone()),
            Some(ListRow::Card { group_key, .. }) => group_key.clone(),
            None => None,
        };
        let Some(key) = group_key else {
            return;
        };
        let k = (self.active_view, key.clone());
        let changed = if collapse {
            self.collapsed_groups.insert(k)
        } else {
            self.collapsed_groups.remove(&k)
        };
        if changed {
            self.rebuild(store);
            // Keep selection on the group header when collapsing.
            if collapse {
                if let Some(idx) = self
                    .rows
                    .iter()
                    .position(|r| matches!(r, ListRow::GroupHeader { key: hk, .. } if hk == &key))
                {
                    self.selected_row = idx;
                }
            }
        }
    }
    /// Handle one mouse event and return any side effect for the caller to execute.
    pub fn handle_mouse(&mut self, mouse: MouseEvent, store: &BoardStore) -> AppEffect {
        self.handle_mouse_at(mouse, store, Instant::now())
    }

    /// Deterministic variant of [`Self::handle_mouse`] taking an explicit `Instant`.
    pub fn handle_mouse_at(
        &mut self,
        mouse: MouseEvent,
        store: &BoardStore,
        now: Instant,
    ) -> AppEffect {
        if self.decisions_mode.is_none() {
            return AppEffect::None;
        }
        self.handle_standalone_decisions_mouse(mouse, store, now)
    }

    fn handle_standalone_decisions_key(
        &mut self,
        key: KeyEvent,
        store: &BoardStore,
        now: Instant,
    ) -> AppEffect {
        self.expire_undo(now);

        // 1. Card-context overlay captures keys when open.
        if self
            .decisions_mode
            .as_ref()
            .is_some_and(|d| d.context_open)
        {
            if let Some(ref mut dec) = self.decisions_mode {
                match key.code {
                    KeyCode::Esc | KeyCode::Char('v') | KeyCode::Char(' ') | KeyCode::Char('q') => {
                        dec.context_open = false;
                        dec.context_scroll = 0;
                    }
                    KeyCode::Down | KeyCode::Char('j') => {
                        dec.context_scroll = dec.context_scroll.saturating_add(1);
                    }
                    KeyCode::Up | KeyCode::Char('k') => {
                        dec.context_scroll = dec.context_scroll.saturating_sub(1);
                    }
                    KeyCode::PageDown => {
                        dec.context_scroll = dec.context_scroll.saturating_add(10);
                    }
                    KeyCode::PageUp => {
                        dec.context_scroll = dec.context_scroll.saturating_sub(10);
                    }
                    KeyCode::Home | KeyCode::Char('g') => {
                        dec.context_scroll = 0;
                    }
                    _ => {}
                }
            }
            return AppEffect::None;
        }

        // 2. Inline cursor-aware custom-answer editor captures keys when active.
        if self
            .decisions_mode
            .as_ref()
            .is_some_and(|d| d.custom_editor.is_some())
        {
            return self.handle_standalone_custom_editor_key(key, store);
        }

        // 3. Pending confirmation gate when `confirm_decision = true`.
        if self.pending_confirm.is_some() {
            return self.handle_decision_confirm_key(key);
        }

        // 4. Global standalone controls (work even when queue is empty).
        match key.code {
            KeyCode::Char('q') => return AppEffect::Quit,
            KeyCode::Char('r') => {
                self.status_message = Some("Reloading…".to_string());
                return AppEffect::ForceRescan;
            }
            KeyCode::Char('u') if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                if let Some(undo) = self.undo_state.take() {
                    if now <= undo.expires_at {
                        self.status_message = None;
                        return undo.posted.into_effect();
                    }
                }
                self.status_message = Some("Nothing to undo".to_string());
                return AppEffect::None;
            }
            // Cycle kind filter tabs: All -> Decisions -> Questions.
            KeyCode::Tab => {
                if let Some(ref mut dec) = self.decisions_mode {
                    dec.kind_filter = dec.kind_filter.next();
                    dec.selected_index = 0;
                    dec.rebuild(store);
                }
                self.status_message = None;
                return AppEffect::None;
            }
            KeyCode::BackTab => {
                if let Some(ref mut dec) = self.decisions_mode {
                    dec.kind_filter = dec.kind_filter.prev();
                    dec.selected_index = 0;
                    dec.rebuild(store);
                }
                self.status_message = None;
                return AppEffect::None;
            }
            _ => {}
        }

        let Some(selected) = self
            .decisions_mode
            .as_ref()
            .and_then(|d| d.selected_item())
            .cloned()
        else {
            return AppEffect::None;
        };

        let opt_count = selected.options.len();

        match key.code {
            // Switch items in queue (←/→, h/l, [/]).
            KeyCode::Left | KeyCode::Char('h') | KeyCode::Char('[') => {
                if let Some(ref mut dec) = self.decisions_mode {
                    if dec.selected_index > 0 {
                        dec.select_question(dec.selected_index - 1);
                    }
                }
                self.status_message = None;
            }
            KeyCode::Right | KeyCode::Char('l') | KeyCode::Char(']') => {
                if let Some(ref mut dec) = self.decisions_mode {
                    if dec.selected_index + 1 < dec.items.len() {
                        dec.select_question(dec.selected_index + 1);
                    }
                }
                self.status_message = None;
            }
            // Smooth detail viewport scrolling (↑/↓, j/k, Shift+K/J, Home/End, Ctrl+u/d, PgUp/PgDn).
            KeyCode::Up | KeyCode::Char('k') | KeyCode::Char('K') => {
                if let Some(ref mut dec) = self.decisions_mode {
                    dec.scroll_detail_by(-1);
                }
                self.status_message = None;
            }
            KeyCode::Down | KeyCode::Char('j') | KeyCode::Char('J') => {
                if let Some(ref mut dec) = self.decisions_mode {
                    dec.scroll_detail_by(1);
                }
                self.status_message = None;
            }
            KeyCode::Home => {
                if let Some(ref mut dec) = self.decisions_mode {
                    dec.scroll_detail_to_top();
                }
                self.status_message = None;
            }
            KeyCode::End => {
                if let Some(ref mut dec) = self.decisions_mode {
                    dec.scroll_detail_to_bottom();
                }
                self.status_message = None;
            }
            KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                if let Some(ref mut dec) = self.decisions_mode {
                    let step = dec.detail_half_page() as i32;
                    dec.scroll_detail_by(-step);
                }
            }
            KeyCode::Char('d') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                if let Some(ref mut dec) = self.decisions_mode {
                    let step = dec.detail_half_page() as i32;
                    dec.scroll_detail_by(step);
                }
            }
            KeyCode::PageUp => {
                if let Some(ref mut dec) = self.decisions_mode {
                    let step = dec.detail_full_page() as i32;
                    dec.scroll_detail_by(-step);
                }
            }
            KeyCode::PageDown => {
                if let Some(ref mut dec) = self.decisions_mode {
                    let step = dec.detail_full_page() as i32;
                    dec.scroll_detail_by(step);
                }
            }
            // Toggle collapsible queue drawer in narrow/split panes (rebound from `l` to `o`/`w`).
            KeyCode::Char('o') | KeyCode::Char('O') | KeyCode::Char('w') | KeyCode::Char('W') => {
                if let Some(ref mut dec) = self.decisions_mode {
                    dec.queue_expanded = !dec.queue_expanded;
                }
                self.status_message = None;
            }
            // Submit highlighted option or open inline custom editor on Something else….
            KeyCode::Enter => {
                let highlighted = self
                    .decisions_mode
                    .as_ref()
                    .map(|d| d.highlighted_option)
                    .unwrap_or(0);
                if highlighted < opt_count {
                    let opt = &selected.options[highlighted];
                    return self.submit_decision_artifact_answer(
                        store,
                        selected.board,
                        selected.id,
                        DecisionAnswerInput::Option {
                            number: opt.number,
                            label: opt.text.clone(),
                        },
                    );
                } else {
                    if let Some(ref mut dec) = self.decisions_mode {
                        dec.highlighted_option = opt_count;
                        dec.custom_editor = Some(CustomAnswerEditor::new());
                        dec.scroll_to_highlight.set(true);
                    }
                    self.status_message = None;
                }
            }
            // Open inline custom editor directly.
            KeyCode::Char('s') | KeyCode::Char('S') => {
                if let Some(ref mut dec) = self.decisions_mode {
                    dec.highlighted_option = opt_count;
                    dec.custom_editor = Some(CustomAnswerEditor::new());
                    dec.scroll_to_highlight.set(true);
                }
                self.status_message = None;
            }
            // Accept recommended option.
            KeyCode::Char('y') | KeyCode::Char('Y') => {
                if let Some(rec_num) = selected.recommended {
                    if let Some(opt) = selected.options.iter().find(|o| o.number == rec_num) {
                        return self.submit_decision_artifact_answer(
                            store,
                            selected.board,
                            selected.id,
                            DecisionAnswerInput::Option {
                                number: opt.number,
                                label: opt.text.clone(),
                            },
                        );
                    }
                }
                self.status_message = Some("No recommended option on this item".to_string());
            }
            // Peek linked ticket context overlay.
            KeyCode::Char('v') | KeyCode::Char('V') | KeyCode::Char(' ') => {
                if selected.ticket.is_some() {
                    if let Some(ref mut dec) = self.decisions_mode {
                        dec.context_open = true;
                        dec.context_scroll = 0;
                    }
                    self.status_message = None;
                } else {
                    self.status_message = Some("No linked ticket on this item".to_string());
                }
            }
            // Direct option selection: 1-9 aliases.
            KeyCode::Char(c @ '1'..='9') => {
                let num = (c as u8 - b'0') as usize;
                if let Some(opt) = selected
                    .options
                    .iter()
                    .find(|o| o.number == num)
                    .or_else(|| selected.options.get(num - 1))
                {
                    return self.submit_decision_artifact_answer(
                        store,
                        selected.board,
                        selected.id,
                        DecisionAnswerInput::Option {
                            number: opt.number,
                            label: opt.text.clone(),
                        },
                    );
                } else {
                    self.status_message = Some(format!("No option #{num} on this item"));
                }
            }
            // Direct option selection: a-i (case-insensitive; `h` is handled above for queue nav).
            KeyCode::Char(c)
                if !key
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
                    && matches!(c.to_ascii_lowercase(), 'a'..='i') =>
            {
                let idx = (c.to_ascii_lowercase() as u8 - b'a') as usize;
                if let Some(opt) = selected.options.get(idx) {
                    return self.submit_decision_artifact_answer(
                        store,
                        selected.board,
                        selected.id,
                        DecisionAnswerInput::Option {
                            number: opt.number,
                            label: opt.text.clone(),
                        },
                    );
                } else {
                    let letter = (b'A' + idx as u8) as char;
                    self.status_message = Some(format!("No option [{letter}] on this item"));
                }
            }
            _ => {}
        }

        AppEffect::None
    }

    fn handle_standalone_custom_editor_key(
        &mut self,
        key: KeyEvent,
        store: &BoardStore,
    ) -> AppEffect {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        match key.code {
            KeyCode::Esc => {
                if let Some(ref mut dec) = self.decisions_mode {
                    dec.custom_editor = None;
                }
                self.status_message = None;
                AppEffect::None
            }
            KeyCode::Enter => {
                let (board, decision_id, text) = {
                    let Some(dec) = self.decisions_mode.as_ref() else {
                        return AppEffect::None;
                    };
                    let Some(item) = dec.selected_item() else {
                        return AppEffect::None;
                    };
                    let buf = dec
                        .custom_editor
                        .as_ref()
                        .map(|e| e.buffer.trim().to_string())
                        .unwrap_or_default();
                    (item.board.clone(), item.id.clone(), buf)
                };
                if text.is_empty() {
                    self.status_message =
                        Some("Type an answer or press Esc to cancel".to_string());
                    return AppEffect::None;
                }
                if let Some(ref mut dec) = self.decisions_mode {
                    dec.custom_editor = None;
                }
                self.submit_decision_artifact_answer(
                    store,
                    board,
                    decision_id,
                    DecisionAnswerInput::FreeText(text),
                )
            }
            KeyCode::Left => {
                if let Some(ed) = self
                    .decisions_mode
                    .as_mut()
                    .and_then(|d| d.custom_editor.as_mut())
                {
                    ed.move_left();
                }
                AppEffect::None
            }
            KeyCode::Right => {
                if let Some(ed) = self
                    .decisions_mode
                    .as_mut()
                    .and_then(|d| d.custom_editor.as_mut())
                {
                    ed.move_right();
                }
                AppEffect::None
            }
            KeyCode::Home => {
                if let Some(ed) = self
                    .decisions_mode
                    .as_mut()
                    .and_then(|d| d.custom_editor.as_mut())
                {
                    ed.move_home();
                }
                AppEffect::None
            }
            KeyCode::End => {
                if let Some(ed) = self
                    .decisions_mode
                    .as_mut()
                    .and_then(|d| d.custom_editor.as_mut())
                {
                    ed.move_end();
                }
                AppEffect::None
            }
            KeyCode::Char('a') if ctrl => {
                if let Some(ed) = self
                    .decisions_mode
                    .as_mut()
                    .and_then(|d| d.custom_editor.as_mut())
                {
                    ed.move_home();
                }
                AppEffect::None
            }
            KeyCode::Char('e') if ctrl => {
                if let Some(ed) = self
                    .decisions_mode
                    .as_mut()
                    .and_then(|d| d.custom_editor.as_mut())
                {
                    ed.move_end();
                }
                AppEffect::None
            }
            KeyCode::Char('u') if ctrl => {
                if let Some(ed) = self
                    .decisions_mode
                    .as_mut()
                    .and_then(|d| d.custom_editor.as_mut())
                {
                    ed.clear_before_cursor();
                }
                AppEffect::None
            }
            KeyCode::Char('w') if ctrl => {
                if let Some(ed) = self
                    .decisions_mode
                    .as_mut()
                    .and_then(|d| d.custom_editor.as_mut())
                {
                    ed.delete_prev_word();
                }
                AppEffect::None
            }
            KeyCode::Backspace => {
                if let Some(ed) = self
                    .decisions_mode
                    .as_mut()
                    .and_then(|d| d.custom_editor.as_mut())
                {
                    ed.backspace();
                }
                AppEffect::None
            }
            KeyCode::Delete => {
                if let Some(ed) = self
                    .decisions_mode
                    .as_mut()
                    .and_then(|d| d.custom_editor.as_mut())
                {
                    ed.delete();
                }
                AppEffect::None
            }
            KeyCode::Char(c) if !ctrl && !key.modifiers.contains(KeyModifiers::ALT) => {
                if let Some(ed) = self
                    .decisions_mode
                    .as_mut()
                    .and_then(|d| d.custom_editor.as_mut())
                {
                    ed.insert_char(c);
                }
                self.status_message = None;
                AppEffect::None
            }
            _ => AppEffect::None,
        }
    }

    fn handle_standalone_decisions_mouse(
        &mut self,
        mouse: MouseEvent,
        store: &BoardStore,
        now: Instant,
    ) -> AppEffect {
        self.expire_undo(now);
        let col = mouse.column;
        let row = mouse.row;

        let rect_contains = |r: Rect| {
            r.width > 0
                && r.height > 0
                && col >= r.x
                && col < r.x.saturating_add(r.width)
                && row >= r.y
                && row < r.y.saturating_add(r.height)
        };

        // Snapshot hit_map so we don't hold a RefCell borrow across mutations.
        let hit_map = match self.decisions_mode.as_ref() {
            Some(dec) => dec.hit_map.borrow().clone(),
            None => return AppEffect::None,
        };

        // 1. Card-context overlay mouse handling.
        if self
            .decisions_mode
            .as_ref()
            .is_some_and(|d| d.context_open)
        {
            match mouse.kind {
                MouseEventKind::ScrollUp => {
                    if let Some(ref mut dec) = self.decisions_mode {
                        dec.context_scroll = dec.context_scroll.saturating_sub(3);
                    }
                }
                MouseEventKind::ScrollDown => {
                    if let Some(ref mut dec) = self.decisions_mode {
                        dec.context_scroll = dec.context_scroll.saturating_add(3);
                    }
                }
                MouseEventKind::Down(MouseButton::Left) => {
                    let inside = hit_map.context_modal.is_some_and(rect_contains);
                    if !inside {
                        if let Some(ref mut dec) = self.decisions_mode {
                            dec.context_open = false;
                            dec.context_scroll = 0;
                        }
                    }
                }
                _ => {}
            }
            return AppEffect::None;
        }

        match mouse.kind {
            MouseEventKind::ScrollUp => {
                if rect_contains(hit_map.queue_area) {
                    if let Some(ref mut dec) = self.decisions_mode {
                        if dec.selected_index > 0 {
                            dec.select_question(dec.selected_index - 1);
                        }
                    }
                } else if rect_contains(hit_map.detail_area) {
                    if let Some(ref mut dec) = self.decisions_mode {
                        dec.scroll_detail_by(-3);
                    }
                }
                AppEffect::None
            }
            MouseEventKind::ScrollDown => {
                if rect_contains(hit_map.queue_area) {
                    if let Some(ref mut dec) = self.decisions_mode {
                        if dec.selected_index + 1 < dec.items.len() {
                            dec.select_question(dec.selected_index + 1);
                        }
                    }
                } else if rect_contains(hit_map.detail_area) {
                    if let Some(ref mut dec) = self.decisions_mode {
                        dec.scroll_detail_by(3);
                    }
                }
                AppEffect::None
            }
            MouseEventKind::Down(MouseButton::Left) => {
                // Click undo toast bar.
                if hit_map.undo_toast.is_some_and(rect_contains) {
                    if let Some(undo) = self.undo_state.take() {
                        if now <= undo.expires_at {
                            self.status_message = None;
                            return undo.posted.into_effect();
                        }
                    }
                    return AppEffect::None;
                }

                // Click kind filter pills (All / Decisions / Questions).
                for (pill_rect, pill_kind) in &hit_map.kind_pills {
                    if rect_contains(*pill_rect) {
                        if let Some(ref mut dec) = self.decisions_mode {
                            if dec.kind_filter != *pill_kind {
                                dec.kind_filter = *pill_kind;
                                dec.selected_index = 0;
                                dec.rebuild(store);
                            }
                        }
                        self.status_message = None;
                        return AppEffect::None;
                    }
                }

                // Click board filter pills (disabled in single-board lock mode).
                if store.locked_board().is_none() {
                    for (pill_rect, pill_board) in &hit_map.board_pills {
                        if rect_contains(*pill_rect) {
                            if let Some(ref mut dec) = self.decisions_mode {
                                if dec.board_filter != *pill_board {
                                    dec.board_filter = pill_board.clone();
                                    dec.selected_index = 0;
                                    dec.rebuild(store);
                                }
                            }
                            self.status_message = None;
                            return AppEffect::None;
                        }
                    }
                }

                // Click `[v] Ticket` button.
                if hit_map.context_toggle.is_some_and(rect_contains) {
                    if let Some(ref mut dec) = self.decisions_mode {
                        if dec.selected_item().and_then(|i| i.ticket.as_ref()).is_some() {
                            dec.context_open = true;
                            dec.context_scroll = 0;
                        }
                    }
                    self.status_message = None;
                    return AppEffect::None;
                }

                // Click narrow-mode queue toggle bar.
                if hit_map.queue_toggle_bar.is_some_and(rect_contains) {
                    if let Some(ref mut dec) = self.decisions_mode {
                        dec.queue_expanded = !dec.queue_expanded;
                    }
                    self.status_message = None;
                    return AppEffect::None;
                }

                // Click queue item.
                for (item_rect, item_idx) in &hit_map.queue_items {
                    if rect_contains(*item_rect) {
                        if let Some(ref mut dec) = self.decisions_mode {
                            if *item_idx < dec.items.len() && dec.selected_index != *item_idx {
                                dec.select_question(*item_idx);
                            }
                        }
                        self.status_message = None;
                        return AppEffect::None;
                    }
                }

                // Click option card (`[A]`, `[B]`, …, or `[S] Something else…`).
                for (card_rect, opt_idx) in &hit_map.option_cards {
                    if rect_contains(*card_rect) {
                        let selected = self
                            .decisions_mode
                            .as_ref()
                            .and_then(|d| d.selected_item())
                            .cloned();
                        let Some(selected) = selected else {
                            return AppEffect::None;
                        };
                        if let Some(ref mut dec) = self.decisions_mode {
                            dec.highlighted_option = *opt_idx;
                        }
                        if *opt_idx < selected.options.len() {
                            if let Some(ref mut dec) = self.decisions_mode {
                                dec.custom_editor = None;
                            }
                            let opt = &selected.options[*opt_idx];
                            return self.submit_decision_artifact_answer(
                                store,
                                selected.board,
                                selected.id,
                                DecisionAnswerInput::Option {
                                    number: opt.number,
                                    label: opt.text.clone(),
                                },
                            );
                        } else {
                            if let Some(ref mut dec) = self.decisions_mode {
                                if dec.custom_editor.is_none() {
                                    dec.custom_editor = Some(CustomAnswerEditor::new());
                                }
                                dec.scroll_to_highlight.set(true);
                            }
                            self.status_message = None;
                            return AppEffect::None;
                        }
                    }
                }

                AppEffect::None
            }
            _ => AppEffect::None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};

    use crate::config::{ResolvedConfig, DEFAULT_WEB_URL};

    static APP_TEST_SEQ: AtomicU64 = AtomicU64::new(1);

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(label: &str) -> Self {
            let n = APP_TEST_SEQ.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!(
                "riftboard-tui-app-{label}-{}-{n}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn write_file(path: &Path, content: &str) {
        if let Some(p) = path.parent() {
            fs::create_dir_all(p).unwrap();
        }
        fs::write(path, content).unwrap();
    }

    fn key(c: char) -> KeyEvent {
        KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE)
    }

    fn seed_decisions_store(root: &Path, confirm_decision: bool) -> BoardStore {
        let boards_dir = root.join("boards");
        let b = boards_dir.join("alpha");
        write_file(&b.join("board.md"), "# Alpha\n\n- Todo\n- Doing\n- Done\n");

        // Card 1: structured decision with recommendation
        write_file(
            &b.join("tickets/tk_rec/card.md"),
            "# Stack choice\n\n## Decision: stack\nWhich stack?\n1. Rust (recommended)\n2. Deno\n",
        );
        write_file(
            &b.join("tickets/tk_rec/row.toml"),
            "column = \"Doing\"\nposition = 10\ntag-owner-decision = true\n",
        );

        // Card 2: structured decision WITHOUT recommendation
        write_file(
            &b.join("tickets/tk_norec/card.md"),
            "# TLS mode\n\n## Decision: tls\nPick TLS mode?\n1. Self-signed\n2. Tailscale\n",
        );
        write_file(
            &b.join("tickets/tk_norec/row.toml"),
            "column = \"Doing\"\nposition = 20\ntag-owner-decision = true\n",
        );

        // Card 3: #owner-decision fallback without ## Decision block
        write_file(
            &b.join("tickets/tk_fb/card.md"),
            "# Needs free-text call\n\nJust a description asking for a call.\n",
        );
        write_file(
            &b.join("tickets/tk_fb/row.toml"),
            "column = \"Todo\"\nposition = 30\ntag-owner-decision = true\n",
        );

        let tui_toml = root.join("config/tui.toml");
        write_file(
            &tui_toml,
            &format!(
                "default_view = \"decisions\"\nconfirm_decision = {confirm_decision}\n\n\
                 [[view]]\nid = \"decisions\"\nname = \"Dec\"\nkind = \"decisions\"\n\
                 any_tags = [\"owner-decision\"]\ndone = false\nsort = \"updated\"\ndesc = true\n\n\
                 [[view]]\nid = \"board\"\nname = \"Board\"\nkind = \"board\"\n"
            ),
        );

        let cfg = ResolvedConfig {
            boards_dir,
            author: Some("tester".to_string()),
            web_url: DEFAULT_WEB_URL.to_string(),
            config_path: root.join("config/config.toml"),
            riftboard_config_dir: root.join("config"),
            seen_path: root.join("config/seen.json"),
            tui_config_path: tui_toml,
            riftpipe_config_dir: root.join("riftpipe"),
            initial_board: None,
            locked_board: None,
            initial_view: Some("decisions".to_string()),
        };
        BoardStore::load(cfg)
    }

    fn select_card(app: &mut App, card_id: &str) {
        let idx = app
            .rows
            .iter()
            .position(|r| matches!(r, ListRow::Card { card_id: id, .. } if id == card_id))
            .expect("card should be in Decisions view");
        app.selected_row = idx;
    }

    #[test]
    fn decisions_keys_y_number_a_enter_and_undo_window() {
        let tmp = TempDir::new("keys");
        let mut store = seed_decisions_store(&tmp.0, false);
        let mut app = App::new(&store);
        assert!(app.is_decisions_view(&store));

        // `y` on card with recommended option posts immediately when confirm_decision = false.
        select_card(&mut app, "tk_rec");
        let eff = app.handle_key(key('y'), &store);
        assert_eq!(
            eff,
            AppEffect::AnswerDecision {
                board: "alpha".to_string(),
                card_id: "tk_rec".to_string(),
                slug: Some("stack".to_string()),
                answer: DecisionAnswerInput::Option {
                    number: 1,
                    label: "Rust (recommended)".to_string(),
                },
            }
        );

        // `y` on card WITHOUT recommended option is a no-op with guidance status.
        select_card(&mut app, "tk_norec");
        let eff_norec = app.handle_key(key('y'), &store);
        assert_eq!(eff_norec, AppEffect::None);
        assert!(app
            .status_message
            .as_deref()
            .unwrap_or("")
            .contains("No recommended"));

        // `2` in Decisions view picks option 2 instead of jumping to view tab 2.
        let eff_pick = app.handle_key(key('2'), &store);
        assert_eq!(app.active_view, 0, "1..9 must not jump tabs in Decisions");
        assert_eq!(
            eff_pick,
            AppEffect::AnswerDecision {
                board: "alpha".to_string(),
                card_id: "tk_norec".to_string(),
                slug: Some("tls".to_string()),
                answer: DecisionAnswerInput::Option {
                    number: 2,
                    label: "Tailscale".to_string(),
                },
            }
        );

        // `a` enters inline free-text mode; typing + Enter posts FreeText answer.
        select_card(&mut app, "tk_fb");
        assert_eq!(app.handle_key(key('a'), &store), AppEffect::None);
        assert!(matches!(app.input_mode, InputMode::DecisionAnswer { .. }));
        for ch in "Defer to Q3".chars() {
            assert_eq!(app.handle_key(key(ch), &store), AppEffect::None);
        }
        let eff_free = app.handle_key(
            KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
            &store,
        );
        assert_eq!(app.input_mode, InputMode::Normal);
        assert_eq!(
            eff_free,
            AppEffect::AnswerDecision {
                board: "alpha".to_string(),
                card_id: "tk_fb".to_string(),
                slug: None,
                answer: DecisionAnswerInput::FreeText("Defer to Q3".to_string()),
            }
        );

        // `u` undoes within 10 seconds, and fails after 10 seconds.
        let posted = store
            .answer_decision(
                "alpha",
                "tk_rec",
                Some("stack"),
                &DecisionAnswerInput::Option {
                    number: 1,
                    label: "Rust (recommended)".to_string(),
                },
            )
            .unwrap();
        let t0 = Instant::now();
        app.record_posted_decision(posted.clone(), t0);
        let eff_undo = app.handle_key_at(key('u'), &store, t0 + Duration::from_secs(5));
        assert_eq!(eff_undo, AppEffect::UndoDecision(posted.clone()));

        // Expired after > 10s:
        app.record_posted_decision(posted, t0);
        let eff_expired = app.handle_key_at(key('u'), &store, t0 + Duration::from_secs(11));
        assert_eq!(eff_expired, AppEffect::None);
        assert!(app.undo_state.is_none());

        // `Enter` opens full card detail.
        select_card(&mut app, "tk_fb");
        let eff_enter = app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), &store);
        assert_eq!(
            eff_enter,
            AppEffect::MarkSeen {
                board: "alpha".to_string(),
                card_id: "tk_fb".to_string(),
            }
        );
        assert!(matches!(app.screen, Screen::Detail { .. }));
    }

    #[test]
    fn confirm_decision_gates_one_key_answers() {
        let tmp = TempDir::new("confirm");
        let store = seed_decisions_store(&tmp.0, true);
        let mut app = App::new(&store);
        select_card(&mut app, "tk_rec");

        // Pressing `y` sets pending_confirm instead of posting immediately.
        assert_eq!(app.handle_key(key('y'), &store), AppEffect::None);
        assert!(app.pending_confirm.is_some());

        // Pressing `n` cancels without posting.
        assert_eq!(app.handle_key(key('n'), &store), AppEffect::None);
        assert!(app.pending_confirm.is_none());

        // Pressing `2` then `y` confirms and returns AnswerDecision.
        assert_eq!(app.handle_key(key('2'), &store), AppEffect::None);
        assert!(app.pending_confirm.is_some());
        let eff = app.handle_key(key('y'), &store);
        assert_eq!(
            eff,
            AppEffect::AnswerDecision {
                board: "alpha".to_string(),
                card_id: "tk_rec".to_string(),
                slug: Some("stack".to_string()),
                answer: DecisionAnswerInput::Option {
                    number: 2,
                    label: "Deno".to_string(),
                },
            }
        );
        assert!(app.pending_confirm.is_none());
    }

    #[test]
    fn needs_me_filter_toggles_sorts_across_columns_and_clears_on_esc() {
        let tmp = TempDir::new("needs-me-filter");
        let boards_dir = tmp.0.join("boards");
        let b = boards_dir.join("alpha");
        write_file(&b.join("board.md"), "# Alpha\n\n- Todo\n- Doing\n- Done\n");

        // Regular card in Todo (does NOT need owner)
        write_file(&b.join("tickets/tk_reg/card.md"), "# Regular task\n");
        write_file(
            &b.join("tickets/tk_reg/row.toml"),
            "column = \"Todo\"\nposition = 0\nupdated = \"2026-12-25T10:00:00Z\"\n",
        );
        // Older #for-owner card in Todo
        write_file(&b.join("tickets/tk_old/card.md"), "# Owner chore\n");
        write_file(
            &b.join("tickets/tk_old/row.toml"),
            "column = \"Todo\"\nposition = 1\ntag-for-owner = true\nupdated = \"2026-12-24T10:00:00Z\"\n",
        );
        // Newer open decision card in Doing
        write_file(
            &b.join("tickets/tk_new/card.md"),
            "# Open call\n\n## Decision\nShip?\n1. Yes\n2. No\n",
        );
        write_file(
            &b.join("tickets/tk_new/row.toml"),
            "column = \"Doing\"\nposition = 0\nupdated = \"2026-12-25T12:00:00Z\"\n",
        );
        // Done #for-owner card in Done (excluded)
        write_file(&b.join("tickets/tk_done/card.md"), "# Already done\n");
        write_file(
            &b.join("tickets/tk_done/row.toml"),
            "column = \"Done\"\ndone = true\nposition = 0\ntag-for-owner = true\nupdated = \"2026-12-25T13:00:00Z\"\n",
        );

        let cfg = ResolvedConfig {
            boards_dir,
            author: Some("tester".to_string()),
            web_url: DEFAULT_WEB_URL.to_string(),
            config_path: tmp.0.join("config/config.toml"),
            riftboard_config_dir: tmp.0.join("config"),
            seen_path: tmp.0.join("config/seen.json"),
            tui_config_path: tmp.0.join("config/tui.toml"),
            riftpipe_config_dir: tmp.0.join("riftpipe"),
            initial_board: Some("alpha".to_string()),
            locked_board: None,
            initial_view: None,
        };
        let store = BoardStore::load(cfg);
        let mut app = App::new(&store);

        assert!(!app.needs_me_only);
        assert_eq!(app.needs_me_count, 2);
        assert_eq!(app.active_column, 0);
        // Todo column initially shows tk_reg and tk_old
        assert_eq!(app.visible_card_count(), 2);

        // Press `f` to toggle Needs me filter: shows tk_new (newer, Doing) then tk_old (older, Todo).
        app.handle_key(key('f'), &store);
        assert!(app.needs_me_only);
        let ids: Vec<&str> = app
            .rows
            .iter()
            .filter_map(|r| match r {
                ListRow::Card { card_id, .. } => Some(card_id.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(ids, vec!["tk_new", "tk_old"]);

        // `h`/`l` do not change active_column while Needs me filter is active.
        app.handle_key(key('l'), &store);
        assert_eq!(app.active_column, 0);

        // Search narrows within Needs me; first Esc clears search, second Esc clears Needs me.
        app.handle_key(key('/'), &store);
        for ch in "chore".chars() {
            app.handle_key(key(ch), &store);
        }
        app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), &store);
        assert_eq!(app.visible_card_count(), 1);
        assert_eq!(app.selected_card(), Some(("alpha", "tk_old")));

        app.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE), &store);
        assert!(app.search_query.is_empty());
        assert!(app.needs_me_only, "first Esc clears search only");
        assert_eq!(app.visible_card_count(), 2);

        app.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE), &store);
        assert!(!app.needs_me_only, "second Esc exits Needs me filter");
        assert_eq!(app.active_column, 0);
        assert_eq!(app.visible_card_count(), 2);
        assert_eq!(app.selected_card(), Some(("alpha", "tk_reg")));
    }

    #[test]
    fn needs_me_filter_includes_review_owner_tags_and_assignee() {
        let tmp = TempDir::new("needs-me-broad");
        let boards_dir = tmp.0.join("boards");
        let b = boards_dir.join("alpha");
        write_file(&b.join("board.md"), "# Alpha\n\n- Todo\n- Doing\n- Review\n- Done\n");

        // Regular Todo card (excluded)
        write_file(&b.join("tickets/tk_todo/card.md"), "# Regular\n");
        write_file(
            &b.join("tickets/tk_todo/row.toml"),
            "column = \"Todo\"\nposition = 0\nupdated = \"2026-12-25T09:00:00Z\"\n",
        );
        // #owner-grooms in Todo (included)
        write_file(&b.join("tickets/tk_groom/card.md"), "# Needs grooming\n");
        write_file(
            &b.join("tickets/tk_groom/row.toml"),
            "column = \"Todo\"\nposition = 1\ntag-owner-grooms = true\nupdated = \"2026-12-25T10:00:00Z\"\n",
        );
        // Card in Review column with no owner tags (included)
        write_file(&b.join("tickets/tk_rev/card.md"), "# Ready for review\n");
        write_file(
            &b.join("tickets/tk_rev/row.toml"),
            "column = \"Review\"\nposition = 0\nupdated = \"2026-12-25T11:00:00Z\"\n",
        );
        // Card assigned to earv1 in Doing (included)
        write_file(&b.join("tickets/tk_asg/card.md"), "# Assigned to owner\n");
        write_file(
            &b.join("tickets/tk_asg/row.toml"),
            "column = \"Doing\"\nposition = 0\nassignee = \"earv1\"\nupdated = \"2026-12-25T12:00:00Z\"\n",
        );
        // Done card with owner tag and assignee (excluded)
        write_file(&b.join("tickets/tk_done/card.md"), "# Closed card\n");
        write_file(
            &b.join("tickets/tk_done/row.toml"),
            "column = \"Done\"\ndone = true\nposition = 0\ntag-owner-grooms = true\nassignee = \"earv1\"\nupdated = \"2026-12-25T13:00:00Z\"\n",
        );

        let cfg = ResolvedConfig {
            boards_dir,
            author: Some("tester".to_string()),
            web_url: DEFAULT_WEB_URL.to_string(),
            config_path: tmp.0.join("config/config.toml"),
            riftboard_config_dir: tmp.0.join("config"),
            seen_path: tmp.0.join("config/seen.json"),
            tui_config_path: tmp.0.join("config/tui.toml"),
            riftpipe_config_dir: tmp.0.join("riftpipe"),
            initial_board: Some("alpha".to_string()),
            locked_board: None,
            initial_view: None,
        };
        let store = BoardStore::load(cfg);
        let mut app = App::new(&store);

        assert_eq!(app.needs_me_count, 3);
        app.handle_key(key('f'), &store);
        let mut ids: Vec<&str> = app
            .rows
            .iter()
            .filter_map(|r| match r {
                ListRow::Card { card_id, .. } => Some(card_id.as_str()),
                _ => None,
            })
            .collect();
        ids.sort();
        assert_eq!(ids, vec!["tk_asg", "tk_groom", "tk_rev"]);
    }
}
