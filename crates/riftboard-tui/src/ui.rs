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
use riftboard_core::views::ViewKind;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::app::{App, InputMode, ListRow, Overlay, Screen};
use crate::store::{BoardStore, StoredCard, SyncBadge};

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
fn single_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Render the entire TUI frame.
pub fn render(frame: &mut Frame, app: &App, store: &BoardStore) {
    let area = frame.area();
    if area.width == 0 || area.height == 0 {
        return;
    }

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1), // header
            Constraint::Length(1), // context / search bar
            Constraint::Min(1),    // body
            Constraint::Length(1), // footer
        ])
        .split(area);

    render_header(frame, chunks[0], app, store);
    render_context_bar(frame, chunks[1], app, store);

    match &app.screen {
        Screen::List => render_list(frame, chunks[2], app, store),
        Screen::Detail {
            board,
            card_id,
            scroll,
        } => render_detail(frame, chunks[2], store, board, card_id, *scroll),
    }

    render_footer(frame, chunks[3], app, store);

    match app.overlay {
        Overlay::None => {}
        Overlay::Help => render_help_overlay(frame, area),
        Overlay::BoardPicker { selected } => {
            render_board_picker_overlay(frame, area, app, store, selected)
        }
    }
}

fn sync_badge_style(badge: &SyncBadge) -> Style {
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

fn render_context_bar(frame: &mut Frame, area: Rect, app: &App, store: &BoardStore) {
    let width = area.width as usize;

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
        let count_hint = format!(" ({})", app.visible_card_count());
        let query_budget = width.saturating_sub(
            UnicodeWidthStr::width(prefix)
                + UnicodeWidthStr::width(cursor)
                + UnicodeWidthStr::width(count_hint.as_str())
                + 1,
        );
        let q = truncate_width(&app.search_query, query_budget);
        let line = Line::from(vec![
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
        ]);
        frame.render_widget(Paragraph::new(line), area);
        return;
    }

    if let Screen::Detail {
        ref board,
        ref card_id,
        ..
    } = app.screen
    {
        let text = format!("← {board} / {card_id}");
        let line = Line::from(Span::styled(
            truncate_width(&text, width),
            Style::default().fg(Color::Cyan),
        ));
        frame.render_widget(Paragraph::new(line), area);
        return;
    }

    // Board view: show board slug + column pills with counts.
    if app.current_view(store).map(|v| v.kind) == Some(ViewKind::Board) {
        let Some(slug) = app.active_board.as_deref() else {
            let line = Line::from(Span::styled(
                truncate_width("No boards found", width),
                Style::default().fg(Color::DarkGray),
            ));
            frame.render_widget(Paragraph::new(line), area);
            return;
        };
        let cols = app.active_board_columns(store);
        let board = store.boards.get(slug);

        let mut spans: Vec<Span> = Vec::new();
        let board_prefix = format!("{slug} ");
        let mut used = UnicodeWidthStr::width(board_prefix.as_str());
        spans.push(Span::styled(
            board_prefix,
            Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        ));

        for (i, col) in cols.iter().enumerate() {
            let count = board
                .map(|b| b.cards.values().filter(|c| c.card.column == *col).count())
                .unwrap_or(0);
            let pill = format!(" {col}({count}) ");
            let pill_w = UnicodeWidthStr::width(pill.as_str());
            if used + pill_w > width {
                let rem = width.saturating_sub(used);
                if rem >= 3 {
                    spans.push(Span::styled(
                        truncate_width(&pill, rem),
                        Style::default().fg(Color::DarkGray),
                    ));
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
            if used < width {
                spans.push(Span::raw(" "));
                used += 1;
            }
        }
        frame.render_widget(Paragraph::new(Line::from(spans)), area);
        return;
    }

    // Default saved view summary bar.
    let view_name = app
        .current_view(store)
        .map(|v| v.name.as_str())
        .unwrap_or("Cards");
    let total_boards = store.boards.len();
    let visible = app.visible_card_count();
    let summary = format!(
        "{view_name} · {visible} card{} · {total_boards} board{}",
        if visible == 1 { "" } else { "s" },
        if total_boards == 1 { "" } else { "s" }
    );
    let line = Line::from(Span::styled(
        truncate_width(&summary, width),
        Style::default().fg(Color::DarkGray),
    ));
    frame.render_widget(Paragraph::new(line), area);
}

fn render_list(frame: &mut Frame, area: Rect, app: &App, store: &BoardStore) {
    let height = area.height as usize;
    let width = area.width as usize;
    if height == 0 || width == 0 {
        return;
    }

    if app.rows.is_empty() {
        let msg = if store.boards.is_empty() {
            format!(
                "No boards found in {}. Run `riftpipe boards host|join` or pass --dir.",
                store.config.boards_dir.display()
            )
        } else if !app.search_query.is_empty() {
            format!("No cards match \"{}\". Press Esc to clear.", app.search_query)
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
                            board,
                            stored,
                            width,
                            true,
                            !is_board_view,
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
                    rendered.push(format_card_primary_line(
                        board,
                        stored,
                        width,
                        is_selected,
                        !is_board_view,
                    ));
                    if is_selected {
                        rendered.push(format_card_meta_line(board, stored, width));
                    }
                }
            }
        }
    }

    frame.render_widget(Paragraph::new(rendered), area);
}

