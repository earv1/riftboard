//! Narrow-pane (60–80 col) `ratatui` UI rendering for `riftboard-tui`.
//!
//! Layout follows `docs/tui-design.md` §5:
//! - Header (1 line): view tabs with compact counts + right-aligned sync badge (`●N` / `○` / `!`)
//! - Context / search bar (1 line): search input, board+column pills, or view summary
//! - Main body: dense card list (1-line unselected, 2-line selected) or scrollable card detail
//! - Footer (1 line): compact key hints + status/sync note
//! - Centered modal overlays: `?` help and `b` board picker

use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Paragraph, Wrap};
use ratatui::Frame;
use riftboard_core::subtasks::parse_subtasks;
use riftboard_core::views::ViewKind;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::app::{App, InputMode, ListRow, Overlay, Screen};
use crate::markdown::{
    render_inline_markdown_wrapped, render_markdown_wrapped, render_markdown_wrapped_with_base,
};
use crate::store::{BoardStore, DecisionAnswerInput, StoredCard, SyncBadge};
/// Truncate `s` so its terminal display width is at most `max_width` columns.
/// Appends `…` (1 col) when truncated and `max_width >= 1`. Never splits UTF-8 code points.
pub fn truncate_width(s: &str, max_width: usize) -> String {
    if max_width == 0 {
        return String::new();
    }
    if UnicodeWidthStr::width(s) <= max_width {
        return s.to_string();
    }
    if max_width == 1 {
        return "…".to_string();
    }
    let budget = max_width - 1;
    let mut out = String::new();
    let mut used = 0usize;
    for ch in s.chars() {
        let w = UnicodeWidthChar::width(ch).unwrap_or(0);
        if used + w > budget {
            break;
        }
        out.push(ch);
        used += w;
    }
    out.push('…');
    out
}

/// Sanitize a single-line display string (collapse newlines/tabs to spaces).
pub(crate) fn single_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Render the entire TUI frame.
pub fn render(frame: &mut Frame, app: &App, store: &BoardStore) {
    let area = frame.area();
    if area.width == 0 || area.height == 0 {
        return;
    }
    if app.is_standalone_decisions() {
        crate::decisions_ui::render_standalone(frame, app, store);
        return;
    }

    let show_view_tabs = store.tui_config.views.len() > 1;
    let (body_area, footer_area) = if show_view_tabs {
        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(1), // header (view tabs + sync badge)
                Constraint::Length(1), // context / search bar
                Constraint::Min(1),    // body
                Constraint::Length(1), // footer
            ])
            .split(area);
        render_header(frame, chunks[0], app, store);
        render_context_bar(frame, chunks[1], app, store, false);
        (chunks[2], chunks[3])
    } else {
        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(1), // single-line header (context / search bar + sync badge)
                Constraint::Min(1),    // body
                Constraint::Length(1), // footer
            ])
            .split(area);
        render_context_bar(frame, chunks[0], app, store, true);
        (chunks[1], chunks[2])
    };

    match &app.screen {
        Screen::List => {
            if app.is_decisions_view(store) {
                render_decisions(frame, body_area, app, store);
            } else {
                render_list(frame, body_area, app, store);
            }
        }
        Screen::Detail {
            board,
            card_id,
            scroll,
            focused_subtask,
        } => render_detail(
            frame,
            body_area,
            store,
            board,
            card_id,
            *scroll,
            *focused_subtask,
        ),
    }
    render_footer(frame, footer_area, app, store);

    match &app.overlay {
        Overlay::None => {}
        Overlay::Help => render_help_overlay(frame, area, store.locked_board().is_some()),
        Overlay::BoardPicker { selected } => {
            render_board_picker_overlay(frame, area, app, store, *selected)
        }
        Overlay::ColumnPicker {
            board,
            card_id,
            selected,
        } => render_column_picker_overlay(frame, area, store, board, card_id, *selected),
    }
}

pub(crate) fn sync_badge_style(badge: &SyncBadge) -> Style {
    match badge {
        SyncBadge::Synced { .. } => Style::default().fg(Color::Green),
        SyncBadge::Offline => Style::default().fg(Color::Yellow),
        SyncBadge::Held { .. } | SyncBadge::Stopped => Style::default()
            .fg(Color::Red)
            .add_modifier(Modifier::BOLD),
    }
}

fn active_sync_badge(app: &App, store: &BoardStore) -> SyncBadge {
    if let Screen::Detail { ref board, .. } = app.screen {
        return store.board_sync_badge(board);
    }
    if let Some(slug) = store.locked_board() {
        if store.boards.contains_key(slug) {
            return store.board_sync_badge(slug);
        }
    }
    if app.current_view(store).map(|v| v.kind) == Some(ViewKind::Board) {
        if let Some(slug) = app.active_board.as_deref() {
            return store.board_sync_badge(slug);
        }
    }
    store.aggregate_sync_badge()
}

fn render_header(frame: &mut Frame, area: Rect, app: &App, store: &BoardStore) {
    let width = area.width as usize;
    let badge = active_sync_badge(app, store);
    let badge_text = format!(" {}", badge.label());
    let badge_w = UnicodeWidthStr::width(badge_text.as_str());
    let tabs_budget = width.saturating_sub(badge_w + 1);

    let mut spans: Vec<Span> = Vec::new();
    let mut used = 0usize;

    for (idx, view) in store.tui_config.views.iter().enumerate() {
        let count_str = app
            .view_counts
            .get(idx)
            .and_then(|c| *c)
            .map(|n| format!(" {n}"))
            .unwrap_or_default();
        let raw_label = format!(" {}{} ", view.name, count_str);
        let label_w = UnicodeWidthStr::width(raw_label.as_str());

        if idx > 0 {
            if used + 1 > tabs_budget {
                break;
            }
            spans.push(Span::styled("│", Style::default().fg(Color::DarkGray)));
            used += 1;
        }

        let is_active = idx == app.active_view;
        let style = if is_active {
            Style::default()
                .fg(Color::Black)
                .bg(Color::Cyan)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(Color::Gray)
        };

        if used + label_w <= tabs_budget {
            spans.push(Span::styled(raw_label, style));
            used += label_w;
        } else {
            let rem = tabs_budget.saturating_sub(used);
            if rem >= 3 {
                spans.push(Span::styled(truncate_width(&raw_label, rem), style));
                used += rem;
            }
            break;
        }
    }

    let pad = width.saturating_sub(used + badge_w);
    if pad > 0 {
        spans.push(Span::raw(" ".repeat(pad)));
    }
    spans.push(Span::styled(badge_text, sync_badge_style(&badge)));

    let line = Line::from(spans);
    frame.render_widget(
        Paragraph::new(line).style(Style::default().bg(Color::Rgb(24, 24, 32))),
        area,
    );
}

