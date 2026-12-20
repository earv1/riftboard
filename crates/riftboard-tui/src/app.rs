//! Pure TUI application state and keyboard handler, decoupled from TTY for headless testing.
//!
//! Structured so Phase 2 (Decisions 1-key answer/undo) and Phase 3 (mutations + `$EDITOR`)
//! plug directly into [`AppEffect`] without refactoring.

use std::collections::BTreeSet;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use riftboard_core::board_format::UNKNOWN_COLUMN;
use riftboard_core::views::{apply_view, filter_cards, GroupBy, ViewConfig, ViewKind};

use crate::store::BoardStore;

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
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputMode {
    Normal,
    Search,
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
    MarkSeen { board: String, card_id: String },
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
        };
        app.rebuild(store);
        app.select_first_card();
        app
    }

    /// Currently active [`ViewConfig`], if any.
    pub fn current_view<'a>(&self, store: &'a BoardStore) -> Option<&'a ViewConfig> {
        store.tui_config.views.get(self.active_view)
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
        if self.input_mode == InputMode::Search {
            return self.handle_search_key(key, store);
        }

        // Normal list screen keys.
        self.handle_list_key(key, store)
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

    fn handle_list_key(&mut self, key: KeyEvent, store: &BoardStore) -> AppEffect {
        let num_views = store.tui_config.views.len();
        let is_board_view = self.current_view(store).map(|v| v.kind) == Some(ViewKind::Board);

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
                    self.active_view = (self.active_view + 1) % num_views;
                    self.rebuild(store);
                    self.select_first_card();
                }
            }
            KeyCode::BackTab => {
                if num_views > 0 {
                    self.active_view = (self.active_view + num_views - 1) % num_views;
                    self.rebuild(store);
                    self.select_first_card();
                }
            }
            KeyCode::Char(c @ '1'..='9') => {
                let idx = (c as usize) - ('1' as usize);
                if idx < num_views {
                    self.active_view = idx;
                    self.rebuild(store);
                    self.select_first_card();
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