fn format_card_primary_line(
    board: &str,
    stored: &StoredCard,
    width: usize,
    selected: bool,
    show_context_suffix: bool,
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

    let suffix = if show_context_suffix && !selected {
        format!("{progress_suffix} {board}")
    } else {
        progress_suffix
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

fn format_card_meta_line(board: &str, stored: &StoredCard, width: usize) -> Line<'static> {
    let bg = Color::Rgb(40, 48, 66);
    let mut parts: Vec<String> = vec![
        format!("{board}/{}", stored.card.column),
        stored.card.id.clone(),
    ];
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
        parts.push(format!(
            "{} decision{}",
            stored.open_decisions.len(),
            if stored.open_decisions.len() == 1 {
                ""
            } else {
                "s"
            }
        ));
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

fn render_detail(
    frame: &mut Frame,
    area: Rect,
    store: &BoardStore,
    board_slug: &str,
    card_id: &str,
    scroll: u16,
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

    if !stored.open_decisions.is_empty() {
        lines.push(Line::raw(""));
        lines.push(Line::from(Span::styled(
            format!("Open decisions ({})", stored.open_decisions.len()),
            Style::default()
                .fg(Color::Magenta)
                .add_modifier(Modifier::BOLD),
        )));
        for d in &stored.open_decisions {
            lines.push(Line::from(Span::styled(
                format!("  ◆ {}", d.question),
                Style::default().fg(Color::Yellow),
            )));
            for opt in &d.options {
                lines.push(Line::from(format!("    [{}] {}", opt.number, opt.text)));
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
        for body_line in stored.card.description.lines() {
            lines.push(Line::from(body_line.to_string()));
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
            for cline in c.text.lines() {
                lines.push(Line::from(format!("  {cline}")));
            }
        }
    }

    let para = Paragraph::new(lines)
        .wrap(Wrap { trim: false })
        .scroll((scroll, 0));
    frame.render_widget(para, area);
}

fn render_footer(frame: &mut Frame, area: Rect, app: &App, store: &BoardStore) {
    let width = area.width as usize;

    let hints = match (&app.overlay, &app.screen, app.input_mode) {
        (Overlay::Help, _, _) => "Esc/? close",
        (Overlay::BoardPicker { .. }, _, _) => "j/k move · Enter select · Esc close",
        (Overlay::None, Screen::Detail { .. }, _) => "j/k scroll · Esc back · r reload · ? help · q quit",
        (Overlay::None, Screen::List, InputMode::Search) => "type to filter · Enter done · Esc clear",
        (Overlay::None, Screen::List, InputMode::Normal) => {
            if app.current_view(store).map(|v| v.kind) == Some(ViewKind::Board) {
                "j/k move · h/l col · Tab view · b board · / search · ? help"
            } else {
                "j/k move · Tab view · Enter open · b board · / search · ? help"
            }
        }
    };

    let badge = active_sync_badge(app, store);
    let right = app
        .status_message
        .as_deref()
        .or_else(|| badge.short_status())
        .unwrap_or("");

    let right_w = UnicodeWidthStr::width(right);
    let right_reserved = if right.is_empty() { 0 } else { right_w + 1 };
    let hints_budget = width.saturating_sub(right_reserved);
    let hints_trunc = truncate_width(hints, hints_budget);
    let hints_w = UnicodeWidthStr::width(hints_trunc.as_str());
    let pad = width.saturating_sub(hints_w + right_w);

    let right_style = if app.status_message.is_some() {
        Style::default().fg(Color::Yellow)
    } else {
        sync_badge_style(&badge)
    };

    let line = Line::from(vec![
        Span::styled(hints_trunc, Style::default().fg(Color::DarkGray)),
        Span::raw(" ".repeat(pad)),
        Span::styled(right.to_string(), right_style),
    ]);
    frame.render_widget(
        Paragraph::new(line).style(Style::default().bg(Color::Rgb(24, 24, 32))),
        area,
    );
}

fn centered_rect(area: Rect, max_w: u16, max_h: u16) -> Rect {
    let w = area.width.min(max_w).max(area.width.min(20));
    let h = area.height.min(max_h).max(area.height.min(6));
    let x = area.x + area.width.saturating_sub(w) / 2;
    let y = area.y + area.height.saturating_sub(h) / 2;
    Rect::new(x, y, w, h)
}

fn render_help_overlay(frame: &mut Frame, area: Rect) {
    let popup = centered_rect(area, 56, 17);
    frame.render_widget(Clear, popup);

    let lines = vec![
        Line::from("Tab / Shift+Tab  Next / prev view"),
        Line::from("1..9             Jump to view tab"),
        Line::from("j/k or ↑/↓       Move selection / scroll"),
        Line::from("g / G            Jump to top / bottom"),
        Line::from("h/l or ←/→       Switch column (Board) / fold group"),
        Line::from("Enter            Open card / toggle group"),
        Line::from("/                Incremental search"),
        Line::from("b                Switch board"),
        Line::from("r                Force rescan & sync refresh"),
        Line::from("Esc              Back / clear search / close overlay"),
        Line::from("?                Toggle this help"),
        Line::from("q / Ctrl-C       Quit"),
    ];

    let block = Block::default()
        .title(" riftboard-tui keys ")
        .borders(Borders::ALL)
        .border_style(Style::default().fg(Color::Cyan));
    let para = Paragraph::new(lines).block(block).wrap(Wrap { trim: false });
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
        assert!(frame_64.contains("Board"), "header should show Board tab:\n{frame_64}");
        assert!(frame_64.contains("alpha"), "context bar should show board slug:\n{frame_64}");
        assert!(frame_64.contains("Doing(1)"), "context bar should show Doing(1):\n{frame_64}");
        assert!(frame_64.contains("tk_001"), "selected 2-line card should show id:\n{frame_64}");
        assert!(frame_64.contains("1 decision"), "selected meta should show open decision:\n{frame_64}");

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
}