fn render_context_bar(
    frame: &mut Frame,
    area: Rect,
    app: &App,
    store: &BoardStore,
    include_sync_badge: bool,
) {
    let width = area.width as usize;
    let badge = if include_sync_badge {
        Some(active_sync_badge(app, store))
    } else {
        None
    };
    let badge_text = badge.as_ref().map(|b| format!(" {}", b.label()));
    let badge_w = badge_text
        .as_deref()
        .map(UnicodeWidthStr::width)
        .unwrap_or(0);
    let content_width = if include_sync_badge {
        width.saturating_sub(badge_w + 1)
    } else {
        width
    };

    let finish = |frame: &mut Frame, mut spans: Vec<Span<'static>>, used: usize| {
        if let (Some(ref b), Some(ref text)) = (&badge, &badge_text) {
            let pad = width.saturating_sub(used + badge_w);
            if pad > 0 {
                spans.push(Span::raw(" ".repeat(pad)));
            }
            spans.push(Span::styled(text.clone(), sync_badge_style(b)));
            frame.render_widget(
                Paragraph::new(Line::from(spans))
                    .style(Style::default().bg(Color::Rgb(24, 24, 32))),
                area,
            );
        } else {
            frame.render_widget(Paragraph::new(Line::from(spans)), area);
        }
    };

    // Search mode or active search query takes precedence on List screen.
    if matches!(app.screen, Screen::List)
        && (app.input_mode == InputMode::Search || !app.search_query.is_empty())
    {
        let prefix = "/";
        let cursor = if app.input_mode == InputMode::Search {
            "▏"
        } else {
            ""
        };
        let count_hint = if app.needs_me_only {
            format!(" ({} · Needs me)", app.visible_card_count())
        } else {
            format!(" ({})", app.visible_card_count())
        };
        let query_budget = content_width.saturating_sub(
            UnicodeWidthStr::width(prefix)
                + UnicodeWidthStr::width(cursor)
                + UnicodeWidthStr::width(count_hint.as_str())
                + 1,
        );
        let q = truncate_width(&app.search_query, query_budget);
        let used = UnicodeWidthStr::width(prefix)
            + 1
            + UnicodeWidthStr::width(q.as_str())
            + UnicodeWidthStr::width(cursor)
            + UnicodeWidthStr::width(count_hint.as_str());
        finish(
            frame,
            vec![
                Span::styled(
                    prefix,
                    Style::default()
                        .fg(Color::Yellow)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::raw(" "),
                Span::styled(q, Style::default().fg(Color::White)),
                Span::styled(cursor, Style::default().fg(Color::Yellow)),
                Span::styled(count_hint, Style::default().fg(Color::DarkGray)),
            ],
            used,
        );
        return;
    }

    if let Screen::Detail {
        ref board,
        ref card_id,
        ..
    } = app.screen
    {
        let text = if store.locked_board().is_some() {
            format!("← {card_id}")
        } else {
            format!("← {board} / {card_id}")
        };
        let trunc = truncate_width(&text, content_width);
        let used = UnicodeWidthStr::width(trunc.as_str());
        finish(
            frame,
            vec![Span::styled(trunc, Style::default().fg(Color::Cyan))],
            used,
        );
        return;
    }

    // Board view: show board slug + Needs me badge (when filtered) or column pills with counts.
    if app.current_view(store).map(|v| v.kind) == Some(ViewKind::Board) {
        let Some(slug) = app.active_board.as_deref() else {
            let empty = match store.locked_board() {
                Some(locked) => format!("Board \"{locked}\" not found"),
                None => "No boards found".to_string(),
            };
            let trunc = truncate_width(&empty, content_width);
            let used = UnicodeWidthStr::width(trunc.as_str());
            finish(
                frame,
                vec![Span::styled(trunc, Style::default().fg(Color::DarkGray))],
                used,
            );
            return;
        };

        let mut spans: Vec<Span<'static>> = Vec::new();
        let board_prefix = truncate_width(&format!("{slug} "), content_width);
        let mut used = UnicodeWidthStr::width(board_prefix.as_str());
        spans.push(Span::styled(
            board_prefix,
            Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        ));

        if app.needs_me_only {
            let pill = format!(" Needs me ({}) ", app.needs_me_count);
            let rem = content_width.saturating_sub(used);
            if rem >= 3 {
                let trunc = truncate_width(&pill, rem);
                used += UnicodeWidthStr::width(trunc.as_str());
                spans.push(Span::styled(
                    trunc,
                    Style::default()
                        .fg(Color::Black)
                        .bg(Color::Yellow)
                        .add_modifier(Modifier::BOLD),
                ));
            }
            finish(frame, spans, used);
            return;
        }

        let cols = app.active_board_columns(store);
        let board = store.boards.get(slug);

        for (i, col) in cols.iter().enumerate() {
            let count = board
                .map(|b| b.cards.values().filter(|c| c.card.column == *col).count())
                .unwrap_or(0);
            let pill = format!(" {col}({count}) ");
            let pill_w = UnicodeWidthStr::width(pill.as_str());
            if used + pill_w > content_width {
                let rem = content_width.saturating_sub(used);
                if rem >= 3 {
                    let trunc = truncate_width(&pill, rem);
                    used += UnicodeWidthStr::width(trunc.as_str());
                    spans.push(Span::styled(trunc, Style::default().fg(Color::DarkGray)));
                }
                break;
            }
            let style = if i == app.active_column {
                Style::default()
                    .fg(Color::Black)
                    .bg(Color::White)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(Color::Gray)
            };
            spans.push(Span::styled(pill, style));
            used += pill_w;
            if used < content_width {
                spans.push(Span::raw(" "));
                used += 1;
            }
        }
        finish(frame, spans, used);
        return;
    }

    // Decisions view summary bar.
    if app.is_decisions_view(store) {
        let view_name = app
            .current_view(store)
            .map(|v| v.name.as_str())
            .unwrap_or("Dec");
        let waiting = app.visible_card_count();
        let summary = match store.locked_board() {
            Some(slug) => format!("{slug} · {view_name} · {waiting} waiting · / to filter"),
            None => format!("{view_name} · {waiting} waiting · / to filter"),
        };
        let trunc = truncate_width(&summary, content_width);
        let used = UnicodeWidthStr::width(trunc.as_str());
        finish(
            frame,
            vec![Span::styled(trunc, Style::default().fg(Color::DarkGray))],
            used,
        );
        return;
    }

    // Custom saved view summary bar.
    let view_name = app
        .current_view(store)
        .map(|v| v.name.as_str())
        .unwrap_or("Cards");
    let visible = app.visible_card_count();
    let me_suffix = if app.needs_me_only { " · Needs me" } else { "" };
    let summary = match store.locked_board() {
        Some(slug) => format!(
            "{slug} · {view_name}{me_suffix} · {visible} card{}",
            if visible == 1 { "" } else { "s" }
        ),
        None => {
            let total_boards = store.boards.len();
            format!(
                "{view_name}{me_suffix} · {visible} card{} · {total_boards} board{}",
                if visible == 1 { "" } else { "s" },
                if total_boards == 1 { "" } else { "s" }
            )
        }
    };
    let trunc = truncate_width(&summary, content_width);
    let used = UnicodeWidthStr::width(trunc.as_str());
    finish(
        frame,
        vec![Span::styled(trunc, Style::default().fg(Color::DarkGray))],
        used,
    );
}
fn render_list(frame: &mut Frame, area: Rect, app: &App, store: &BoardStore) {
    let height = area.height as usize;
    let width = area.width as usize;
    if height == 0 || width == 0 {
        return;
    }

    if app.rows.is_empty() {
        let msg = if store.boards.is_empty() {
            if let Some(slug) = store.locked_board() {
                format!(
                    "Board \"{slug}\" not found in {}.",
                    store.config.boards_dir.display()
                )
            } else {
                format!(
                    "No boards found in {}. Run `riftboard-sync boards host|join` or pass --dir.",
                    store.config.boards_dir.display()
                )
            }
        } else if !app.search_query.is_empty() {
            format!("No cards match \"{}\". Press Esc to clear.", app.search_query)
        } else if app.needs_me_only {
            "No cards need you right now. Press f or Esc to show all.".to_string()
        } else {
            "No cards in this view.".to_string()
        };
        let para = Paragraph::new(msg)
            .style(Style::default().fg(Color::DarkGray))
            .wrap(Wrap { trim: true });
        frame.render_widget(para, area);
        return;
    }

    // Row height: selected card uses 2 lines (title + metadata), everything else uses 1 line.
    let row_height = |idx: usize| -> usize {
        if idx == app.selected_row && matches!(app.rows.get(idx), Some(ListRow::Card { .. })) {
            2
        } else {
            1
        }
    };

    // Determine the first visible row so that `selected_row` is guaranteed to fit in `height`.
    let selected = app.selected_row.min(app.rows.len().saturating_sub(1));
    let mut start = 0usize;
    let mut lines_up_to_selected = 0usize;
    for i in 0..=selected {
        lines_up_to_selected += row_height(i);
    }
    while lines_up_to_selected > height && start < selected {
        lines_up_to_selected -= row_height(start);
        start += 1;
    }

    let is_board_view = app.current_view(store).map(|v| v.kind) == Some(ViewKind::Board);
    let mut rendered: Vec<Line> = Vec::with_capacity(height);

    for (idx, row) in app.rows.iter().enumerate().skip(start) {
        let h = row_height(idx);
        if rendered.len() + h > height {
            // If a 2-line selected card is at the very bottom with only 1 line left, render its
            // primary line rather than hiding it completely.
            if idx == selected && rendered.len() < height {
                if let ListRow::Card { board, card_id, .. } = row {
                    if let Some(stored) = store.get_card(board, card_id) {
                        rendered.push(format_card_primary_line(
                            stored,
                            width,
                            true,
                            None,
                        ));
                    }
                }
            }
            break;
        }

        let is_selected = idx == selected;
        match row {
            ListRow::GroupHeader {
                key,
                count,
                collapsed,
            } => {
                let arrow = if *collapsed { "▸" } else { "▾" };
                let label = format!("{arrow} {key} ({count})");
                let text = truncate_width(&label, width);
                let style = if is_selected {
                    Style::default()
                        .fg(Color::Black)
                        .bg(Color::Yellow)
                        .add_modifier(Modifier::BOLD)
                } else {
                    Style::default()
                        .fg(Color::Yellow)
                        .add_modifier(Modifier::BOLD)
                };
                rendered.push(Line::from(Span::styled(text, style)));
            }
            ListRow::Card { board, card_id, .. } => {
                if let Some(stored) = store.get_card(board, card_id) {
                    let context_suffix = if is_board_view && app.needs_me_only {
                        Some(stored.card.column.as_str())
                    } else if !is_board_view && store.locked_board().is_none() {
                        Some(board.as_str())
                    } else {
                        None
                    };
                    rendered.push(format_card_primary_line(
                        stored,
                        width,
                        is_selected,
                        context_suffix,
                    ));
                    if is_selected {
                        rendered.push(format_card_meta_line(
                            board,
                            stored,
                            width,
                            store.locked_board().is_some(),
                        ));
                    }
                }
            }
        }
    }

    frame.render_widget(Paragraph::new(rendered), area);
}

fn format_card_primary_line(
    stored: &StoredCard,
    width: usize,
    selected: bool,
    context_suffix: Option<&str>,
) -> Line<'static> {
    let bg = if selected {
        Color::Rgb(40, 48, 66)
    } else {
        Color::Reset
    };

    // 2-column status indicator: unread dot + open-decision diamond.
    let (marker, marker_style) = match (stored.unread, stored.has_open_decision) {
        (true, true) => (
            "●◆",
            Style::default()
                .fg(Color::Magenta)
                .bg(bg)
                .add_modifier(Modifier::BOLD),
        ),
        (true, false) => (
            "● ",
            Style::default()
                .fg(Color::Cyan)
                .bg(bg)
                .add_modifier(Modifier::BOLD),
        ),
        (false, true) => (
            "◆ ",
            Style::default()
                .fg(Color::Yellow)
                .bg(bg)
                .add_modifier(Modifier::BOLD),
        ),
        (false, false) => ("  ", Style::default().fg(Color::DarkGray).bg(bg)),
    };

    let progress = &stored.card.subtasks;
    let progress_suffix = if progress.total > 0 {
        format!(" [{}/{}]", progress.done, progress.total)
    } else {
        String::new()
    };

    let suffix = match context_suffix {
        Some(ctx) if !selected => format!("{progress_suffix} {ctx}"),
        _ => progress_suffix,
    };

    let prefix_w = UnicodeWidthStr::width(marker) + 1; // marker + space
    let suffix_w = UnicodeWidthStr::width(suffix.as_str());
    let title_budget = width.saturating_sub(prefix_w + suffix_w);

    let title_clean = single_line(&stored.card.title);
    let title_trunc = truncate_width(&title_clean, title_budget);
    let title_w = UnicodeWidthStr::width(title_trunc.as_str());
    let pad = width.saturating_sub(prefix_w + title_w + suffix_w);

    let title_style = if selected {
        Style::default()
            .fg(Color::White)
            .bg(bg)
            .add_modifier(Modifier::BOLD)
    } else if stored.unread {
        Style::default().fg(Color::White).bg(bg)
    } else {
        Style::default().fg(Color::Gray).bg(bg)
    };

    let suffix_style = Style::default().fg(Color::DarkGray).bg(bg);

    Line::from(vec![
        Span::styled(marker.to_string(), marker_style),
        Span::styled(" ".to_string(), Style::default().bg(bg)),
        Span::styled(title_trunc, title_style),
        Span::styled(" ".repeat(pad), Style::default().bg(bg)),
        Span::styled(suffix, suffix_style),
    ])
}

