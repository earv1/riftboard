//! Pure TUI application state and keyboard handler, decoupled from TTY for headless testing.
//!
//! Structured so Phase 2 (Decisions 1-key answer/undo) and Phase 3 (mutations + `$EDITOR`)
//! plug directly into [`AppEffect`] without refactoring.

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use riftboard_core::board_format::UNKNOWN_COLUMN;
use riftboard_core::views::{apply_view, filter_cards, GroupBy, ViewConfig, ViewKind};

use crate::store::{BoardStore, DecisionAnswerInput, PostedDecision};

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
    },
}

/// Modal overlay drawn above the active screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Overlay {
    None,
    Help,
    BoardPicker { selected: usize },
}

/// Input handling mode for the main list screen.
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
}

/// Pending `[y/N]` confirmation when `confirm_decision = true`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingDecisionConfirm {
    pub board: String,
    pub card_id: String,
    pub slug: Option<String>,
    pub answer: DecisionAnswerInput,
}

/// Active 10-second undo toast after posting a decision answer.
#[derive(Debug, Clone)]
pub struct UndoDecisionToast {
    pub posted: PostedDecision,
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
    pub selected_row: usize,
    pub collapsed_groups: BTreeSet<(usize, String)>,
    pub rows: Vec<ListRow>,
    pub view_counts: Vec<Option<usize>>,
    pub status_message: Option<String>,
    pub pending_confirm: Option<PendingDecisionConfirm>,
    pub undo_state: Option<UndoDecisionToast>,
}
impl App {
    /// Construct initial app state from a loaded [`BoardStore`].
    pub fn new(store: &BoardStore) -> Self {
        let active_view = store
            .config
            .initial_view
            .as_deref()
            .and_then(|id| store.tui_config.views.iter().position(|v| v.id == id))
            .unwrap_or_else(|| store.tui_config.default_view_index());

        let active_board = store
            .config
            .initial_board
            .as_deref()
            .filter(|slug| store.boards.contains_key(*slug))
            .map(str::to_string)
            .or_else(|| store.boards.keys().next().cloned());

        let mut app = Self {
            screen: Screen::List,
            overlay: Overlay::None,
            input_mode: InputMode::Normal,
            active_view,
            active_board,
            active_column: 0,
            search_query: String::new(),
            selected_row: 0,
            collapsed_groups: BTreeSet::new(),
            rows: Vec::new(),
            view_counts: Vec::new(),
            status_message: store.last_warning.clone(),
            pending_confirm: None,
            undo_state: None,
        };
        app.rebuild(store);
        app.select_first_card();
        app
    }

    /// Currently active [`ViewConfig`], if any.
    pub fn current_view<'a>(&self, store: &'a BoardStore) -> Option<&'a ViewConfig> {
        store.tui_config.views.get(self.active_view)
    }

    /// Whether the active view is a Decisions view (`ViewKind::Decisions`).
    pub fn is_decisions_view(&self, store: &BoardStore) -> bool {
        self.current_view(store).map(|v| v.kind) == Some(ViewKind::Decisions)
    }

    /// Record a newly posted decision answer for the 10-second `u` undo toast.
    pub fn record_posted_decision(&mut self, posted: PostedDecision, now: Instant) {
        self.undo_state = Some(UndoDecisionToast {
            posted,
            expires_at: now + Duration::from_secs(UNDO_TOAST_SECS),
        });
        self.status_message = None;
        self.pending_confirm = None;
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
        let prev_selected_card = self.selected_card().map(|(b, c)| (b.to_string(), c.to_string()));

        // Clamp active_view.
        if store.tui_config.views.is_empty() || self.active_view >= store.tui_config.views.len() {
            self.active_view = 0;
        }

        // Ensure active_board still exists.
        if self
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

        // If detail card disappeared, return to list.
        if let Screen::Detail {
            ref board,
            ref card_id,
            ..
        } = self.screen
        {
            if store.get_card(board, card_id).is_none() {
                self.screen = Screen::List;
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
            } else {
                let groups = apply_view(&items, view, &self.search_query, &col_order);
                let show_headers = view.group_by != GroupBy::None;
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

        // Overlays capture keys first.
        match self.overlay {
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
            Overlay::None => {}
        }

        // Detail screen keys.
        if matches!(self.screen, Screen::Detail { .. }) {
            return self.handle_detail_key(key, store);
        }

        // Search input mode.
        if matches!(self.input_mode, InputMode::Search) {
            return self.handle_search_key(key, store);
        }

        // Inline free-text decision answer mode (`a` in Decisions view).
        if matches!(self.input_mode, InputMode::DecisionAnswer { .. }) {
            return self.handle_decision_answer_key(key);
        }

        // Explicit `[y/N]` confirmation gate when `confirm_decision = true`.
        if self.pending_confirm.is_some() {
            return self.handle_decision_confirm_key(key);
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

    fn handle_detail_key(&mut self, key: KeyEvent, _store: &BoardStore) -> AppEffect {
        let Screen::Detail { ref mut scroll, .. } = self.screen else {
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
            KeyCode::Char('y') | KeyCode::Char('Y') => {
                if let Some(confirm) = self.pending_confirm.take() {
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
        if confirm_decision {
            self.pending_confirm = Some(PendingDecisionConfirm {
                board,
                card_id,
                slug,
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
            KeyCode::Esc => {
                if !self.search_query.is_empty() {
                    self.search_query.clear();
                    self.rebuild(store);
                    self.select_first_card();
                } else {
                    self.status_message = None;
                }
            }
            KeyCode::Tab => {
                if num_views > 0 {
                    self.pending_confirm = None;
                    self.active_view = (self.active_view + 1) % num_views;
                    self.rebuild(store);
                    self.select_first_card();
                }
            }
            KeyCode::BackTab => {
                if num_views > 0 {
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
                        return AppEffect::UndoDecision(undo.posted);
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
                } else {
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
                } else {
                    self.set_selected_group_collapsed(true, store);
                }
            }
            KeyCode::Char('l') | KeyCode::Right => {
                if is_board_view {
                    let cols = self.active_board_columns(store);
                    if !cols.is_empty() {
                        self.active_column = (self.active_column + 1) % cols.len();
                        self.rebuild(store);
                        self.select_first_card();
                    }
                } else {
                    self.set_selected_group_collapsed(false, store);
                }
            }
            KeyCode::Char('b') => {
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
                        self.screen = Screen::Detail {
                            board: board.clone(),
                            card_id: card_id.clone(),
                            scroll: 0,
                        };
                        return AppEffect::MarkSeen { board, card_id };
                    }
                    None => {}
                }
            }
            _ => {}
        }

        AppEffect::None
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
            &format!("default_view = \"decisions\"\nconfirm_decision = {confirm_decision}\n"),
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
}