fn format_card_meta_line(
    board: &str,
    stored: &StoredCard,
    width: usize,
    is_locked: bool,
) -> Line<'static> {
    let bg = Color::Rgb(40, 48, 66);
    let loc = if is_locked {
        stored.card.column.clone()
    } else {
        format!("{board}/{}", stored.card.column)
    };
    let mut parts: Vec<String> = vec![loc, stored.card.id.clone()];
    if !stored.card.tags.is_empty() {
        let tags = stored
            .card
            .tags
            .iter()
            .map(|t| format!("#{t}"))
            .collect::<Vec<_>>()
            .join(" ");
        parts.push(tags);
    }
    if stored.has_open_decision {
        let count = stored.open_decision_count.max(stored.open_decisions.len());
        if count > 0 {
            parts.push(format!(
                "{count} decision{}",
                if count == 1 { "" } else { "s" }
            ));
        } else {
            parts.push("decision".to_string());
        }
    }
    if !stored.comments.is_empty() {
        parts.push(format!("{}c", stored.comments.len()));
    }
    if stored.archived {
        parts.push("archived".to_string());
    }

    let meta = format!("   {}", parts.join(" · "));
    let trunc = truncate_width(&meta, width);
    let used = UnicodeWidthStr::width(trunc.as_str());
    let pad = width.saturating_sub(used);

    Line::from(vec![
        Span::styled(trunc, Style::default().fg(Color::Cyan).bg(bg)),
        Span::styled(" ".repeat(pad), Style::default().bg(bg)),
    ])
}

fn render_decisions(frame: &mut Frame, area: Rect, app: &App, store: &BoardStore) {
    let height = area.height as usize;
    let width = area.width as usize;
    if height == 0 || width == 0 {
        return;
    }

    if app.rows.is_empty() {
        let msg = if store.boards.is_empty() {
            if let Some(slug) = store.locked_board() {
                format!(
                    "Board \"{slug}\" not found in {}.",
                    store.config.boards_dir.display()
                )
            } else {
                format!(
                    "No boards found in {}. Run `riftboard-sync boards host|join` or pass --dir.",
                    store.config.boards_dir.display()
                )
            }
        } else if !app.search_query.is_empty() {
            format!("No decisions match \"{}\". Press Esc to clear.", app.search_query)
        } else {
            "No open decisions. All caught up!".to_string()
        };
        let para = Paragraph::new(msg)
            .style(Style::default().fg(Color::DarkGray))
            .wrap(Wrap { trim: true });
        frame.render_widget(para, area);
        return;
    }

    // Split body vertically: dense 1-line upper list + lower selected decision detail pane.
    let max_list_h = if height >= 10 {
        (height / 3).max(3).min(height.saturating_sub(4))
    } else {
        (height / 2).max(1)
    };
    let list_h = app.rows.len().clamp(1, max_list_h) as u16;
    let panes = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(list_h), Constraint::Min(1)])
        .split(area);

    render_decisions_list(frame, panes[0], app, store);
    render_decision_detail(frame, panes[1], app, store);
}

fn render_decisions_list(frame: &mut Frame, area: Rect, app: &App, store: &BoardStore) {
    let height = area.height as usize;
    let width = area.width as usize;
    if height == 0 || width == 0 {
        return;
    }

    let selected = app.selected_row.min(app.rows.len().saturating_sub(1));
    let start = if selected >= height {
        selected + 1 - height
    } else {
        0
    };

    let mut rendered: Vec<Line> = Vec::with_capacity(height);
    for (idx, row) in app.rows.iter().enumerate().skip(start).take(height) {
        let is_selected = idx == selected;
        match row {
            ListRow::GroupHeader {
                key,
                count,
                collapsed,
            } => {
                let arrow = if *collapsed { "▸" } else { "▾" };
                let label = format!("{arrow} {key} ({count})");
                let text = truncate_width(&label, width);
                let style = if is_selected {
                    Style::default()
                        .fg(Color::Black)
                        .bg(Color::Yellow)
                        .add_modifier(Modifier::BOLD)
                } else {
                    Style::default()
                        .fg(Color::Yellow)
                        .add_modifier(Modifier::BOLD)
                };
                rendered.push(Line::from(Span::styled(text, style)));
            }
            ListRow::Card { board, card_id, .. } => {
                if let Some(stored) = store.get_card(board, card_id) {
                    rendered.push(format_decision_list_line(
                        board,
                        stored,
                        width,
                        is_selected,
                    ));
                }
            }
        }
    }

    frame.render_widget(Paragraph::new(rendered), area);
}

fn format_decision_list_line(
    board: &str,
    stored: &StoredCard,
    width: usize,
    selected: bool,
) -> Line<'static> {
    let bg = if selected {
        Color::Rgb(40, 48, 66)
    } else {
        Color::Reset
    };

    let pointer = if selected { "▸" } else { " " };
    let pointer_style = if selected {
        Style::default()
            .fg(Color::Cyan)
            .bg(bg)
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(Color::DarkGray).bg(bg)
    };

    let unread_dot = if stored.unread { "●" } else { " " };
    let unread_style = if stored.unread {
        Style::default()
            .fg(Color::Cyan)
            .bg(bg)
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(Color::DarkGray).bg(bg)
    };

    let suffix = match stored.open_decisions.first() {
        Some(dec) => match dec.recommended {
            Some(rec) => format!(" [rec: #{rec}]"),
            None if stored.open_decisions.len() > 1 => {
                format!(" [1/{}]", stored.open_decisions.len())
            }
            None => String::new(),
        },
        None => " [tag]".to_string(),
    };

    let id_prefix = format!("{board}/{} ", stored.card.id);
    let prefix_w = UnicodeWidthStr::width(pointer)
        + UnicodeWidthStr::width(unread_dot)
        + UnicodeWidthStr::width(id_prefix.as_str());
    let suffix_w = UnicodeWidthStr::width(suffix.as_str());

    let (id_display, title_budget) = if prefix_w + suffix_w + 6 <= width {
        (id_prefix, width.saturating_sub(prefix_w + suffix_w))
    } else {
        let short_budget = width.saturating_sub(suffix_w + 8).max(4);
        let short_id = format!("{} ", truncate_width(&format!("{board}/{}", stored.card.id), short_budget));
        let used = UnicodeWidthStr::width(pointer)
            + UnicodeWidthStr::width(unread_dot)
            + UnicodeWidthStr::width(short_id.as_str());
        (short_id, width.saturating_sub(used + suffix_w))
    };

    let title_clean = single_line(&stored.card.title);
    let title_trunc = truncate_width(&title_clean, title_budget);
    let used = UnicodeWidthStr::width(pointer)
        + UnicodeWidthStr::width(unread_dot)
        + UnicodeWidthStr::width(id_display.as_str())
        + UnicodeWidthStr::width(title_trunc.as_str())
        + suffix_w;
    let pad = width.saturating_sub(used);

    let id_style = if selected {
        Style::default().fg(Color::Cyan).bg(bg)
    } else {
        Style::default().fg(Color::DarkGray).bg(bg)
    };
    let title_style = if selected {
        Style::default()
            .fg(Color::White)
            .bg(bg)
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(Color::White).bg(bg)
    };
    let suffix_style = if stored.open_decisions.first().and_then(|d| d.recommended).is_some() {
        Style::default()
            .fg(Color::Green)
            .bg(bg)
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(Color::Yellow).bg(bg)
    };

    Line::from(vec![
        Span::styled(pointer.to_string(), pointer_style),
        Span::styled(unread_dot.to_string(), unread_style),
        Span::styled(id_display, id_style),
        Span::styled(title_trunc, title_style),
        Span::styled(" ".repeat(pad), Style::default().bg(bg)),
        Span::styled(suffix, suffix_style),
    ])
}

fn render_decision_detail(frame: &mut Frame, area: Rect, app: &App, store: &BoardStore) {
    let width = area.width as usize;
    if area.height == 0 || width == 0 {
        return;
    }

    let Some((board, card_id)) = app.selected_card() else {
        let para = Paragraph::new("Select a card to view its open decision.")
            .style(Style::default().fg(Color::DarkGray));
        frame.render_widget(para, area);
        return;
    };
    let Some(stored) = store.get_card(board, card_id) else {
        return;
    };

    let mut lines: Vec<Line> = Vec::new();
    let total_open = stored.open_decisions.len();

    if let Some(dec) = stored.open_decisions.first() {
        let slug_part = match dec.slug.as_deref() {
            Some(slug) => format!("Decision: {slug}"),
            None => "Decision".to_string(),
        };
        let multi_part = if total_open > 1 {
            format!(" (1/{total_open} open)")
        } else {
            String::new()
        };
        let header_core = format!("── {slug_part}{multi_part} ({board}/{card_id}) ");
        let header_w = UnicodeWidthStr::width(header_core.as_str());
        let header_line = if header_w < width {
            format!("{header_core}{}", "─".repeat(width - header_w))
        } else {
            truncate_width(&header_core, width)
        };
        lines.push(Line::from(Span::styled(
            header_line,
            Style::default()
                .fg(Color::Magenta)
                .add_modifier(Modifier::BOLD),
        )));

        if !dec.question.trim().is_empty() {
            lines.extend(render_markdown_wrapped_with_base(
                &dec.question,
                width,
                Style::default().fg(Color::White),
            ));
        } else {
            lines.push(Line::from(Span::styled(
                stored.card.title.clone(),
                Style::default()
                    .fg(Color::White)
                    .add_modifier(Modifier::BOLD),
            )));
        }

        for opt in &dec.options {
            let is_rec = dec.recommended == Some(opt.number);
            let badge = if is_rec {
                format!(" [{}★] ", opt.number)
            } else {
                format!(" [{} ] ", opt.number)
            };
            let badge_style = if is_rec {
                Style::default()
                    .fg(Color::Green)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(Color::Cyan)
            };
            let text_style = if is_rec {
                Style::default().fg(Color::Green)
            } else {
                Style::default().fg(Color::White)
            };
            let badge_w = UnicodeWidthStr::width(badge.as_str());
            let opt_w = width.saturating_sub(badge_w).max(1);
            let indent = " ".repeat(badge_w);
            let wrapped = render_inline_markdown_wrapped(&opt.text, opt_w, opt_w, text_style);
            for (li, opt_line) in wrapped.into_iter().enumerate() {
                let mut spans = Vec::with_capacity(opt_line.spans.len() + 1);
                if li == 0 {
                    spans.push(Span::styled(badge.clone(), badge_style));
                } else {
                    spans.push(Span::raw(indent.clone()));
                }
                spans.extend(opt_line.spans);
                lines.push(Line::from(spans));
            }
        }
    } else {
        // Fallback: card tagged `#owner-decision` without a structured `## Decision` block.
        let header_core = format!("── #owner-decision ({board}/{card_id}) ");
        let header_w = UnicodeWidthStr::width(header_core.as_str());
        let header_line = if header_w < width {
            format!("{header_core}{}", "─".repeat(width - header_w))
        } else {
            truncate_width(&header_core, width)
        };
        lines.push(Line::from(Span::styled(
            header_line,
            Style::default()
                .fg(Color::Yellow)
                .add_modifier(Modifier::BOLD),
        )));
        lines.push(Line::from(Span::styled(
            stored.card.title.clone(),
            Style::default()
                .fg(Color::White)
                .add_modifier(Modifier::BOLD),
        )));
        lines.push(Line::from(Span::styled(
            "No structured ## Decision block — press a for free-text answer or Enter for card.",
            Style::default().fg(Color::Cyan),
        )));
        if !stored.card.description.trim().is_empty() {
            lines.push(Line::raw(""));
            lines.extend(render_markdown_wrapped(&stored.card.description, width));
        }
    }

    let para = Paragraph::new(lines).wrap(Wrap { trim: false });
    frame.render_widget(para, area);
}

#[allow(clippy::too_many_arguments)]
fn render_detail(
    frame: &mut Frame,
    area: Rect,
    store: &BoardStore,
    board_slug: &str,
    card_id: &str,
    scroll: u16,
    focused_subtask: Option<usize>,
) {
    let Some(stored) = store.get_card(board_slug, card_id) else {
        let para = Paragraph::new("Card no longer exists.")
            .style(Style::default().fg(Color::DarkGray));
        frame.render_widget(para, area);
        return;
    };

    let mut lines: Vec<Line> = Vec::new();
    lines.push(Line::from(Span::styled(
        stored.card.title.clone(),
        Style::default()
            .fg(Color::White)
            .add_modifier(Modifier::BOLD),
    )));

    let mut meta_parts = vec![
        format!("board: {board_slug}"),
        format!("col: {}", stored.card.column),
        format!("id: {}", stored.card.id),
    ];
    if stored.card.subtasks.total > 0 {
        meta_parts.push(format!(
            "subtasks: {}/{}",
            stored.card.subtasks.done, stored.card.subtasks.total
        ));
    }
    if stored.archived {
        meta_parts.push("archived".to_string());
    }
    lines.push(Line::from(Span::styled(
        meta_parts.join(" · "),
        Style::default().fg(Color::Cyan),
    )));

    if !stored.card.tags.is_empty() {
        let tags = stored
            .card
            .tags
            .iter()
            .map(|t| format!("#{t}"))
            .collect::<Vec<_>>()
            .join(" ");
        lines.push(Line::from(Span::styled(
            tags,
            Style::default().fg(Color::Yellow),
        )));
    }

    let body_w = area.width.max(1) as usize;

    if !stored.open_decisions.is_empty() {
        lines.push(Line::raw(""));
        lines.push(Line::from(Span::styled(
            format!("Open decisions ({})", stored.open_decisions.len()),
            Style::default()
                .fg(Color::Magenta)
                .add_modifier(Modifier::BOLD),
        )));
        for d in &stored.open_decisions {
            let q_w = body_w.saturating_sub(4).max(1);
            let q_wrapped = render_inline_markdown_wrapped(
                &d.question,
                q_w,
                q_w,
                Style::default().fg(Color::Yellow),
            );
            for (li, ql) in q_wrapped.into_iter().enumerate() {
                let mut spans = Vec::with_capacity(ql.spans.len() + 1);
                if li == 0 {
                    spans.push(Span::styled("  ◆ ", Style::default().fg(Color::Yellow)));
                } else {
                    spans.push(Span::raw("    "));
                }
                spans.extend(ql.spans);
                lines.push(Line::from(spans));
            }
            for opt in &d.options {
                let prefix = format!("    [{}] ", opt.number);
                let prefix_w = UnicodeWidthStr::width(prefix.as_str());
                let opt_w = body_w.saturating_sub(prefix_w).max(1);
                let indent = " ".repeat(prefix_w);
                let opt_wrapped = render_inline_markdown_wrapped(
                    &opt.text,
                    opt_w,
                    opt_w,
                    Style::default().fg(Color::White),
                );
                for (li, ol) in opt_wrapped.into_iter().enumerate() {
                    let mut spans = Vec::with_capacity(ol.spans.len() + 1);
                    if li == 0 {
                        spans.push(Span::styled(prefix.clone(), Style::default().fg(Color::Cyan)));
                    } else {
                        spans.push(Span::raw(indent.clone()));
                    }
                    spans.extend(ol.spans);
                    lines.push(Line::from(spans));
                }
            }
        }
    }

    lines.push(Line::raw(""));
    if stored.card.description.trim().is_empty() {
        lines.push(Line::from(Span::styled(
            "(no description)",
            Style::default().fg(Color::DarkGray),
        )));
    } else {
        let subtasks = parse_subtasks(&stored.card.description);
        let focused_line = focused_subtask.and_then(|idx| subtasks.get(idx)).map(|s| s.line);
        if let Some(target_idx) = focused_line {
            let raw_lines: Vec<&str> = stored.card.description.lines().collect();
            if target_idx > 0 {
                let before = raw_lines[..target_idx].join("\n");
                if !before.trim().is_empty() {
                    lines.extend(render_markdown_wrapped(&before, body_w));
                }
            }
            if let Some(target_raw) = raw_lines.get(target_idx) {
                lines.extend(render_focused_subtask_line(target_raw, body_w));
            }
            if target_idx + 1 < raw_lines.len() {
                let after = raw_lines[target_idx + 1..].join("\n");
                if !after.trim().is_empty() {
                    lines.extend(render_markdown_wrapped(&after, body_w));
                }
            }
        } else {
            lines.extend(render_markdown_wrapped(&stored.card.description, body_w));
        }
    }

    if !stored.attachments.is_empty() {
        lines.push(Line::raw(""));
        lines.push(Line::from(Span::styled(
            format!("Attachments ({})", stored.attachments.len()),
            Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        )));
        for att in &stored.attachments {
            lines.push(Line::from(vec![
                Span::styled("  • ", Style::default().fg(Color::DarkGray)),
                Span::styled(att.clone(), Style::default().fg(Color::White)),
            ]));
        }
    }

    if !stored.comments.is_empty() {
        lines.push(Line::raw(""));
        lines.push(Line::from(Span::styled(
            format!("Comments ({})", stored.comments.len()),
            Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        )));
        let comment_w = body_w.saturating_sub(2).max(1);
        for c in &stored.comments {
            let header = match (c.author.is_empty(), c.ts.is_empty()) {
                (false, false) => format!("— {} · {}", c.author, c.ts),
                (false, true) => format!("— {}", c.author),
                (true, false) => format!("— {}", c.ts),
                (true, true) => "— comment".to_string(),
            };
            lines.push(Line::from(Span::styled(
                header,
                Style::default().fg(Color::Yellow),
            )));
            for cline in render_markdown_wrapped(&c.text, comment_w) {
                let mut spans = Vec::with_capacity(cline.spans.len() + 1);
                spans.push(Span::raw("  "));
                spans.extend(cline.spans);
                lines.push(Line::from(spans));
            }
        }
    }

    let para = Paragraph::new(lines)
        .wrap(Wrap { trim: false })
        .scroll((scroll, 0));
    frame.render_widget(para, area);
}
/// Split a markdown subtask line into its checkbox prefix (e.g. `"- [ ] "`) and inline body.
fn split_subtask_checkbox_prefix(line: &str) -> (&str, &str) {
    for marker in ["[ ] ", "[x] ", "[X] "] {
        if let Some(pos) = line.find(marker) {
            let split_at = pos + marker.len();
            return (&line[..split_at], &line[split_at..]);
        }
    }
    for marker in ["[ ]", "[x]", "[X]"] {
        if line.ends_with(marker) {
            return (line, "");
        }
    }
    ("", line)
}

/// Render a focused subtask line with clear `▸ ` highlight while preserving inline markdown.
fn render_focused_subtask_line(raw_line: &str, body_w: usize) -> Vec<Line<'static>> {
    let focus_bg = Color::Rgb(40, 48, 66);
    let marker_style = Style::default()
        .fg(Color::Yellow)
        .bg(focus_bg)
        .add_modifier(Modifier::BOLD);
    let text_style = Style::default()
        .fg(Color::White)
        .bg(focus_bg)
        .add_modifier(Modifier::BOLD);
    let (prefix, rest) = split_subtask_checkbox_prefix(raw_line);
    if rest.is_empty() {
        return vec![Line::from(vec![
            Span::styled("▸ ", marker_style),
            Span::styled(prefix.to_string(), text_style),
        ])];
    }
    let prefix_w = UnicodeWidthStr::width(prefix);
    let first_w = body_w.saturating_sub(2 + prefix_w).max(1);
    let rest_w = body_w.saturating_sub(2).max(1);
    let wrapped = render_inline_markdown_wrapped(rest, first_w, rest_w, text_style);
    wrapped
        .into_iter()
        .enumerate()
        .map(|(li, line)| {
            let mut spans = Vec::with_capacity(line.spans.len() + 2);
            if li == 0 {
                spans.push(Span::styled("▸ ", marker_style));
                if !prefix.is_empty() {
                    spans.push(Span::styled(prefix.to_string(), text_style));
                }
            } else {
                spans.push(Span::styled("  ", Style::default().bg(focus_bg)));
            }
            spans.extend(line.spans);
            Line::from(spans)
        })
        .collect()
}


fn render_footer(frame: &mut Frame, area: Rect, app: &App, store: &BoardStore) {
    let width = area.width as usize;
    let footer_bg = Style::default().bg(Color::Rgb(24, 24, 32));

    // 1. Inline single-line prompts (`a`, `c`, `t`, `n`).
    match &app.input_mode {
        InputMode::DecisionAnswer { buffer, .. } => {
            render_inline_prompt(frame, area, width, footer_bg, "Answer: ", buffer, " Enter:post · Esc:cancel");
            return;
        }
        InputMode::Comment { buffer, .. } => {
            render_inline_prompt(frame, area, width, footer_bg, "Comment: ", buffer, " Enter:post · Esc:cancel");
            return;
        }
        InputMode::EditTags { buffer, .. } => {
            render_inline_prompt(frame, area, width, footer_bg, "Tags: ", buffer, " Enter:save · Esc:cancel");
            return;
        }
        InputMode::NewCard { board, column, buffer } => {
            let prefix = format!("New ({board}/{column}): ");
            render_inline_prompt(frame, area, width, footer_bg, &prefix, buffer, " Enter:create · Esc:cancel");
            return;
        }
        InputMode::Normal | InputMode::Search => {}
    }

    // 2. Explicit `[y/N]` confirmation prompt when `confirm_decision = true`.
    if let Some(ref confirm) = app.pending_confirm {
        let prompt = match &confirm.answer {
            DecisionAnswerInput::Option { number, .. } => {
                format!("Post option {number}? [y/N]")
            }
            DecisionAnswerInput::FreeText(_) => "Post answer? [y/N]".to_string(),
        };
        let trunc = truncate_width(&prompt, width);
        let line = Line::from(Span::styled(
            trunc,
            Style::default()
                .fg(Color::Yellow)
                .add_modifier(Modifier::BOLD),
        ));
        frame.render_widget(Paragraph::new(line).style(footer_bg), area);
        return;
    }

    // 3. Active 10-second undo toast.
    if let Some(ref undo) = app.undo_state {
        let toast = format!("✓ {} · u:undo", undo.posted.summary());
        let trunc = truncate_width(&toast, width);
        let line = Line::from(Span::styled(
            trunc,
            Style::default()
                .fg(Color::Green)
                .add_modifier(Modifier::BOLD),
        ));
        frame.render_widget(Paragraph::new(line).style(footer_bg), area);
        return;
    }

    let badge = active_sync_badge(app, store);
    let right = app
        .status_message
        .as_deref()
        .or_else(|| badge.short_status())
        .unwrap_or("");

    let right_w = UnicodeWidthStr::width(right);
    let right_reserved = if right.is_empty() { 0 } else { right_w + 1 };
    let hints_budget = width.saturating_sub(right_reserved);

    let right_style = if app.status_message.is_some() {
        Style::default().fg(Color::Yellow)
    } else {
        sync_badge_style(&badge)
    };

    let list_normal_filter_view = matches!(
        (&app.overlay, &app.screen, &app.input_mode),
        (Overlay::None, Screen::List, InputMode::Normal)
    ) && !app.is_decisions_view(store);

    let line = if list_normal_filter_view {
        let (f_label, f_style, rest) = if app.needs_me_only {
            let rest = if store.tui_config.views.len() > 1 {
                " · Esc all · j/k · Tab view · n · c/m/x/t/e · / · ?"
            } else {
                " · Esc all · j/k · n new · c/m/x/t/e · / · ? help"
            };
            (
                "f:me ON".to_string(),
                Style::default()
                    .fg(Color::Black)
                    .bg(Color::Yellow)
                    .add_modifier(Modifier::BOLD),
                rest,
            )
        } else {
            let rest = match app.current_view(store).map(|v| v.kind) {
                Some(ViewKind::Board) => " · j/k · h/l col · n · c/m/x/t/e · / · ?",
                _ => " · j/k · Tab view · n · c/m/x/t/e · / · ?",
            };
            if app.needs_me_count > 0 {
                (
                    format!("f:me({})", app.needs_me_count),
                    Style::default()
                        .fg(Color::Yellow)
                        .add_modifier(Modifier::BOLD),
                    rest,
                )
            } else {
                (
                    "f:me".to_string(),
                    Style::default().fg(Color::DarkGray),
                    rest,
                )
            }
        };
        let f_trunc = truncate_width(&f_label, hints_budget);
        let f_w = UnicodeWidthStr::width(f_trunc.as_str());
        let rest_trunc = truncate_width(rest, hints_budget.saturating_sub(f_w));
        let rest_w = UnicodeWidthStr::width(rest_trunc.as_str());
        let pad = width.saturating_sub(f_w + rest_w + right_w);
        Line::from(vec![
            Span::styled(f_trunc, f_style),
            Span::styled(rest_trunc, Style::default().fg(Color::DarkGray)),
            Span::raw(" ".repeat(pad)),
            Span::styled(right.to_string(), right_style),
        ])
    } else {
        let hints: String = match (&app.overlay, &app.screen, &app.input_mode) {
            (Overlay::Help, _, _) => "Esc/? close".to_string(),
            (Overlay::BoardPicker { .. }, _, _) => {
                "j/k move · Enter select · Esc close".to_string()
            }
            (Overlay::ColumnPicker { .. }, _, _) => {
                "j/k/1-9 move · Enter select · Esc cancel".to_string()
            }
            (Overlay::None, Screen::Detail { .. }, _) => {
                "Space task · c/m/x/t/e · o link · Esc back · ? help".to_string()
            }
            (Overlay::None, Screen::List, InputMode::Search) => {
                "type to filter · Enter done · Esc clear".to_string()
            }
            (Overlay::None, Screen::List, InputMode::Normal) => decisions_footer_hints(app, store),
            (Overlay::None, Screen::List, _) => String::new(),
        };
        let hints_trunc = truncate_width(&hints, hints_budget);
        let hints_w = UnicodeWidthStr::width(hints_trunc.as_str());
        let pad = width.saturating_sub(hints_w + right_w);
        Line::from(vec![
            Span::styled(hints_trunc, Style::default().fg(Color::DarkGray)),
            Span::raw(" ".repeat(pad)),
            Span::styled(right.to_string(), right_style),
        ])
    };
    frame.render_widget(Paragraph::new(line).style(footer_bg), area);
}

fn decisions_footer_hints(app: &App, store: &BoardStore) -> String {
    let Some((board, card_id)) = app.selected_card() else {
        return "Tab:view · r:reload · ?:help · q:quit".to_string();
    };
    let Some(stored) = store.get_card(board, card_id) else {
        return "Tab:view · r:reload · ?:help · q:quit".to_string();
    };
    let Some(dec) = stored.open_decisions.first() else {
        return "a:custom · Enter:card · ?:help".to_string();
    };

    let mut parts: Vec<String> = Vec::new();
    if let Some(rec) = dec.recommended {
        parts.push(format!("y:accept #{rec}"));
    }
    if let (Some(first), Some(last)) = (dec.options.first(), dec.options.last()) {
        if first.number == last.number {
            parts.push(format!("{}:pick", first.number));
        } else {
            parts.push(format!("{}-{}:pick", first.number, last.number));
        }
    }
    parts.push("a:custom".to_string());
    parts.push("Enter:card".to_string());
    parts.push("?:help".to_string());
    parts.join(" · ")
}

/// Keep the trailing characters of `s` that fit within `max_width` display columns (for inline input).
fn tail_width(s: &str, max_width: usize) -> String {
    if max_width == 0 {
        return String::new();
    }
    if UnicodeWidthStr::width(s) <= max_width {
        return s.to_string();
    }
    let mut chars: Vec<char> = Vec::new();
    let mut used = 0usize;
    for ch in s.chars().rev() {
        let w = UnicodeWidthChar::width(ch).unwrap_or(0);
        if used + w > max_width {
            break;
        }
        chars.push(ch);
        used += w;
    }
    chars.reverse();
    chars.into_iter().collect()
}

fn centered_rect(area: Rect, max_w: u16, max_h: u16) -> Rect {
    let w = area.width.min(max_w).max(area.width.min(20));
    let h = area.height.min(max_h).max(area.height.min(6));
    let x = area.x + area.width.saturating_sub(w) / 2;
    let y = area.y + area.height.saturating_sub(h) / 2;
    Rect::new(x, y, w, h)
}

fn render_inline_prompt(
    frame: &mut Frame,
    area: Rect,
    width: usize,
    footer_bg: Style,
    prefix: &str,
    buffer: &str,
    hint: &str,
) {
    let cursor = "█";
    let hint_w = UnicodeWidthStr::width(hint);
    let prefix_w = UnicodeWidthStr::width(prefix);
    let cursor_w = UnicodeWidthStr::width(cursor);

    let show_hint = width > prefix_w + cursor_w + hint_w + 8;
    let reserved = prefix_w + cursor_w + if show_hint { hint_w } else { 0 };
    let buf_budget = width.saturating_sub(reserved);
    let visible_buf = tail_width(buffer, buf_budget);
    let buf_w = UnicodeWidthStr::width(visible_buf.as_str());
    let pad = width.saturating_sub(
        prefix_w + buf_w + cursor_w + if show_hint { hint_w } else { 0 },
    );

    let mut spans = vec![
        Span::styled(
            prefix.to_string(),
            Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(visible_buf, Style::default().fg(Color::White)),
        Span::styled(cursor, Style::default().fg(Color::Yellow)),
        Span::raw(" ".repeat(pad)),
    ];
    if show_hint {
        spans.push(Span::styled(hint.to_string(), Style::default().fg(Color::DarkGray)));
    }
    frame.render_widget(Paragraph::new(Line::from(spans)).style(footer_bg), area);
}

fn render_help_overlay(frame: &mut Frame, area: Rect, locked_board: bool) {
    let popup = centered_rect(area, 62, 24);
    frame.render_widget(Clear, popup);

    let nav_line = if locked_board {
        "h/l  /      Column / fold · search"
    } else {
        "h/l  b  /   Column / fold · switch board · search"
    };
    let lines = vec![
        Line::from("Tab/S-Tab   Next/prev view (or subtask in Detail)"),
        Line::from("1..9        Jump tab (or option in Dec / col in m)"),
        Line::from("j/k  g/G    Move / scroll · top / bottom"),
        Line::from(nav_line),
        Line::from("f           Toggle Needs me (!done: rev/dec/owner)"),
        Line::from("Enter Esc   Open card / toggle group · back/cancel"),
        Line::from("y           Accept recommended decision (Dec)"),
        Line::from("a           Custom decision answer (Dec)"),
        Line::from("u           Undo last decision answer (10s)"),
        Line::from("c / t / x   Comment · edit tags · toggle done"),
        Line::from("[ / ]  m    Move col left/right · column picker"),
        Line::from("Space       Toggle focused subtask (Detail)"),
        Line::from("n           New card in current board (List)"),
        Line::from("o / O       Copy card link (OSC 52) · open browser"),
        Line::from("e / E       Edit card.md · edit tui.toml ($EDITOR)"),
        Line::from("r  ?  q     Reload · toggle help · quit"),
    ];

    let block = Block::default()
        .title(" riftboard-tui keys ")
        .borders(Borders::ALL)
        .border_style(Style::default().fg(Color::Cyan));
    let para = Paragraph::new(lines).block(block).wrap(Wrap { trim: false });
    frame.render_widget(para, popup);
}

fn render_column_picker_overlay(
    frame: &mut Frame,
    area: Rect,
    store: &BoardStore,
    board_slug: &str,
    card_id: &str,
    selected: usize,
) {
    let cols: Vec<String> = store
        .boards
        .get(board_slug)
        .map(|b| b.columns.clone())
        .unwrap_or_default();
    let current_col = store
        .get_card(board_slug, card_id)
        .map(|s| s.card.column.as_str());
    let max_h = (cols.len() as u16 + 4).clamp(6, 18);
    let popup = centered_rect(area, 48, max_h);
    frame.render_widget(Clear, popup);

    let inner_w = popup.width.saturating_sub(2) as usize;
    let mut lines: Vec<Line> = Vec::new();
    if cols.is_empty() {
        lines.push(Line::from(Span::styled(
            "No columns defined.",
            Style::default().fg(Color::DarkGray),
        )));
    } else {
        for (i, col) in cols.iter().enumerate() {
            let active_mark = if current_col == Some(col.as_str()) {
                "*"
            } else {
                " "
            };
            let num_prefix = if i < 9 {
                format!("{}. ", i + 1)
            } else {
                "   ".to_string()
            };
            let label = format!("{active_mark} {num_prefix}{col}");
            let trunc = truncate_width(&label, inner_w);
            let used = UnicodeWidthStr::width(trunc.as_str());
            let pad = inner_w.saturating_sub(used);
            let is_sel = i == selected;
            let style = if is_sel {
                Style::default()
                    .fg(Color::Black)
                    .bg(Color::Cyan)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(Color::White)
            };
            lines.push(Line::from(vec![
                Span::styled(trunc, style),
                Span::styled(" ".repeat(pad), style),
            ]));
        }
    }

    let block = Block::default()
        .title(" Move to column ")
        .borders(Borders::ALL)
        .border_style(Style::default().fg(Color::Cyan));
    let para = Paragraph::new(lines).block(block);
    frame.render_widget(para, popup);
}

fn render_board_picker_overlay(
    frame: &mut Frame,
    area: Rect,
    app: &App,
    store: &BoardStore,
    selected: usize,
) {
    let slugs = store.board_slugs();
    let max_h = (slugs.len() as u16 + 4).clamp(6, 18);
    let popup = centered_rect(area, 54, max_h);
    frame.render_widget(Clear, popup);

    let inner_w = popup.width.saturating_sub(2) as usize;
    let mut lines: Vec<Line> = Vec::new();
    if slugs.is_empty() {
        lines.push(Line::from(Span::styled(
            "No boards discovered.",
            Style::default().fg(Color::DarkGray),
        )));
    } else {
        for (i, slug) in slugs.iter().enumerate() {
            let Some(board) = store.boards.get(slug) else {
                continue;
            };
            let badge = store.board_sync_badge(slug);
            let badge_s = badge.label();
            let active_mark = if app.active_board.as_deref() == Some(slug.as_str()) {
                "*"
            } else {
                " "
            };
            let right = format!(" {}c {badge_s}", board.cards.len());
            let right_w = UnicodeWidthStr::width(right.as_str());
            let left_budget = inner_w.saturating_sub(right_w);
            let left_raw = format!("{active_mark} {slug}");
            let left = truncate_width(&left_raw, left_budget);
            let left_w = UnicodeWidthStr::width(left.as_str());
            let pad = inner_w.saturating_sub(left_w + right_w);

            let is_sel = i == selected;
            let row_style = if is_sel {
                Style::default()
                    .fg(Color::Black)
                    .bg(Color::Cyan)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(Color::White)
            };
            let badge_style = if is_sel {
                row_style
            } else {
                sync_badge_style(&badge)
            };

            lines.push(Line::from(vec![
                Span::styled(left, row_style),
                Span::styled(" ".repeat(pad), row_style),
                Span::styled(right, badge_style),
            ]));
        }
    }

    let block = Block::default()
        .title(" Switch board ")
        .borders(Borders::ALL)
        .border_style(Style::default().fg(Color::Cyan));
    let para = Paragraph::new(lines).block(block);
    frame.render_widget(para, popup);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::Path;
    use std::sync::atomic::{AtomicU64, Ordering};

    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    use crate::config::ResolvedConfig;

    static UI_TEST_DIR_COUNTER: AtomicU64 = AtomicU64::new(1);

    fn temp_dir(label: &str) -> std::path::PathBuf {
        let n = UI_TEST_DIR_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "riftboard-tui-ui-{label}-{}-{n}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_file(path: &Path, content: &str) {
        if let Some(p) = path.parent() {
            fs::create_dir_all(p).unwrap();
        }
        fs::write(path, content).unwrap();
    }

    fn seed_fixture(root: &Path) -> BoardStore {
        let boards_dir = root.join("boards");
        let b1 = boards_dir.join("alpha");
        write_file(&b1.join("board.md"), "# Alpha\n\n- Todo\n- Doing\n- Done\n");
        write_file(
            &b1.join("tickets/tk_001/card.md"),
            "# Ship narrow pane TUI 🚀 日本語タイトルがとても長い場合の切り詰めテスト\n\n- [x] store\n- [ ] ui\n\n## Decision\nReady to merge?\n\n1. Yes (recommended)\n2. Wait\n",
        );
        write_file(
            &b1.join("tickets/tk_001/row.toml"),
            "column = \"Doing\"\nposition = 0\ntag-tui = true\ntag-mvp = true\n",
        );
        write_file(
            &b1.join("tickets/tk_001/comments/2026-04-01T10-00-00Z__alice.md"),
            "Looks great!\n",
        );

        let b2 = boards_dir.join("beta");
        write_file(&b2.join("board.md"), "# Beta\n\n- Todo\n- Done\n");
        write_file(&b2.join("tickets/tk_002/card.md"), "# Second board card\n\nBody text.\n");
        write_file(&b2.join("tickets/tk_002/row.toml"), "column = \"Todo\"\nposition = 0\n");

        let cfg = ResolvedConfig {
            boards_dir,
            author: Some("tester".to_string()),
            web_url: "https://example.test/".to_string(),
            config_path: root.join("config/config.toml"),
            riftboard_config_dir: root.join("config"),
            seen_path: root.join("config/seen.json"),
            tui_config_path: root.join("config/tui.toml"),
            riftpipe_config_dir: root.join("riftpipe"),
            initial_board: Some("alpha".to_string()),
            locked_board: None,
            initial_view: Some("board".to_string()),
        };
        BoardStore::load(cfg)
    }

    fn render_to_string(app: &App, store: &BoardStore, w: u16, h: u16) -> String {
        let backend = TestBackend::new(w, h);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal
            .draw(|f| render(f, app, store))
            .expect("draw succeeds");
        let buf = terminal.backend().buffer();
        let mut out = String::new();
        for y in 0..h {
            for x in 0..w {
                out.push_str(buf[(x, y)].symbol());
            }
            out.push('\n');
        }
        out
    }

    #[test]
    fn truncate_width_handles_multibyte_and_wide_chars() {
        assert_eq!(truncate_width("hello", 10), "hello");
        assert_eq!(truncate_width("hello world", 6), "hello…");
        assert_eq!(truncate_width("日本語テスト", 5), "日本…");
        assert_eq!(truncate_width("🚀✨🎉", 3), "🚀…");
        assert_eq!(truncate_width("abc", 1), "…");
        assert_eq!(truncate_width("abc", 0), "");
    }

    #[test]
    fn renders_narrow_64x24_and_80x40_without_panic() {
        let root = temp_dir("narrow");
        let store = seed_fixture(&root);
        let mut app = App::new(&store);

        // Move to Doing column where tk_001 lives.
        app.handle_key(KeyEvent::new(KeyCode::Char('l'), KeyModifiers::NONE), &store);

        let frame_64 = render_to_string(&app, &store, 64, 24);
        let first_line = frame_64.lines().next().unwrap_or("");
        assert!(!first_line.contains("Board"), "single-view mode should collapse view-tab bar:\n{frame_64}");
        assert!(first_line.contains("alpha"), "single-line header should show board slug:\n{frame_64}");
        assert!(first_line.contains("Doing(1)"), "single-line header should show Doing(1):\n{frame_64}");
        assert!(frame_64.contains("f:me(1)"), "footer should show f:me(1) count hint:\n{frame_64}");
        assert!(frame_64.contains("tk_001"), "selected 2-line card should show id:\n{frame_64}");
        assert!(frame_64.contains("1 decision"), "selected meta should show open decision:\n{frame_64}");

        // Toggle `f` to activate Needs me filter and verify header pill + footer badge.
        app.handle_key(KeyEvent::new(KeyCode::Char('f'), KeyModifiers::NONE), &store);
        let me_frame_64 = render_to_string(&app, &store, 64, 24);
        let me_first_line = me_frame_64.lines().next().unwrap_or("");
        assert!(me_first_line.contains("Needs me (1)"), "needs-me header pill:\n{me_frame_64}");
        assert!(me_frame_64.contains("f:me ON"), "needs-me active footer:\n{me_frame_64}");
        app.handle_key(KeyEvent::new(KeyCode::Char('f'), KeyModifiers::NONE), &store);
        let frame_80 = render_to_string(&app, &store, 80, 40);
        assert!(frame_80.contains("Ship narrow pane TUI"));
        assert!(frame_80.contains("#tui"));

        // Open detail view.
        app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), &store);
        let detail_64 = render_to_string(&app, &store, 64, 24);
        assert!(detail_64.contains("Open decisions (1)"), "detail should render decisions:\n{detail_64}");
        assert!(detail_64.contains("Ready to merge?"));
        assert!(detail_64.contains("Comments (1)"));
        let detail_80 = render_to_string(&app, &store, 80, 40);
        assert!(detail_80.contains("Looks great!"));
        for _ in 0..3 {
            app.handle_key(KeyEvent::new(KeyCode::Char('j'), KeyModifiers::NONE), &store);
        }
        let detail_64_scrolled = render_to_string(&app, &store, 64, 24);
        assert!(detail_64_scrolled.contains("Looks great!"));

        // Open help overlay.
        app.handle_key(KeyEvent::new(KeyCode::Char('?'), KeyModifiers::NONE), &store);
        let help_64 = render_to_string(&app, &store, 64, 24);
        assert!(help_64.contains("riftboard-tui keys"), "help overlay should render:\n{help_64}");

        // Close help, back to list, open board picker.
        app.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE), &store);
        app.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE), &store);
        app.handle_key(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::NONE), &store);
        let picker_64 = render_to_string(&app, &store, 64, 24);
        assert!(picker_64.contains("Switch board"), "board picker should render:\n{picker_64}");
        assert!(picker_64.contains("alpha"));
        assert!(picker_64.contains("beta"));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn renders_empty_store_and_search_bar() {
        let root = temp_dir("empty");
        let cfg = ResolvedConfig {
            boards_dir: root.join("missing"),
            author: None,
            web_url: "https://example.test/".to_string(),
            config_path: root.join("config/config.toml"),
            riftboard_config_dir: root.join("config"),
            seen_path: root.join("config/seen.json"),
            tui_config_path: root.join("config/tui.toml"),
            riftpipe_config_dir: root.join("riftpipe"),
            initial_board: None,
            locked_board: None,
            initial_view: None,
        };
        let store = BoardStore::load(cfg);
        let mut app = App::new(&store);

        let empty_frame = render_to_string(&app, &store, 64, 24);
        assert!(empty_frame.contains("No boards found"));

        app.handle_key(KeyEvent::new(KeyCode::Char('/'), KeyModifiers::NONE), &store);
        app.handle_key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE), &store);
        let search_frame = render_to_string(&app, &store, 64, 24);
        assert!(search_frame.contains("/ x▏"));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn renders_decisions_split_layout_fallback_confirm_answer_and_undo() {
        let root = temp_dir("decisions");
        let boards_dir = root.join("boards");
        let alpha = boards_dir.join("alpha");
        write_file(
            &alpha.join("board.md"),
            "# Alpha\n\n- Todo\n- Doing\n- Done\n",
        );

        // Card with 2 open decisions (tests `(1/2 open)` + recommended highlight)
        write_file(
            &alpha.join("tickets/tk_multi/card.md"),
            "# TUI architecture\n\n## Decision: stack\nWhich stack should we pick?\n1. Rust ratatui (recommended)\n2. Deno TUI\n\n## Decision: theme\nLight or dark?\n1. Dark\n2. Light\n",
        );
        write_file(
            &alpha.join("tickets/tk_multi/row.toml"),
            "column = \"Doing\"\nposition = 10\ntag-owner-decision = true\n",
        );

        // Card with `#owner-decision` fallback (no structured `## Decision` block)
        write_file(
            &alpha.join("tickets/tk_fb/card.md"),
            "# Fallback review\n\nNeed a quick yes/no on shipping Friday.\n",
        );
        write_file(
            &alpha.join("tickets/tk_fb/row.toml"),
            "column = \"Todo\"\nposition = 20\ntag-owner-decision = true\n",
        );

        let tui_toml = root.join("config/tui.toml");
        write_file(
            &tui_toml,
            "default_view = \"decisions\"\nconfirm_decision = true\n\n\
             [[view]]\nid = \"decisions\"\nname = \"Dec\"\nkind = \"decisions\"\nany_tags = [\"owner-decision\"]\ndone = false\nsort = \"updated\"\ndesc = true\n\n\
             [[view]]\nid = \"board\"\nname = \"Board\"\nkind = \"board\"\nsort = \"board\"\ngroup_by = \"column\"\n",
        );

        let cfg = ResolvedConfig {
            boards_dir,
            author: Some("tester".to_string()),
            web_url: "https://example.test/".to_string(),
            config_path: root.join("config/config.toml"),
            riftboard_config_dir: root.join("config"),
            seen_path: root.join("config/seen.json"),
            tui_config_path: tui_toml,
            riftpipe_config_dir: root.join("riftpipe"),
            initial_board: None,
            locked_board: None,
            initial_view: Some("decisions".to_string()),
        };
        let mut store = BoardStore::load(cfg);
        let mut app = App::new(&store);

        // Select tk_multi
        let multi_idx = app
            .rows
            .iter()
            .position(|r| matches!(r, ListRow::Card { card_id, .. } if card_id == "tk_multi"))
            .unwrap();
        app.selected_row = multi_idx;

        let frame_64 = render_to_string(&app, &store, 64, 24);
        assert!(frame_64.contains("Dec · 2 waiting"), "context bar:\n{frame_64}");
        assert!(frame_64.contains("[rec: #1]"), "upper list rec badge:\n{frame_64}");
        assert!(frame_64.contains("Decision: stack (1/2 open)"), "multi-open header:\n{frame_64}");
        assert!(frame_64.contains("[1★]"), "recommended option star:\n{frame_64}");
        assert!(frame_64.contains("y:accept #1 · 1-2:pick · a:custom"), "footer hints:\n{frame_64}");

        // Confirm prompt when confirm_decision = true
        app.handle_key(KeyEvent::new(KeyCode::Char('y'), KeyModifiers::NONE), &store);
        let confirm_frame = render_to_string(&app, &store, 64, 24);
        assert!(confirm_frame.contains("Post option 1? [y/N]"), "confirm prompt:\n{confirm_frame}");
        app.handle_key(KeyEvent::new(KeyCode::Char('n'), KeyModifiers::NONE), &store);

        // Inline free-text answer prompt
        app.handle_key(KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE), &store);
        app.handle_key(KeyEvent::new(KeyCode::Char('o'), KeyModifiers::NONE), &store);
        app.handle_key(KeyEvent::new(KeyCode::Char('k'), KeyModifiers::NONE), &store);
        let answer_frame = render_to_string(&app, &store, 64, 24);
        assert!(answer_frame.contains("Answer: ok█"), "inline answer prompt:\n{answer_frame}");
        app.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE), &store);

        // Fallback card rendering
        let fb_idx = app
            .rows
            .iter()
            .position(|r| matches!(r, ListRow::Card { card_id, .. } if card_id == "tk_fb"))
            .unwrap();
        app.selected_row = fb_idx;
        let fb_frame = render_to_string(&app, &store, 80, 24);
        assert!(fb_frame.contains("#owner-decision (alpha/tk_fb)"), "fallback header:\n{fb_frame}");
        assert!(fb_frame.contains("a:custom · Enter:card · ?:help"), "fallback footer:\n{fb_frame}");

        // Undo toast rendering
        let posted = store
            .answer_decision(
                "alpha",
                "tk_multi",
                Some("stack"),
                &DecisionAnswerInput::Option {
                    number: 1,
                    label: "Rust ratatui (recommended)".to_string(),
                },
            )
            .unwrap();
        app.record_posted_decision(posted, std::time::Instant::now());
        let undo_frame = render_to_string(&app, &store, 64, 24);
        assert!(undo_frame.contains("u:undo"), "undo toast:\n{undo_frame}");

        // Help overlay documents Decisions keys
        app.handle_key(KeyEvent::new(KeyCode::Char('?'), KeyModifiers::NONE), &store);
        let help_frame = render_to_string(&app, &store, 64, 24);
        assert!(help_frame.contains("Accept recommended decision"), "help overlay:\n{help_frame}");
        assert!(help_frame.contains("Undo last decision answer"), "help overlay undo:\n{help_frame}");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn renders_phase3_actions_prompts_column_picker_and_subtask_focus() {
        let root = temp_dir("phase3-ui");
        let boards_dir = root.join("boards");
        let alpha = boards_dir.join("alpha");
        write_file(
            &alpha.join("board.md"),
            "# Alpha\n\n- Todo\n- Doing\n- Done\n",
        );
        write_file(
            &alpha.join("tickets/tk_p3/card.md"),
            "# Phase 3 UI\n\nBody text.\n\n## Subtasks\n- [ ] First task\n- [x] Second task\n",
        );
        write_file(
            &alpha.join("tickets/tk_p3/row.toml"),
            "column = \"Todo\"\nposition = 10\ntag-tui = true\n",
        );

        let cfg = ResolvedConfig {
            boards_dir,
            author: Some("tester".to_string()),
            web_url: "https://example.test/".to_string(),
            config_path: root.join("config/config.toml"),
            riftboard_config_dir: root.join("config"),
            seen_path: root.join("config/seen.json"),
            tui_config_path: root.join("config/tui.toml"),
            riftpipe_config_dir: root.join("riftpipe"),
            initial_board: Some("alpha".to_string()),
            locked_board: None,
            initial_view: Some("board".to_string()),
        };
        let store = BoardStore::load(cfg);
        let mut app = App::new(&store);

        // Select tk_p3 in List view.
        let card_idx = app
            .rows
            .iter()
            .position(|r| matches!(r, ListRow::Card { card_id, .. } if card_id == "tk_p3"))
            .unwrap();
        app.selected_row = card_idx;

        // 1. Inline comment prompt (`c`) at 64x24 and 80x40.
        app.handle_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::NONE), &store);
        app.handle_key(KeyEvent::new(KeyCode::Char('h'), KeyModifiers::NONE), &store);
        app.handle_key(KeyEvent::new(KeyCode::Char('i'), KeyModifiers::NONE), &store);
        let comment_64 = render_to_string(&app, &store, 64, 24);
        assert!(comment_64.contains("Comment: hi"), "comment prompt 64x24:\n{comment_64}");
        let comment_80 = render_to_string(&app, &store, 80, 40);
        assert!(comment_80.contains("Comment: hi"), "comment prompt 80x40:\n{comment_80}");
        app.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE), &store);

        // 2. Inline tag prompt (`t`) prefilled with current tag.
        app.handle_key(KeyEvent::new(KeyCode::Char('t'), KeyModifiers::NONE), &store);
        let tag_64 = render_to_string(&app, &store, 64, 24);
        assert!(tag_64.contains("Tags: tui"), "tag prompt 64x24:\n{tag_64}");
        app.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE), &store);

        // 3. Inline new-card prompt (`n`).
        app.handle_key(KeyEvent::new(KeyCode::Char('n'), KeyModifiers::NONE), &store);
        app.handle_key(KeyEvent::new(KeyCode::Char('N'), KeyModifiers::NONE), &store);
        app.handle_key(KeyEvent::new(KeyCode::Char('e'), KeyModifiers::NONE), &store);
        app.handle_key(KeyEvent::new(KeyCode::Char('w'), KeyModifiers::NONE), &store);
        let new_64 = render_to_string(&app, &store, 64, 24);
        assert!(new_64.contains("New (alpha/Todo): New"), "new card prompt 64x24:\n{new_64}");
        app.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE), &store);

        // 4. Column picker overlay (`m`).
        app.handle_key(KeyEvent::new(KeyCode::Char('m'), KeyModifiers::NONE), &store);
        let picker_64 = render_to_string(&app, &store, 64, 24);
        assert!(picker_64.contains("Move to column"), "column picker 64x24:\n{picker_64}");
        assert!(picker_64.contains("Todo"));
        assert!(picker_64.contains("Doing"));
        assert!(picker_64.contains("Done"));
        let picker_80 = render_to_string(&app, &store, 80, 40);
        assert!(picker_80.contains("Move to column"), "column picker 80x40:\n{picker_80}");
        app.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE), &store);

        // 5. Detail view subtask focus + cycling (`Tab`) + footer hints.
        app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), &store);
        let detail_64 = render_to_string(&app, &store, 64, 24);
        assert!(detail_64.contains("▸ - [ ] First task"), "focused subtask 0:\n{detail_64}");
        assert!(detail_64.contains("Space task"), "detail footer hint:\n{detail_64}");
        app.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE), &store);
        let detail_80 = render_to_string(&app, &store, 80, 40);
        assert!(detail_80.contains("▸ - [x] Second task"), "focused subtask 1:\n{detail_80}");
        // 6. Help overlay documents Phase 3 keys at 64x24.
        app.handle_key(KeyEvent::new(KeyCode::Char('?'), KeyModifiers::NONE), &store);
        let help_64 = render_to_string(&app, &store, 64, 24);
        assert!(help_64.contains("Comment · edit tags · toggle done"), "help:\n{help_64}");
        assert!(help_64.contains("Copy card link (OSC 52)"), "help:\n{help_64}");
        assert!(help_64.contains("Edit card.md · edit tui.toml"), "help:\n{help_64}");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn renders_markdown_and_attachments_in_card_detail_and_decision_detail() {
        let root = std::env::temp_dir().join(format!(
            "riftboard-tui-ui-md-test-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        let boards_dir = root.join("boards");
        let alpha = boards_dir.join("alpha");

        write_file(
            &alpha.join("board.md"),
            "# Alpha\n\n- Todo\n- Doing\n- Done\n",
        );
        write_file(
            &alpha.join("tickets/tk_md/card.md"),
            concat!(
                "# Markdown Detail Card\n\n",
                "## Summary\n",
                "Ship **styled markdown** with `tui-markdown`.\n\n",
                "## Subtasks\n",
                "- [ ] Wire **bold** subtask\n",
                "- [x] Verify `inline` subtask\n\n",
                "## Decision: render-mode\n",
                "Pick **rich** or `plain` output.\n\n",
                "1. **(Recommended)** Use `tui-markdown` everywhere\n",
                "2. Keep plain text\n",
            ),
        );
        write_file(
            &alpha.join("tickets/tk_md/row.toml"),
            "column = \"Todo\"\nposition = 1\ntag-owner-decision = true\n",
        );
        write_file(
            &alpha.join("tickets/tk_md/attachments/design-notes.md"),
            "# Design\n",
        );
        write_file(
            &alpha.join("tickets/tk_md/attachments/.hidden"),
            "skip me\n",
        );
        write_file(
            &alpha.join("tickets/tk_md/comments/2026-12-21T10-00-00.000Z__alice.md"),
            "Looks **great** with `markdown`!\n",
        );

        let tui_toml = root.join("config/tui.toml");
        write_file(
            &tui_toml,
            "default_view = \"board\"\n\n\
             [[view]]\nid = \"decisions\"\nname = \"Dec\"\nkind = \"decisions\"\nany_tags = [\"owner-decision\"]\ndone = false\nsort = \"updated\"\ndesc = true\n\n\
             [[view]]\nid = \"board\"\nname = \"Board\"\nkind = \"board\"\nsort = \"board\"\ngroup_by = \"column\"\n",
        );

        let cfg = ResolvedConfig {
            boards_dir,
            author: Some("tester".to_string()),
            web_url: "https://example.test/".to_string(),
            config_path: root.join("config/config.toml"),
            riftboard_config_dir: root.join("config"),
            seen_path: root.join("config/seen.json"),
            tui_config_path: tui_toml,
            riftpipe_config_dir: root.join("riftpipe"),
            initial_board: Some("alpha".to_string()),
            locked_board: None,
            initial_view: Some("board".to_string()),
        };
        let store = BoardStore::load(cfg);
        let mut app = App::new(&store);

        // 1. Card detail view renders markdown, attachments (excluding hidden), comments, and preserves subtask focus.
        let card_idx = app
            .rows
            .iter()
            .position(|r| matches!(r, ListRow::Card { card_id, .. } if card_id == "tk_md"))
            .unwrap();
        app.selected_row = card_idx;
        app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), &store);
        let detail = render_to_string(&app, &store, 80, 40);
        assert!(detail.contains("styled markdown"), "expected rendered bold text:\n{detail}");
        assert!(!detail.contains("**styled markdown**"), "raw ** should be stripped:\n{detail}");
        assert!(!detail.contains("`tui-markdown`"), "raw backticks should be stripped:\n{detail}");
        assert!(detail.contains("▸ - [ ] Wire bold subtask"), "focused subtask preserved:\n{detail}");
        assert!(detail.contains("Attachments (1)"), "attachments header:\n{detail}");
        assert!(detail.contains("design-notes.md"), "visible attachment listed:\n{detail}");
        assert!(!detail.contains(".hidden"), "hidden attachment excluded:\n{detail}");
        assert!(detail.contains("Looks great with markdown!"), "comment markdown rendered:\n{detail}");

        // 2. Inline Decisions split view renders markdown in question and options.
        app.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE), &store);
        app.handle_key(KeyEvent::new(KeyCode::Char('1'), KeyModifiers::NONE), &store);
        let dec = render_to_string(&app, &store, 80, 40);
        assert!(dec.contains("Pick rich or plain output."), "question markdown rendered:\n{dec}");
        assert!(dec.contains("Use tui-markdown everywhere"), "option markdown rendered:\n{dec}");
        assert!(!dec.contains("**rich**") && !dec.contains("`plain`"), "raw markdown stripped:\n{dec}");

        let _ = fs::remove_dir_all(&root);
    }
}
