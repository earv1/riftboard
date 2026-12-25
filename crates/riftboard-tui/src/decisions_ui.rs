//! Dedicated full-screen `ratatui` GUI for `riftboard-tui --decisions`.
//!
//! Two-pane responsive layout (wide >= 115 cols: left per-question queue + right question stage;
//! narrow < 115 cols: compact 1-line collapsible queue bar + full-width question stage) with
//! rounded `[A]`/`[B]`/`[C]`/`[S] Something else…` option cards, inline cursor-aware custom editor,
//! clickable board filter pills, live sync badge, 10-second undo toast, and scrollable card-context overlay.

use std::time::Instant;

use ratatui::layout::{Alignment, Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Clear, Paragraph, Wrap};
use ratatui::Frame;
use riftboard_core::decisions::clean_option_label;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::app::{
    option_letter, App, CustomAnswerEditor, DecisionItem, DecisionsHitMap, DecisionsState,
};
use crate::markdown::{
    line_display_width, render_inline_markdown_wrapped, render_markdown_wrapped,
    render_markdown_wrapped_with_base,
};
use crate::store::{BoardStore, SyncBadge};
use crate::ui::{single_line, sync_badge_style, truncate_width};

const WIDE_BREAKPOINT: u16 = 115;
const CONTINUATION_INDENT: &str = "   ";

#[derive(Debug, Clone, Copy, Default)]
struct ScrollOverflow {
    can_up: bool,
    can_down: bool,
}
const BG_HEADER: Color = Color::Rgb(22, 26, 36);
const BG_PILLBAR: Color = Color::Rgb(16, 19, 27);
const BG_PILL_INACTIVE: Color = Color::Rgb(34, 40, 54);
const BG_SELECTED_ROW: Color = Color::Rgb(34, 44, 64);
const BG_CARD_ACTIVE: Color = Color::Rgb(24, 38, 52);
const BG_CARD_EDITOR: Color = Color::Rgb(28, 34, 48);
const BORDER_NORMAL: Color = Color::Rgb(62, 72, 92);
const EMERALD: Color = Color::Rgb(52, 211, 153);

/// Render the full standalone `--decisions` screen and record hit-test rects for mouse events.
pub fn render_standalone(frame: &mut Frame, app: &App, store: &BoardStore) {
    let area = frame.area();
    if area.width == 0 || area.height == 0 {
        return;
    }
    let Some(state) = app.decisions_mode.as_ref() else {
        return;
    };

    let mut hit_map = DecisionsHitMap::default();

    let has_toast = app.pending_confirm.is_some()
        || app.undo_state.is_some()
        || app.status_message.is_some();

    let is_locked = store.locked_board().is_some();
    let pills_h = if is_locked { 0 } else { 1 };

    let chunks = if has_toast {
        Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(1),       // title + progress + sync badge
                Constraint::Length(pills_h), // board filter pills (hidden when locked)
                Constraint::Min(3),          // main body
                Constraint::Length(1),       // undo toast / confirm / status
                Constraint::Length(1),       // footer key hints
            ])
            .split(area)
    } else {
        Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(1),       // title + progress + sync badge
                Constraint::Length(pills_h), // board filter pills (hidden when locked)
                Constraint::Min(3),          // main body
                Constraint::Length(0),       // no toast
                Constraint::Length(1),       // footer key hints
            ])
            .split(area)
    };

    render_top_header(frame, chunks[0], state, store);
    if !is_locked {
        render_board_pills(frame, chunks[1], state, &mut hit_map);
    }

    let is_wide = chunks[2].width >= WIDE_BREAKPOINT;
    let mut overflow = ScrollOverflow::default();

    if state.items.is_empty() {
        render_empty_state(frame, chunks[2], app, state, store);
    } else if is_wide {
        let queue_w = (chunks[2].width * 32 / 100).clamp(28, 42);
        let panes = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Length(queue_w), Constraint::Min(40)])
            .split(chunks[2]);
        render_queue_pane(frame, panes[0], state, true, is_locked, &mut hit_map);
        overflow = render_detail_pane(frame, panes[1], state, store, &mut hit_map);
    } else if state.queue_expanded {
        let queue_h = (state.items.len() as u16 + 2)
            .clamp(3, 6)
            .min((chunks[2].height / 3).max(3));
        let panes = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Length(queue_h), Constraint::Min(4)])
            .split(chunks[2]);
        render_queue_pane(frame, panes[0], state, false, is_locked, &mut hit_map);
        hit_map.queue_toggle_bar = Some(Rect::new(panes[0].x, panes[0].y, panes[0].width, 1));
        overflow = render_detail_pane(frame, panes[1], state, store, &mut hit_map);
    } else {
        let panes = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Length(1), Constraint::Min(4)])
            .split(chunks[2]);
        render_compact_queue_bar(frame, panes[0], state, is_locked, &mut hit_map);
        overflow = render_detail_pane(frame, panes[1], state, store, &mut hit_map);
    }

    if has_toast && chunks[3].height > 0 {
        render_toast_bar(frame, chunks[3], app, &mut hit_map);
    }
    render_footer(frame, chunks[4], app, state, is_wide, is_locked, overflow);

    if state.context_open {
        if let Some(item) = state.selected_item() {
            render_context_overlay(frame, area, item, state.context_scroll, store, &mut hit_map);
        }
    }

    *state.hit_map.borrow_mut() = hit_map;
}

fn active_sync_badge(state: &DecisionsState, store: &BoardStore) -> SyncBadge {
    if let Some(slug) = state.board_filter.as_deref() {
        if store.boards.contains_key(slug) {
            return store.board_sync_badge(slug);
        }
    }
    store.aggregate_sync_badge()
}

fn render_top_header(frame: &mut Frame, area: Rect, state: &DecisionsState, store: &BoardStore) {
    let width = area.width as usize;
    let badge = active_sync_badge(state, store);
    let badge_text = format!(" {} ", badge.label());
    let badge_w = UnicodeWidthStr::width(badge_text.as_str());

    let title = match store.locked_board() {
        Some(slug) => format!(" ⚖ Decisions · {slug} "),
        None => " ⚖ Decisions ".to_string(),
    };
    let remaining = state.items.len();
    let progress = if state.answered_session > 0 {
        format!(
            "  ✓ {} answered · {} remaining",
            state.answered_session, remaining
        )
    } else if remaining == 1 {
        "  1 open question".to_string()
    } else {
        format!("  {remaining} open questions")
    };

    let left_budget = width.saturating_sub(badge_w + 1);
    let title_w = UnicodeWidthStr::width(title.as_str());
    let prog_trunc = truncate_width(&progress, left_budget.saturating_sub(title_w));
    let used = title_w + UnicodeWidthStr::width(prog_trunc.as_str());
    let pad = width.saturating_sub(used + badge_w);

    let mut spans = vec![
        Span::styled(
            title,
            Style::default()
                .fg(Color::Black)
                .bg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            prog_trunc,
            Style::default().fg(if remaining == 0 {
                EMERALD
            } else {
                Color::Gray
            }),
        ),
    ];
    if pad > 0 {
        spans.push(Span::raw(" ".repeat(pad)));
    }
    spans.push(Span::styled(badge_text, sync_badge_style(&badge)));

    frame.render_widget(
        Paragraph::new(Line::from(spans)).style(Style::default().bg(BG_HEADER)),
        area,
    );
}

fn render_board_pills(
    frame: &mut Frame,
    area: Rect,
    state: &DecisionsState,
    hit_map: &mut DecisionsHitMap,
) {
    let width = area.width as usize;
    let mut spans: Vec<Span> = Vec::new();
    let mut x = area.x;
    let mut used = 0usize;

    // Leading margin.
    if width > 1 {
        spans.push(Span::raw(" "));
        x += 1;
        used += 1;
    }

    let mut pills: Vec<(Option<String>, String)> = Vec::with_capacity(state.board_counts.len() + 1);
    pills.push((None, format!(" All ({}) ", state.total_open_all_boards)));
    for (slug, count) in &state.board_counts {
        pills.push((Some(slug.clone()), format!(" {slug} ({count}) ")));
    }

    for (idx, (slug_opt, label)) in pills.into_iter().enumerate() {
        if idx > 0 {
            if used + 1 >= width {
                break;
            }
            spans.push(Span::raw(" "));
            x += 1;
            used += 1;
        }
        let rem = width.saturating_sub(used);
        if rem < 4 {
            break;
        }
        let text = truncate_width(&label, rem);
        let w = UnicodeWidthStr::width(text.as_str());
        let is_active = state.board_filter == slug_opt;
        let style = if is_active {
            Style::default()
                .fg(Color::Black)
                .bg(Color::Cyan)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(Color::Gray).bg(BG_PILL_INACTIVE)
        };
        hit_map
            .board_pills
            .push((Rect::new(x, area.y, w as u16, 1), slug_opt));
        spans.push(Span::styled(text, style));
        x = x.saturating_add(w as u16);
        used += w;
    }

    frame.render_widget(
        Paragraph::new(Line::from(spans)).style(Style::default().bg(BG_PILLBAR)),
        area,
    );
}

fn render_empty_state(
    frame: &mut Frame,
    area: Rect,
    app: &App,
    state: &DecisionsState,
    store: &BoardStore,
) {
    let card_w = area.width.min(64).max(area.width.min(30));
    let card_h = area.height.min(11).max(area.height.min(6));
    let x = area.x + area.width.saturating_sub(card_w) / 2;
    let y = area.y + area.height.saturating_sub(card_h) / 2;
    let box_area = Rect::new(x, y, card_w, card_h);

    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(EMERALD))
        .title(Span::styled(
            " Decisions ",
            Style::default().fg(EMERALD).add_modifier(Modifier::BOLD),
        ));
    let inner = block.inner(box_area);
    frame.render_widget(block, box_area);

    let mut lines: Vec<Line> = Vec::new();
    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled(
        "✓ All caught up!",
        Style::default().fg(EMERALD).add_modifier(Modifier::BOLD),
    )));
    lines.push(Line::from(""));

    let subtitle = if store.boards.is_empty() {
        if let Some(slug) = store.locked_board() {
            format!(
                "Board \"{slug}\" not found in {}.",
                store.config.boards_dir.display()
            )
        } else {
            format!(
                "No boards found in {}. Pass --dir or join a board.",
                store.config.boards_dir.display()
            )
        }
    } else if let Some(slug) = store.locked_board() {
        format!(
            "No open decisions on \"{slug}\". Watching live for new #owner-decision cards…"
        )
    } else if let Some(ref slug) = state.board_filter {
        format!(
            "No open decisions on board \"{slug}\". Click [All] to view other boards."
        )
    } else {
        "No open decisions right now. Watching live for new #owner-decision cards…".to_string()
    };
    lines.push(Line::from(Span::styled(
        subtitle,
        Style::default().fg(Color::Gray),
    )));

    if state.answered_session > 0 {
        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled(
            format!(
                "Answered {} decision{} this session.",
                state.answered_session,
                if state.answered_session == 1 { "" } else { "s" }
            ),
            Style::default().fg(Color::Cyan),
        )));
    }

    let hint = if app.undo_state.is_some() {
        "Press u to undo last answer · r to rescan · q to quit"
    } else {
        "Press r to rescan · q to quit"
    };
    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled(
        hint,
        Style::default().fg(Color::DarkGray),
    )));

    frame.render_widget(
        Paragraph::new(lines)
            .alignment(Alignment::Center)
            .wrap(Wrap { trim: true }),
        inner,
    );
}

fn render_queue_pane(
    frame: &mut Frame,
    area: Rect,
    state: &DecisionsState,
    wide: bool,
    is_locked: bool,
    hit_map: &mut DecisionsHitMap,
) {
    hit_map.queue_area = area;

    let title = if wide {
        format!(
            " Queue ({}/{}) ",
            state.selected_index.saturating_add(1).min(state.items.len()),
            state.items.len()
        )
    } else {
        format!(
            " Queue ({}/{}) · [l] hide ",
            state.selected_index.saturating_add(1).min(state.items.len()),
            state.items.len()
        )
    };
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(BORDER_NORMAL))
        .title(Span::styled(
            title,
            Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        ));
    let inner = block.inner(area);
    frame.render_widget(block, area);

    if inner.width == 0 || inner.height == 0 {
        return;
    }

    let row_h: usize = if wide { 2 } else { 1 };
    let capacity = (inner.height as usize / row_h).max(1);
    let selected = state.selected_index.min(state.items.len().saturating_sub(1));
    let start = if selected >= capacity {
        selected + 1 - capacity
    } else {
        0
    };

    let width = inner.width as usize;
    let mut y = inner.y;

    for (idx, item) in state.items.iter().enumerate().skip(start).take(capacity) {
        let is_selected = idx == selected;
        let item_h = (row_h as u16).min(inner.y + inner.height - y);
        if item_h == 0 {
            break;
        }
        let item_rect = Rect::new(inner.x, y, inner.width, item_h);
        hit_map.queue_items.push((item_rect, idx));

        let bg = if is_selected {
            BG_SELECTED_ROW
        } else {
            Color::Reset
        };
        let marker = if is_selected { "▌" } else { " " };
        let marker_style = Style::default()
            .fg(Color::Cyan)
            .bg(bg)
            .add_modifier(Modifier::BOLD);

        let rec_badge = if item.recommended.is_some() {
            " ★"
        } else {
            ""
        };
        let multi_badge = if item.total_on_card > 1 {
            format!(" ({}/{})", item.index_on_card, item.total_on_card)
        } else {
            String::new()
        };

        if wide && item_h >= 2 {
            // Line 1: marker + board/card_id + (i/N) + ★
            let suffix = format!("{multi_badge}{rec_badge}");
            let id_str = if is_locked {
                item.card_id.clone()
            } else {
                format!("{}/{}", item.board, item.card_id)
            };
            let id_budget = width.saturating_sub(
                UnicodeWidthStr::width(marker)
                    + 1
                    + UnicodeWidthStr::width(suffix.as_str()),
            );
            let id_trunc = truncate_width(&id_str, id_budget);
            let used1 = UnicodeWidthStr::width(marker)
                + 1
                + UnicodeWidthStr::width(id_trunc.as_str())
                + UnicodeWidthStr::width(suffix.as_str());
            let pad1 = width.saturating_sub(used1);

            let line1 = Line::from(vec![
                Span::styled(marker, marker_style),
                Span::styled(" ", Style::default().bg(bg)),
                Span::styled(
                    id_trunc,
                    Style::default()
                        .fg(if is_selected { Color::Cyan } else { Color::White })
                        .bg(bg)
                        .add_modifier(if is_selected {
                            Modifier::BOLD
                        } else {
                            Modifier::empty()
                        }),
                ),
                Span::styled(multi_badge, Style::default().fg(Color::Yellow).bg(bg)),
                Span::styled(
                    rec_badge,
                    Style::default()
                        .fg(EMERALD)
                        .bg(bg)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(" ".repeat(pad1), Style::default().bg(bg)),
            ]);

            // Line 2: indented slug or card title
            let label = match item.slug.as_deref() {
                Some(s) => format!("[{s}] {}", single_line(&item.card_title)),
                None => single_line(&item.card_title),
            };
            let label_budget = width.saturating_sub(2);
            let label_trunc = truncate_width(&label, label_budget);
            let used2 = 2 + UnicodeWidthStr::width(label_trunc.as_str());
            let pad2 = width.saturating_sub(used2);

            let line2 = Line::from(vec![
                Span::styled(marker, marker_style),
                Span::styled(" ", Style::default().bg(bg)),
                Span::styled(
                    label_trunc,
                    Style::default()
                        .fg(if is_selected {
                            Color::White
                        } else {
                            Color::Gray
                        })
                        .bg(bg),
                ),
                Span::styled(" ".repeat(pad2), Style::default().bg(bg)),
            ]);

            frame.render_widget(Paragraph::new(vec![line1, line2]), item_rect);
        } else {
            // Compact 1-line row for narrow stacked mode.
            let card_ref = if is_locked {
                item.card_id.clone()
            } else {
                format!("{}/{}", item.board, item.card_id)
            };
            let label = match item.slug.as_deref() {
                Some(s) => format!("{card_ref} [{s}] {}", single_line(&item.card_title)),
                None => format!("{card_ref} {}", single_line(&item.card_title)),
            };
            let suffix = format!("{multi_badge}{rec_badge}");
            let budget = width.saturating_sub(2 + UnicodeWidthStr::width(suffix.as_str()));
            let trunc = truncate_width(&label, budget);
            let used = 2
                + UnicodeWidthStr::width(trunc.as_str())
                + UnicodeWidthStr::width(suffix.as_str());
            let pad = width.saturating_sub(used);

            let line = Line::from(vec![
                Span::styled(marker, marker_style),
                Span::styled(" ", Style::default().bg(bg)),
                Span::styled(
                    trunc,
                    Style::default()
                        .fg(if is_selected { Color::White } else { Color::Gray })
                        .bg(bg),
                ),
                Span::styled(multi_badge, Style::default().fg(Color::Yellow).bg(bg)),
                Span::styled(rec_badge, Style::default().fg(EMERALD).bg(bg)),
                Span::styled(" ".repeat(pad), Style::default().bg(bg)),
            ]);
            frame.render_widget(Paragraph::new(line), item_rect);
        }

        y = y.saturating_add(item_h);
    }
}

fn render_compact_queue_bar(
    frame: &mut Frame,
    area: Rect,
    state: &DecisionsState,
    is_locked: bool,
    hit_map: &mut DecisionsHitMap,
) {
    hit_map.queue_area = area;
    hit_map.queue_toggle_bar = Some(area);
    if area.width == 0 || area.height == 0 {
        return;
    }
    let width = area.width as usize;
    let idx = state.selected_index.saturating_add(1).min(state.items.len());
    let total = state.items.len();

    let right_hint = " [l] queue ▾ ";
    let right_w = UnicodeWidthStr::width(right_hint);

    let left_prefix = format!(" Queue {idx}/{total}");
    let item_summary = state
        .selected_item()
        .map(|item| {
            let card_ref = if is_locked {
                item.card_id.clone()
            } else {
                format!("{}/{}", item.board, item.card_id)
            };
            match item.slug.as_deref() {
                Some(s) => format!(" · {card_ref} [{s}]"),
                None => format!(" · {card_ref}"),
            }
        })
        .unwrap_or_default();

    let left_raw = format!("{left_prefix}{item_summary}");
    let show_right = width > right_w + 10;
    let left_budget = if show_right {
        width.saturating_sub(right_w + 1)
    } else {
        width
    };
    let left_trunc = truncate_width(&left_raw, left_budget);
    let left_w = UnicodeWidthStr::width(left_trunc.as_str());

    let mut spans = vec![Span::styled(
        left_trunc,
        Style::default()
            .fg(Color::Cyan)
            .bg(BG_SELECTED_ROW)
            .add_modifier(Modifier::BOLD),
    )];
    if show_right {
        let pad = width.saturating_sub(left_w + right_w);
        if pad > 0 {
            spans.push(Span::styled(" ".repeat(pad), Style::default().bg(BG_SELECTED_ROW)));
        }
        spans.push(Span::styled(
            right_hint,
            Style::default()
                .fg(Color::Gray)
                .bg(BG_PILL_INACTIVE)
                .add_modifier(Modifier::BOLD),
        ));
    } else {
        let pad = width.saturating_sub(left_w);
        if pad > 0 {
            spans.push(Span::styled(" ".repeat(pad), Style::default().bg(BG_SELECTED_ROW)));
        }
    }

    frame.render_widget(
        Paragraph::new(Line::from(spans)).style(Style::default().bg(BG_SELECTED_ROW)),
        area,
    );
}

fn render_detail_pane(
    frame: &mut Frame,
    area: Rect,
    state: &DecisionsState,
    store: &BoardStore,
    hit_map: &mut DecisionsHitMap,
) -> ScrollOverflow {
    hit_map.detail_area = area;
    if area.width < 6 || area.height < 5 {
        return ScrollOverflow::default();
    }

    let Some(item) = state.selected_item() else {
        return ScrollOverflow::default();
    };

    let header_inner_w = area.width.saturating_sub(2) as usize;
    let (header_lines, ctx_btn_pos) = build_card_header_lines(item, store, header_inner_w);
    let max_header_h = area.height.saturating_sub(4).max(3);
    let header_h = ((header_lines.len() as u16).saturating_add(2)).min(max_header_h);

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(header_h), Constraint::Min(2)])
        .split(area);

    render_card_header(frame, chunks[0], header_lines, ctx_btn_pos, hit_map);
    render_question_stage(frame, chunks[1], item, state, store, hit_map)
}

/// Build dynamically wrapped header lines so card title, decision slug, and tags never truncate
/// mid-word with `…`. Returns `(lines, Option<(rel_x, width)>)` for the `[v] Card context` button
/// on line 0.
fn build_card_header_lines(
    item: &DecisionItem,
    store: &BoardStore,
    width: usize,
) -> (Vec<Line<'static>>, Option<(u16, u16)>) {
    if width == 0 {
        return (Vec::new(), None);
    }

    let ctx_btn = " [v] Card context ";
    let ctx_w = UnicodeWidthStr::width(ctx_btn);
    let id_text = if store.locked_board().is_some() {
        item.card_id.clone()
    } else {
        format!("{}/{}", item.board, item.card_id)
    };
    let col_text = format!(" [{}]", item.column);
    let title_clean = single_line(&item.card_title);

    let id_w = UnicodeWidthStr::width(id_text.as_str());
    let col_w = UnicodeWidthStr::width(col_text.as_str());
    let title_w = UnicodeWidthStr::width(title_clean.as_str());

    let show_btn = width > id_w + col_w + ctx_w;
    let inline_title_fits = if show_btn {
        id_w + col_w + 2 + title_w + 2 + ctx_w <= width
    } else {
        id_w + col_w + 2 + title_w <= width
    };

    let mut lines: Vec<Line<'static>> = Vec::new();
    let mut ctx_btn_pos: Option<(u16, u16)> = None;

    // Line 0: board/card_id [column] (+ full title if it fits cleanly) + right-aligned [v] Card context.
    let mut line0_spans = vec![
        Span::styled(
            id_text,
            Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(col_text, Style::default().fg(Color::Yellow)),
    ];
    let mut left_used = id_w + col_w;

    if inline_title_fits && !title_clean.is_empty() {
        line0_spans.push(Span::raw("  "));
        line0_spans.push(Span::styled(
            title_clean.clone(),
            Style::default()
                .fg(Color::White)
                .add_modifier(Modifier::BOLD),
        ));
        left_used += 2 + title_w;
    }

    if show_btn {
        let pad = width.saturating_sub(left_used + ctx_w);
        if pad > 0 {
            line0_spans.push(Span::raw(" ".repeat(pad)));
        }
        ctx_btn_pos = Some(((left_used + pad) as u16, ctx_w as u16));
        line0_spans.push(Span::styled(
            ctx_btn,
            Style::default()
                .fg(Color::Cyan)
                .bg(BG_PILL_INACTIVE)
                .add_modifier(Modifier::BOLD),
        ));
    }
    lines.push(Line::from(line0_spans));

    // Wrapped card title on subsequent lines when it did not fit inline on line 0.
    if !inline_title_fits && !title_clean.is_empty() {
        for tl in wrap_text(&title_clean, width) {
            lines.push(Line::from(Span::styled(
                tl,
                Style::default()
                    .fg(Color::White)
                    .add_modifier(Modifier::BOLD),
            )));
        }
    }

    // Metadata tokens: decision slug + optional (i of N on card) + tags, wrapped cleanly by token.
    let slug_label = match item.slug.as_deref() {
        Some(s) => format!("Decision: {s}"),
        None if item.fallback => "#owner-decision (free-text)".to_string(),
        None => "Decision".to_string(),
    };

    let mut meta_tokens: Vec<(String, Style)> = vec![(
        slug_label,
        Style::default()
            .fg(Color::Cyan)
            .add_modifier(Modifier::BOLD),
    )];
    if item.total_on_card > 1 {
        meta_tokens.push((
            format!("({} of {} on card)", item.index_on_card, item.total_on_card),
            Style::default().fg(Color::Yellow),
        ));
    }
    if let Some(stored) = store.get_card(&item.board, &item.card_id) {
        for tag in &stored.card.tags {
            meta_tokens.push((format!("#{tag}"), Style::default().fg(Color::DarkGray)));
        }
    }

    let mut cur_spans: Vec<Span<'static>> = Vec::new();
    let mut cur_w = 0usize;
    for (tok, style) in meta_tokens {
        let tok_w = UnicodeWidthStr::width(tok.as_str());
        let sep = if cur_spans.is_empty() { "" } else { "  " };
        let sep_w = sep.len();
        if !cur_spans.is_empty() && cur_w + sep_w + tok_w > width {
            lines.push(Line::from(cur_spans));
            cur_spans = Vec::new();
            cur_w = 0;
        }
        if tok_w <= width {
            if !cur_spans.is_empty() {
                cur_spans.push(Span::raw("  "));
                cur_w += 2;
            }
            cur_spans.push(Span::styled(tok, style));
            cur_w += tok_w;
        } else {
            if !cur_spans.is_empty() {
                lines.push(Line::from(cur_spans));
                cur_spans = Vec::new();
                cur_w = 0;
            }
            for piece in wrap_text(&tok, width) {
                lines.push(Line::from(Span::styled(piece, style)));
            }
        }
    }
    if !cur_spans.is_empty() {
        lines.push(Line::from(cur_spans));
    }

    (lines, ctx_btn_pos)
}

fn render_card_header(
    frame: &mut Frame,
    area: Rect,
    lines: Vec<Line<'static>>,
    ctx_btn_pos: Option<(u16, u16)>,
    hit_map: &mut DecisionsHitMap,
) {
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(Color::Cyan));
    let inner = block.inner(area);
    frame.render_widget(block, area);

    if inner.width == 0 || inner.height == 0 {
        return;
    }

    if let Some((rel_x, btn_w)) = ctx_btn_pos {
        hit_map.context_toggle = Some(Rect::new(
            inner.x.saturating_add(rel_x),
            inner.y,
            btn_w,
            1,
        ));
    }

    frame.render_widget(Paragraph::new(lines), inner);
}

fn render_question_stage(
    frame: &mut Frame,
    area: Rect,
    item: &DecisionItem,
    state: &DecisionsState,
    store: &BoardStore,
    hit_map: &mut DecisionsHitMap,
) -> ScrollOverflow {
    if area.width < 6 || area.height < 2 {
        return ScrollOverflow::default();
    }

    let pad_x: u16 = if area.width >= 44 { 1 } else { 0 };
    // Reserve 1 right column for a slim scrollbar / clean right breathing room.
    let right_gutter: u16 = 1;
    let content_x = area.x.saturating_add(pad_x);
    let content_w = area.width.saturating_sub(pad_x + right_gutter);
    if content_w < 4 {
        return ScrollOverflow::default();
    }

    let card_inner_w = content_w.saturating_sub(2).max(1) as usize;
    let cont_indent_w = CONTINUATION_INDENT.len();

    // Virtual line buffer for true line-level scrolling (zero collapsed fallbacks).
    let mut vlines: Vec<Line<'static>> = Vec::new();
    let mut card_ranges: Vec<(usize, usize, usize)> = Vec::new(); // (v_start, v_end, opt_idx)

    // Top breathing room (1 line).
    vlines.push(Line::from(""));

    let prompt_wrap_w = content_w.saturating_sub(2).max(1) as usize;

    // 1. Question prompt (structured) OR full scrollable card body + attachments + comments (fallback).
    if item.fallback {
        if let Some(stored) = store.get_card(&item.board, &item.card_id) {
            if stored.card.description.trim().is_empty() {
                for pl in wrap_text(
                    "No structured options or description on this card. Press [S] to write your decision.",
                    prompt_wrap_w,
                ) {
                    vlines.push(Line::from(vec![
                        Span::raw(" "),
                        Span::styled(pl, Style::default().fg(Color::DarkGray)),
                    ]));
                }
            } else {
                for ml in render_markdown_wrapped(&stored.card.description, prompt_wrap_w) {
                    vlines.push(prefix_line(" ", Style::default(), ml));
                }
            }

            if !stored.attachments.is_empty() {
                vlines.push(Line::from(""));
                vlines.push(Line::from(vec![
                    Span::raw(" "),
                    Span::styled(
                        format!("Attachments ({})", stored.attachments.len()),
                        Style::default()
                            .fg(Color::Cyan)
                            .add_modifier(Modifier::BOLD),
                    ),
                ]));
                vlines.push(Line::from(vec![
                    Span::raw(" "),
                    Span::styled(
                        "─".repeat(prompt_wrap_w),
                        Style::default().fg(BORDER_NORMAL),
                    ),
                ]));
                for att in &stored.attachments {
                    vlines.push(Line::from(vec![
                        Span::styled("   • ", Style::default().fg(Color::DarkGray)),
                        Span::styled(att.clone(), Style::default().fg(Color::White)),
                    ]));
                }
            }

            if !stored.comments.is_empty() {
                vlines.push(Line::from(""));
                vlines.push(Line::from(vec![
                    Span::raw(" "),
                    Span::styled(
                        format!("Comments ({})", stored.comments.len()),
                        Style::default()
                            .fg(Color::Yellow)
                            .add_modifier(Modifier::BOLD),
                    ),
                ]));
                vlines.push(Line::from(vec![
                    Span::raw(" "),
                    Span::styled(
                        "─".repeat(prompt_wrap_w),
                        Style::default().fg(BORDER_NORMAL),
                    ),
                ]));
                let comment_w = prompt_wrap_w.saturating_sub(2).max(1);
                for comment in &stored.comments {
                    let author = if comment.author.is_empty() {
                        "comment".to_string()
                    } else {
                        comment.author.clone()
                    };
                    let mut header_spans = vec![
                        Span::raw("  "),
                        Span::styled(
                            author,
                            Style::default()
                                .fg(Color::Cyan)
                                .add_modifier(Modifier::BOLD),
                        ),
                    ];
                    if !comment.ts.is_empty() {
                        header_spans.push(Span::styled(
                            format!("  {}", comment.ts),
                            Style::default().fg(Color::DarkGray),
                        ));
                    }
                    vlines.push(Line::from(header_spans));
                    for cl in render_markdown_wrapped(&comment.text, comment_w) {
                        vlines.push(prefix_line("   ", Style::default(), cl));
                    }
                    vlines.push(Line::from(""));
                }
            } else {
                vlines.push(Line::from(""));
            }
        } else {
            let prompt_text = if !item.question.trim().is_empty() {
                item.question.trim().to_string()
            } else {
                "No structured options on this card. Press [v] for full card context or [S] to write your decision."
                    .to_string()
            };
            for ml in render_markdown_wrapped(&prompt_text, prompt_wrap_w) {
                vlines.push(prefix_line(" ", Style::default(), ml));
            }
            vlines.push(Line::from(""));
        }
    } else {
        let prompt_text = if !item.question.trim().is_empty() {
            item.question.trim().to_string()
        } else {
            "Choose an option below or press [S] to write a custom answer:".to_string()
        };
        let prompt_base = Style::default().fg(Color::White);
        for ml in render_markdown_wrapped_with_base(&prompt_text, prompt_wrap_w, prompt_base) {
            vlines.push(prefix_line(" ", Style::default(), ml));
        }
        vlines.push(Line::from("")); // 1 blank line after prompt
    }

    // 2. Bordered rounded option cards (`0..item.options.len()`).
    let rec_pill = " ★ Recommended ";
    let rec_pill_w = UnicodeWidthStr::width(rec_pill);

    for (idx, opt) in item.options.iter().enumerate() {
        let badge = match option_letter(idx) {
            Some(ch) => format!("[{ch}]"),
            None => format!("[#{}]", opt.number),
        };
        let is_rec = item.recommended == Some(opt.number) || opt.recommended;
        let cleaned = clean_option_label(&opt.text);
        let body_text = if cleaned.is_empty() {
            opt.text.trim().to_string()
        } else {
            cleaned
        };

        // Exact prefix width on line 0: " " + badge + " " + optional(" ★ Recommended " + " ").
        let prefix_w = 1
            + UnicodeWidthStr::width(badge.as_str())
            + 1
            + if is_rec { rec_pill_w + 1 } else { 0 };
        // Reserve 1-col right margin inside the card so text never touches or clips at `│`.
        let first_w = card_inner_w.saturating_sub(prefix_w + 1).max(1);
        let rest_w = card_inner_w.saturating_sub(cont_indent_w + 1).max(1);
        let is_highlighted =
            state.highlighted_option == idx && state.custom_editor.is_none();
        let border_color = if is_highlighted {
            Color::Cyan
        } else if is_rec {
            EMERALD
        } else {
            BORDER_NORMAL
        };
        let bg = if is_highlighted {
            BG_CARD_ACTIVE
        } else {
            Color::Reset
        };
        let border_style = Style::default()
            .fg(border_color)
            .bg(bg)
            .add_modifier(if is_highlighted {
                Modifier::BOLD
            } else {
                Modifier::empty()
            });
        let bg_style = Style::default().bg(bg);
        let badge_style = if is_highlighted {
            Style::default()
                .fg(Color::Black)
                .bg(Color::Cyan)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default()
                .fg(Color::Cyan)
                .bg(bg)
                .add_modifier(Modifier::BOLD)
        };
        let opt_base_style = Style::default()
            .fg(if is_highlighted {
                Color::White
            } else {
                Color::Gray
            })
            .bg(bg);
        let wrapped = render_inline_markdown_wrapped(&body_text, first_w, rest_w, opt_base_style);

        let v_start = vlines.len();
        vlines.push(Line::from(Span::styled(
            format!("╭{}╮", "─".repeat(card_inner_w)),
            border_style,
        )));

        for (li, text_line) in wrapped.into_iter().enumerate() {
            let line_w = line_display_width(&text_line);
            let mut spans: Vec<Span<'static>> = Vec::new();
            spans.push(Span::styled("│", border_style));
            let used_w = if li == 0 {
                spans.push(Span::styled(" ", bg_style));
                spans.push(Span::styled(badge.clone(), badge_style));
                spans.push(Span::styled(" ", bg_style));
                if is_rec {
                    spans.push(Span::styled(
                        rec_pill,
                        Style::default()
                            .fg(Color::Black)
                            .bg(EMERALD)
                            .add_modifier(Modifier::BOLD),
                    ));
                    spans.push(Span::styled(" ", bg_style));
                }
                spans.extend(text_line.spans);
                prefix_w + line_w
            } else {
                spans.push(Span::styled(CONTINUATION_INDENT, bg_style));
                spans.extend(text_line.spans);
                cont_indent_w + line_w
            };
            let right_pad = card_inner_w.saturating_sub(used_w);
            if right_pad > 0 {
                spans.push(Span::styled(" ".repeat(right_pad), bg_style));
            }
            spans.push(Span::styled("│", border_style));
            vlines.push(Line::from(spans));
        }

        vlines.push(Line::from(Span::styled(
            format!("╰{}╯", "─".repeat(card_inner_w)),
            border_style,
        )));
        let v_end = vlines.len();
        card_ranges.push((v_start, v_end, idx));
    }

    // 3. `[S] Something else…` card (or active inline custom editor).
    let something_idx = item.options.len();
    let s_start = vlines.len();
    append_something_else_lines(
        &mut vlines,
        card_inner_w,
        state.highlighted_option == something_idx,
        state.custom_editor.as_ref(),
    );
    let s_end = vlines.len();
    card_ranges.push((s_start, s_end, something_idx));

    // 4. Compute vertical scroll offset (smooth auto-scroll when highlight moves).
    let viewport_h = area.height as usize;
    let total_lines = vlines.len();
    let max_scroll = total_lines.saturating_sub(viewport_h);

    let scroll = if state.scroll_to_highlight.get() {
        let mut s = (state.rendered_scroll.get() as usize).min(max_scroll);
        if let Some(&(v_start, v_end, _)) = card_ranges
            .iter()
            .find(|&&(_, _, idx)| idx == state.highlighted_option)
        {
            let card_h = v_end.saturating_sub(v_start);
            if card_h <= viewport_h {
                if v_start < s {
                    s = v_start;
                } else if v_end > s + viewport_h {
                    s = v_end.saturating_sub(viewport_h);
                }
            } else {
                // Card taller than viewport: align its top so the user can scroll through it.
                s = v_start;
            }
        }
        s.min(max_scroll)
    } else {
        (state.detail_scroll as usize).min(max_scroll)
    };

    state.rendered_scroll.set(scroll as u16);
    hit_map.detail_viewport_h = area.height;
    hit_map.detail_max_scroll = max_scroll as u16;
    hit_map.detail_effective_scroll = scroll as u16;

    // 5. Record visible hit-test rects for all cards intersecting `[scroll..scroll + viewport_h)`.
    let view_end = scroll + viewport_h;
    for (v_start, v_end, opt_idx) in card_ranges {
        let vis_start = v_start.max(scroll);
        let vis_end = v_end.min(view_end);
        if vis_start < vis_end {
            let rect = Rect::new(
                content_x,
                area.y.saturating_add((vis_start - scroll) as u16),
                content_w,
                (vis_end - vis_start) as u16,
            );
            hit_map.option_cards.push((rect, opt_idx));
        }
    }

    // 6. Render visible slice of virtual lines.
    let visible_lines: Vec<Line<'static>> = vlines
        .into_iter()
        .skip(scroll)
        .take(viewport_h)
        .collect();
    frame.render_widget(
        Paragraph::new(visible_lines),
        Rect::new(content_x, area.y, content_w, area.height),
    );

    // 7. Render slim vertical scrollbar in the right gutter when content overflows.
    let overflow = ScrollOverflow {
        can_up: scroll > 0,
        can_down: scroll < max_scroll,
    };
    if max_scroll > 0 && area.height >= 2 {
        render_scrollbar(
            frame,
            Rect::new(area.x + area.width - 1, area.y, 1, area.height),
            scroll,
            max_scroll,
            viewport_h,
            total_lines,
        );
    }

    overflow
}

fn append_something_else_lines(
    vlines: &mut Vec<Line<'static>>,
    card_inner_w: usize,
    is_highlighted: bool,
    editor: Option<&CustomAnswerEditor>,
) {
    if let Some(ed) = editor {
        let border_style = Style::default()
            .fg(Color::Yellow)
            .bg(BG_CARD_EDITOR)
            .add_modifier(Modifier::BOLD);
        let bg_style = Style::default().bg(BG_CARD_EDITOR);

        // Top border with title.
        let title_raw = " [S] Custom answer — Enter to submit · Esc to cancel ";
        let title_budget = card_inner_w.saturating_sub(2);
        let title = truncate_width(title_raw, title_budget);
        let title_w = UnicodeWidthStr::width(title.as_str());
        let trailing_dashes = card_inner_w.saturating_sub(1 + title_w);
        vlines.push(Line::from(vec![
            Span::styled("╭─", border_style),
            Span::styled(title, border_style),
            Span::styled(format!("{}╮", "─".repeat(trailing_dashes)), border_style),
        ]));

        // Input line with cursor.
        let prompt = " > ";
        let prompt_w = UnicodeWidthStr::width(prompt);
        let text_budget = card_inner_w.saturating_sub(prompt_w + 2).max(1);
        let (before, after) = ed.split_at_cursor();
        let before_w = UnicodeWidthStr::width(before);
        let (vis_before, vis_after) = if before_w <= text_budget {
            let rem = text_budget.saturating_sub(before_w);
            (before.to_string(), take_prefix_width(after, rem))
        } else {
            (take_suffix_width(before, text_budget), String::new())
        };

        let mut spans = vec![
            Span::styled("│", border_style),
            Span::styled(prompt, border_style),
        ];
        let used_w = if ed.buffer.is_empty() {
            let placeholder = truncate_width(
                "Type your custom decision…",
                card_inner_w.saturating_sub(prompt_w + 2),
            );
            let ph_w = UnicodeWidthStr::width(placeholder.as_str());
            spans.push(Span::styled("▏", border_style));
            spans.push(Span::styled(
                placeholder,
                Style::default().fg(Color::DarkGray).bg(BG_CARD_EDITOR),
            ));
            prompt_w + 1 + ph_w
        } else {
            let vb_w = UnicodeWidthStr::width(vis_before.as_str());
            let va_w = UnicodeWidthStr::width(vis_after.as_str());
            spans.push(Span::styled(
                vis_before,
                Style::default().fg(Color::White).bg(BG_CARD_EDITOR),
            ));
            spans.push(Span::styled("▏", border_style));
            spans.push(Span::styled(
                vis_after,
                Style::default().fg(Color::White).bg(BG_CARD_EDITOR),
            ));
            prompt_w + vb_w + 1 + va_w
        };
        let right_pad = card_inner_w.saturating_sub(used_w);
        if right_pad > 0 {
            spans.push(Span::styled(" ".repeat(right_pad), bg_style));
        }
        spans.push(Span::styled("│", border_style));
        vlines.push(Line::from(spans));

        // Bottom border.
        vlines.push(Line::from(Span::styled(
            format!("╰{}╯", "─".repeat(card_inner_w)),
            border_style,
        )));
        return;
    }

    let bg = if is_highlighted {
        BG_CARD_ACTIVE
    } else {
        Color::Reset
    };
    let border_color = if is_highlighted {
        Color::Cyan
    } else {
        BORDER_NORMAL
    };
    let border_style = Style::default()
        .fg(border_color)
        .bg(bg)
        .add_modifier(if is_highlighted {
            Modifier::BOLD
        } else {
            Modifier::empty()
        });
    let bg_style = Style::default().bg(bg);
    let badge_style = if is_highlighted {
        Style::default()
            .fg(Color::Black)
            .bg(Color::Yellow)
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default()
            .fg(Color::Yellow)
            .bg(bg)
            .add_modifier(Modifier::BOLD)
    };

    vlines.push(Line::from(Span::styled(
        format!("╭{}╮", "─".repeat(card_inner_w)),
        border_style,
    )));

    let label = "Something else…";
    let hint = "  (write a custom answer)";
    let base_w = 1 + 3 + 1; // " [S] "
    let label_trunc = truncate_width(label, card_inner_w.saturating_sub(base_w + 1));
    let label_w = UnicodeWidthStr::width(label_trunc.as_str());
    let mut used_w = base_w + label_w;
    let mut spans = vec![
        Span::styled("│", border_style),
        Span::styled(" ", bg_style),
        Span::styled("[S]", badge_style),
        Span::styled(" ", bg_style),
        Span::styled(
            label_trunc,
            Style::default()
                .fg(if is_highlighted {
                    Color::White
                } else {
                    Color::Gray
                })
                .bg(bg)
                .add_modifier(if is_highlighted {
                    Modifier::BOLD
                } else {
                    Modifier::empty()
                }),
        ),
    ];
    let hint_w = UnicodeWidthStr::width(hint);
    if used_w + hint_w < card_inner_w {
        spans.push(Span::styled(
            hint,
            Style::default().fg(Color::DarkGray).bg(bg),
        ));
        used_w += hint_w;
    }
    let right_pad = card_inner_w.saturating_sub(used_w);
    if right_pad > 0 {
        spans.push(Span::styled(" ".repeat(right_pad), bg_style));
    }
    spans.push(Span::styled("│", border_style));
    vlines.push(Line::from(spans));

    vlines.push(Line::from(Span::styled(
        format!("╰{}╯", "─".repeat(card_inner_w)),
        border_style,
    )));
}

fn render_scrollbar(
    frame: &mut Frame,
    area: Rect,
    scroll: usize,
    max_scroll: usize,
    viewport_h: usize,
    total_lines: usize,
) {
    let h = area.height as usize;
    if h == 0 || max_scroll == 0 {
        return;
    }
    let track_h = h.saturating_sub(2);
    let thumb_h = if track_h == 0 {
        0
    } else {
        ((viewport_h * track_h) / total_lines.max(1)).clamp(1, track_h)
    };
    let thumb_top = if track_h <= thumb_h {
        0
    } else {
        (scroll * (track_h - thumb_h) + max_scroll / 2) / max_scroll
    };

    let mut lines: Vec<Line<'static>> = Vec::with_capacity(h);
    for row in 0..h {
        let (glyph, color) = if row == 0 {
            if scroll > 0 {
                ("▲", Color::Cyan)
            } else {
                ("│", BORDER_NORMAL)
            }
        } else if row == h - 1 {
            if scroll < max_scroll {
                ("▼", Color::Cyan)
            } else {
                ("│", BORDER_NORMAL)
            }
        } else {
            let track_row = row - 1;
            if track_row >= thumb_top && track_row < thumb_top + thumb_h {
                ("┃", Color::Cyan)
            } else {
                ("│", BORDER_NORMAL)
            }
        };
        lines.push(Line::from(Span::styled(glyph, Style::default().fg(color))));
    }
    frame.render_widget(Paragraph::new(lines), area);
}

fn render_toast_bar(
    frame: &mut Frame,
    area: Rect,
    app: &App,
    hit_map: &mut DecisionsHitMap,
) {
    let width = area.width as usize;

    if let Some(ref confirm) = app.pending_confirm {
        let label = match &confirm.answer {
            crate::store::DecisionAnswerInput::Option { number, label } => {
                format!("option #{number} ({})", clean_option_label(label))
            }
            crate::store::DecisionAnswerInput::FreeText(t) => format!("\"{t}\""),
        };
        let msg = format!(
            " Confirm {}/{}: {}?   [y/Enter] Post  [n/Esc] Cancel",
            confirm.board, confirm.card_id, label
        );
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                truncate_width(&msg, width),
                Style::default()
                    .fg(Color::Black)
                    .bg(Color::Yellow)
                    .add_modifier(Modifier::BOLD),
            ))),
            area,
        );
        return;
    }

    if let Some(ref undo) = app.undo_state {
        let rem = undo
            .expires_at
            .saturating_duration_since(Instant::now())
            .as_secs();
        let msg = format!(
            " ✓ Posted {}/{}: {}   [u] Undo ({}s) ",
            undo.posted.board, undo.posted.card_id, undo.posted.summary, rem
        );
        hit_map.undo_toast = Some(area);
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                truncate_width(&msg, width),
                Style::default()
                    .fg(Color::Black)
                    .bg(EMERALD)
                    .add_modifier(Modifier::BOLD),
            ))),
            area,
        );
        return;
    }

    if let Some(ref status) = app.status_message {
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                truncate_width(&format!(" {status}"), width),
                Style::default().fg(Color::Yellow).bg(BG_PILLBAR),
            ))),
            area,
        );
    }
}

fn render_footer(
    frame: &mut Frame,
    area: Rect,
    app: &App,
    state: &DecisionsState,
    is_wide: bool,
    is_locked: bool,
    overflow: ScrollOverflow,
) {
    let width = area.width as usize;
    let hints = if state.context_open {
        " ↑↓/j/k/PgUp/PgDn scroll · v/Space/Esc close context "
    } else if state.custom_editor.is_some() {
        " Type custom answer · ←→/Home/End cursor · Enter submit · Esc cancel "
    } else if app.pending_confirm.is_some() {
        " y/Enter confirm · n/Esc cancel "
    } else if state.items.is_empty() {
        if is_locked {
            " u undo · r rescan · q quit "
        } else {
            " u undo · r rescan · click board pills · q quit "
        }
    } else if is_wide {
        " a-c/1-9 pick · ↑↓/jk/PgDn scroll · y rec · s custom · ←→/Tab next · v ctx · u undo · q quit "
    } else {
        " a-c/1-9 · ↑↓/jk scroll · l queue · y rec · s custom · ←→ next · v ctx · u undo · q quit "
    };

    let badge = match (overflow.can_up, overflow.can_down) {
        (true, true) => Some(" ↑↓ more "),
        (true, false) => Some(" ↑ more "),
        (false, true) => Some(" ↓ more "),
        (false, false) => None,
    };

    let mut spans: Vec<Span<'static>> = Vec::new();
    if let Some(badge_text) = badge {
        let badge_w = UnicodeWidthStr::width(badge_text);
        if width > badge_w + 4 {
            let hints_budget = width.saturating_sub(badge_w);
            let left = truncate_width(hints, hints_budget);
            let left_w = UnicodeWidthStr::width(left.as_str());
            let pad = width.saturating_sub(left_w + badge_w);
            spans.push(Span::styled(
                left,
                Style::default().fg(Color::Gray).bg(BG_HEADER),
            ));
            if pad > 0 {
                spans.push(Span::styled(" ".repeat(pad), Style::default().bg(BG_HEADER)));
            }
            spans.push(Span::styled(
                badge_text,
                Style::default()
                    .fg(Color::Black)
                    .bg(Color::Cyan)
                    .add_modifier(Modifier::BOLD),
            ));
        } else {
            spans.push(Span::styled(
                truncate_width(badge_text, width),
                Style::default()
                    .fg(Color::Black)
                    .bg(Color::Cyan)
                    .add_modifier(Modifier::BOLD),
            ));
        }
    } else {
        spans.push(Span::styled(
            truncate_width(hints, width),
            Style::default().fg(Color::Gray).bg(BG_HEADER),
        ));
    }

    frame.render_widget(
        Paragraph::new(Line::from(spans)).style(Style::default().bg(BG_HEADER)),
        area,
    );
}

fn render_context_overlay(
    frame: &mut Frame,
    area: Rect,
    item: &DecisionItem,
    scroll: u16,
    store: &BoardStore,
    hit_map: &mut DecisionsHitMap,
) {
    let modal_w = (area.width * 84 / 100).clamp(36.min(area.width), area.width);
    let modal_h = (area.height * 84 / 100).clamp(12.min(area.height), area.height);
    let x = area.x + area.width.saturating_sub(modal_w) / 2;
    let y = area.y + area.height.saturating_sub(modal_h) / 2;
    let modal = Rect::new(x, y, modal_w, modal_h);
    hit_map.context_modal = Some(modal);

    frame.render_widget(Clear, modal);

    let title = format!(
        " Card Context: {}/{} — {} ",
        item.board,
        item.card_id,
        single_line(&item.card_title)
    );
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(
            Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        )
        .title(Span::styled(
            truncate_width(&title, modal_w.saturating_sub(4) as usize),
            Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        ))
        .title_bottom(Line::from(Span::styled(
            " ↑↓/wheel scroll · Esc/v/Space close ",
            Style::default().fg(Color::DarkGray),
        )));
    let inner = block.inner(modal);
    frame.render_widget(block, modal);

    if inner.width == 0 || inner.height == 0 {
        return;
    }

    let mut lines: Vec<Line> = Vec::new();
    if let Some(stored) = store.get_card(&item.board, &item.card_id) {
        let mut meta = vec![
            Span::styled("Column: ", Style::default().fg(Color::DarkGray)),
            Span::styled(
                stored.card.column.clone(),
                Style::default()
                    .fg(Color::Yellow)
                    .add_modifier(Modifier::BOLD),
            ),
        ];
        if let Some(ref assignee) = stored.card.assignee {
            meta.push(Span::styled("   Assignee: ", Style::default().fg(Color::DarkGray)));
            meta.push(Span::styled(
                assignee.clone(),
                Style::default().fg(Color::Cyan),
            ));
        }
        if !stored.card.tags.is_empty() {
            meta.push(Span::styled("   Tags: ", Style::default().fg(Color::DarkGray)));
            meta.push(Span::styled(
                stored
                    .card
                    .tags
                    .iter()
                    .map(|t| format!("#{t}"))
                    .collect::<Vec<_>>()
                    .join(" "),
                Style::default().fg(Color::Magenta),
            ));
        }
        lines.push(Line::from(meta));
        lines.push(Line::from(Span::styled(
            "─".repeat(inner.width as usize),
            Style::default().fg(BORDER_NORMAL),
        )));

        let body_w = inner.width.max(1) as usize;
        if stored.card.description.trim().is_empty() {
            lines.push(Line::from(Span::styled(
                "(no card description)",
                Style::default().fg(Color::DarkGray),
            )));
        } else {
            lines.extend(render_markdown_wrapped(&stored.card.description, body_w));
        }

        if !stored.attachments.is_empty() {
            lines.push(Line::from(""));
            lines.push(Line::from(Span::styled(
                format!("Attachments ({})", stored.attachments.len()),
                Style::default()
                    .fg(Color::Cyan)
                    .add_modifier(Modifier::BOLD),
            )));
            lines.push(Line::from(Span::styled(
                "─".repeat(body_w),
                Style::default().fg(BORDER_NORMAL),
            )));
            for att in &stored.attachments {
                lines.push(Line::from(vec![
                    Span::styled("  • ", Style::default().fg(Color::DarkGray)),
                    Span::styled(att.clone(), Style::default().fg(Color::White)),
                ]));
            }
        }

        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled(
            format!("Comments ({})", stored.comments.len()),
            Style::default()
                .fg(Color::Yellow)
                .add_modifier(Modifier::BOLD),
        )));
        lines.push(Line::from(Span::styled(
            "─".repeat(body_w),
            Style::default().fg(BORDER_NORMAL),
        )));

        if stored.comments.is_empty() {
            lines.push(Line::from(Span::styled(
                "(no comments yet)",
                Style::default().fg(Color::DarkGray),
            )));
        } else {
            let comment_w = body_w.saturating_sub(2).max(1);
            for comment in &stored.comments {
                let author = if comment.author.is_empty() {
                    "comment".to_string()
                } else {
                    comment.author.clone()
                };
                let mut header_spans = vec![Span::styled(
                    author,
                    Style::default()
                        .fg(Color::Cyan)
                        .add_modifier(Modifier::BOLD),
                )];
                if !comment.ts.is_empty() {
                    header_spans.push(Span::styled(
                        format!("  {}", comment.ts),
                        Style::default().fg(Color::DarkGray),
                    ));
                }
                lines.push(Line::from(header_spans));
                for cl in render_markdown_wrapped(&comment.text, comment_w) {
                    lines.push(prefix_line("  ", Style::default(), cl));
                }
                lines.push(Line::from(""));
            }
        }
    } else {
        lines.push(Line::from(Span::styled(
            "Card no longer found in store.",
            Style::default().fg(Color::DarkGray),
        )));
    }

    frame.render_widget(
        Paragraph::new(lines)
            .wrap(Wrap { trim: false })
            .scroll((scroll, 0)),
        inner,
    );
}

/// Prepend a styled prefix span to an owned `Line`.
fn prefix_line(prefix: &str, style: Style, line: Line<'static>) -> Line<'static> {
    let mut spans = Vec::with_capacity(line.spans.len() + 1);
    spans.push(Span::styled(prefix.to_string(), style));
    spans.extend(line.spans);
    let mut out = Line::from(spans);
    if let Some(align) = line.alignment {
        out = out.alignment(align);
    }
    out
}

/// Word-wrap `text` into display lines of at most `max_width` columns.
fn wrap_text(text: &str, max_width: usize) -> Vec<String> {
    wrap_text_with_first_width(text, max_width, max_width)
}

/// Word-wrap `text` using `first_width` for the first line and `rest_width` for continuation lines.
fn wrap_text_with_first_width(text: &str, first_width: usize, rest_width: usize) -> Vec<String> {
    let first_w = first_width.max(1);
    let rest_w = rest_width.max(1);
    let mut out: Vec<String> = Vec::new();

    for raw_line in text.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            if !out.is_empty() {
                out.push(String::new());
            }
            continue;
        }
        let mut current = String::new();
        let mut cur_w = 0usize;
        let mut limit = if out.is_empty() { first_w } else { rest_w };

        for word in trimmed.split_whitespace() {
            let w_len = UnicodeWidthStr::width(word);
            if cur_w == 0 {
                if w_len <= limit {
                    current.push_str(word);
                    cur_w = w_len;
                } else {
                    // Split overly long word by char width.
                    for ch in word.chars() {
                        let cw = UnicodeWidthChar::width(ch).unwrap_or(0);
                        if cur_w + cw > limit && cur_w > 0 {
                            out.push(current);
                            current = String::new();
                            cur_w = 0;
                            limit = rest_w;
                        }
                        current.push(ch);
                        cur_w += cw;
                    }
                }
            } else if cur_w + 1 + w_len <= limit {
                current.push(' ');
                current.push_str(word);
                cur_w += 1 + w_len;
            } else {
                out.push(current);
                current = String::new();
                cur_w = 0;
                limit = rest_w;
                if w_len <= limit {
                    current.push_str(word);
                    cur_w = w_len;
                } else {
                    for ch in word.chars() {
                        let cw = UnicodeWidthChar::width(ch).unwrap_or(0);
                        if cur_w + cw > limit && cur_w > 0 {
                            out.push(current);
                            current = String::new();
                            cur_w = 0;
                        }
                        current.push(ch);
                        cur_w += cw;
                    }
                }
            }
        }
        if !current.is_empty() {
            out.push(current);
        }
    }

    if out.is_empty() {
        out.push(String::new());
    }
    out
}

fn take_prefix_width(s: &str, max_width: usize) -> String {
    let mut out = String::new();
    let mut used = 0usize;
    for ch in s.chars() {
        let w = UnicodeWidthChar::width(ch).unwrap_or(0);
        if used + w > max_width {
            break;
        }
        out.push(ch);
        used += w;
    }
    out
}

fn take_suffix_width(s: &str, max_width: usize) -> String {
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

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;
    use std::sync::atomic::{AtomicU64, Ordering};

    use crossterm::event::{
        KeyCode, KeyEvent, KeyModifiers, MouseEvent, MouseEventKind,
    };
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    use unicode_width::UnicodeWidthStr;

    use super::WIDE_BREAKPOINT;
    use crate::app::{App, AppEffect};
    use crate::config::{ResolvedConfig, DEFAULT_WEB_URL};
    use crate::store::{BoardStore, DecisionAnswerInput};

    static DEC_UI_TEST_DIR_COUNTER: AtomicU64 = AtomicU64::new(1);

    fn temp_dir(label: &str) -> std::path::PathBuf {
        let n = DEC_UI_TEST_DIR_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "riftboard-tui-dec-ui-{label}-{}-{n}",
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

    fn seed_store(root: &Path, card_md: &str, row_toml: &str) -> BoardStore {
        let boards_dir = root.join("boards");
        let b1 = boards_dir.join("riftpipe");
        write_file(
            &b1.join("board.md"),
            "# Riftpipe\n\n- Todo\n- Doing\n- Done\n",
        );
        write_file(&b1.join("tickets/tk_dec1/card.md"), card_md);
        write_file(&b1.join("tickets/tk_dec1/row.toml"), row_toml);

        // Second card so queue bar/list shows >1 item.
        write_file(
            &b1.join("tickets/tk_dec2/card.md"),
            "# Second decision card\n\n## Decision: second\nPick one?\n\n1. Alpha\n2. Beta\n",
        );
        write_file(
            &b1.join("tickets/tk_dec2/row.toml"),
            "column = \"Todo\"\nposition = 1\ntag-owner-decision = true\n",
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
            initial_board: None,
            locked_board: None,
            initial_view: None,
        };
        BoardStore::load(cfg)
    }

    fn render_decisions(app: &App, store: &BoardStore, w: u16, h: u16) -> String {
        let backend = TestBackend::new(w, h);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal
            .draw(|f| crate::ui::render(f, app, store))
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

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn ctrl(c: char) -> KeyEvent {
        KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL)
    }

    #[test]
    fn renders_and_answers_multibyte_utf8_options_without_panicking() {
        let dir = temp_dir("utf8");
        let card_md = concat!(
            "# UTF-8 option crash regression 🚀\n\n",
            "## Decision: utf8-ui\n",
            "How should we handle multi-byte UTF-8 labels?\n\n",
            "1. Keep current UI — no change\n",
            "2. **(Recommended)** Switch route → fast path with 日本語 support\n",
            "3. Deploy binary 🚀 immediately\n",
        );
        let row_toml = "column = \"Doing\"\nposition = 0\ntag-owner-decision = true\n";
        let store = seed_store(&dir, card_md, row_toml);
        let mut app = App::new_decisions(&store);

        let rendered = render_decisions(&app, &store, 90, 30);
        assert!(rendered.contains("Keep current UI — no change"));
        assert!(rendered.contains("Switch route → fast path"));
        // Ratatui stores a placeholder space cell after double-width emoji like '🚀'.
        assert!(rendered.contains("Deploy binary 🚀") && rendered.contains("immediately"));

        // Press 'a' to answer option 1 (whose '—' straddles byte 17) — must not panic.
        let eff = app.handle_key(key(KeyCode::Char('a')), &store);
        match eff {
            AppEffect::AnswerDecision {
                slug,
                answer: DecisionAnswerInput::Option { number, label },
                ..
            } => {
                assert_eq!(number, 1);
                assert_eq!(label, "Keep current UI — no change");
                let formatted = riftboard_core::decisions::format_decision_option(
                    slug.as_deref(),
                    number,
                    &label,
                    None,
                );
                assert_eq!(
                    formatted,
                    "Decision [utf8-ui]: 1 (Keep current UI — no change)"
                );
            }
            other => panic!("expected AnswerDecision::Option, got {other:?}"),
        }

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn long_options_and_headers_wrap_without_horizontal_cutoff_at_55_90_130_cols() {
        let dir = temp_dir("wrap");
        let card_md = concat!(
            "# Refactor decisions TUI responsive layout with full multi-line header wrapping\n\n",
            "## Decision: responsive-layout-architecture\n",
            "Which wrapping strategy should we adopt across narrow and wide terminals?\n\n",
            "1. **(Recommended)** Use virtual line-level wrapping with exact prefix accounting so long continuation lines never clip against the right card border\n",
            "2. Keep narrow terminals compact by collapsing the queue into a one-line toggleable bar while dedicating full width to the question stage\n",
        );
        let row_toml = "column = \"Doing\"\nposition = 0\ntag-owner-decision = true\ntag-tui = true\ntag-layout = true\ntag-ux = true\n";
        let store = seed_store(&dir, card_md, row_toml);
        let mut app = App::new_decisions(&store);

        for width in [55u16, 90u16, 130u16] {
            let rendered = render_decisions(&app, &store, width, 40);

            // Header title, slug, and tags must wrap rather than truncate.
            assert!(
                rendered.contains("Refactor decisions TUI"),
                "width {width}: missing title start:\n{rendered}"
            );
            assert!(
                rendered.contains("header wrapping"),
                "width {width}: missing wrapped title tail:\n{rendered}"
            );
            assert!(
                rendered.contains("Decision: responsive-layout-architecture"),
                "width {width}: missing full decision slug:\n{rendered}"
            );
            assert!(
                rendered.contains("#ux"),
                "width {width}: missing wrapped tag #ux:\n{rendered}"
            );

            // Every key word of both long option labels must appear unbroken.
            for expected in [
                "virtual",
                "prefix",
                "accounting",
                "continuation",
                "never",
                "border",
                "toggleable",
                "dedicating",
                "question",
                "stage",
            ] {
                assert!(
                    rendered.contains(expected),
                    "width {width}: missing option word `{expected}`:\n{rendered}"
                );
            }

            // Option cards must retain intact rounded borders (no clipped right border).
            for line in rendered.lines() {
                if line.contains('╭') {
                    assert!(
                        line.contains('╮'),
                        "width {width}: clipped card top border: {line}"
                    );
                }
                if line.contains('╰') {
                    assert!(
                        line.contains('╯'),
                        "width {width}: clipped card bottom border: {line}"
                    );
                }
            }

            if width < WIDE_BREAKPOINT {
                // Narrow mode: compact 1-line queue bar with [l] toggle hint.
                assert!(
                    rendered.contains("[l] queue ▾"),
                    "width {width}: expected compact queue bar with [l] queue ▾:\n{rendered}"
                );
            } else {
                // Wide mode (>= 115 cols): side-by-side Queue pane always visible.
                assert!(
                    rendered.contains("Queue ("),
                    "width {width}: expected side-by-side Queue pane:\n{rendered}"
                );
            }
        }

        // Toggle narrow queue list open and closed with 'l' at 90 cols.
        let collapsed = render_decisions(&app, &store, 90, 30);
        assert!(collapsed.contains("[l] queue ▾"));
        app.handle_key(key(KeyCode::Char('l')), &store);
        let expanded = render_decisions(&app, &store, 90, 30);
        assert!(
            expanded.contains("Queue (") && expanded.contains("Second decision card"),
            "expected expanded queue list after pressing 'l':\n{expanded}"
        );
        app.handle_key(key(KeyCode::Char('l')), &store);
        let collapsed_again = render_decisions(&app, &store, 90, 30);
        assert!(collapsed_again.contains("[l] queue ▾"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn line_level_scrolling_reveals_tall_option_cards_via_keys_and_mouse() {
        let dir = temp_dir("scroll");
        let card_md = concat!(
            "# Tall options scroll test\n\n",
            "## Decision: tall-scroll\n",
            "Choose an option with extensive explanatory text that overflows a short viewport.\n\n",
            "1. **(Recommended)** FIRST_MARKER alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu nu xi omicron pi rho sigma tau upsilon phi chi psi omega FIRST_END_MARKER\n",
            "2. SECOND_MARKER one two three four five six seven eight nine ten eleven twelve thirteen fourteen fifteen sixteen seventeen eighteen nineteen twenty SECOND_END_MARKER\n",
            "3. THIRD_MARKER red orange yellow green blue indigo violet cyan magenta amber emerald crimson cobalt THIRD_END_MARKER\n",
        );
        let row_toml = "column = \"Doing\"\nposition = 0\ntag-owner-decision = true\n";
        let store = seed_store(&dir, card_md, row_toml);
        let mut app = App::new_decisions(&store);

        // Short terminal (55x16) so option cards definitely overflow vertically.
        let initial = render_decisions(&app, &store, 55, 16);
        assert!(
            initial.contains("FIRST_MARKER"),
            "expected first option visible initially:\n{initial}"
        );
        assert!(
            initial.contains("▼"),
            "expected downward scroll overflow indicator:\n{initial}"
        );
        assert!(
            !initial.contains("THIRD_END_MARKER"),
            "expected bottom of third option to be below viewport initially:\n{initial}"
        );

        let initial_scroll = app.decisions_mode.as_ref().unwrap().rendered_scroll.get();
        assert_eq!(initial_scroll, 0);

        // Down / j / Shift+J scroll down line-by-line (1 line at a time); Up / k / Shift+K scroll back.
        app.handle_key(key(KeyCode::Down), &store);
        let _ = render_decisions(&app, &store, 55, 16);
        assert_eq!(
            app.decisions_mode.as_ref().unwrap().rendered_scroll.get(),
            1,
            "expected Down arrow to scroll down by 1 line"
        );

        app.handle_key(key(KeyCode::Char('j')), &store);
        let _ = render_decisions(&app, &store, 55, 16);
        assert_eq!(
            app.decisions_mode.as_ref().unwrap().rendered_scroll.get(),
            2,
            "expected `j` to scroll down by 1 line"
        );

        app.handle_key(key(KeyCode::Char('J')), &store);
        let _ = render_decisions(&app, &store, 55, 16);
        assert_eq!(
            app.decisions_mode.as_ref().unwrap().rendered_scroll.get(),
            3,
            "expected Shift+J to scroll down by 1 line"
        );

        app.handle_key(key(KeyCode::Up), &store);
        let _ = render_decisions(&app, &store, 55, 16);
        assert_eq!(
            app.decisions_mode.as_ref().unwrap().rendered_scroll.get(),
            2,
            "expected Up arrow to scroll up by 1 line"
        );

        app.handle_key(key(KeyCode::Char('k')), &store);
        let _ = render_decisions(&app, &store, 55, 16);
        assert_eq!(
            app.decisions_mode.as_ref().unwrap().rendered_scroll.get(),
            1,
            "expected `k` to scroll up by 1 line"
        );

        app.handle_key(key(KeyCode::Char('K')), &store);
        let _ = render_decisions(&app, &store, 55, 16);
        assert_eq!(
            app.decisions_mode.as_ref().unwrap().rendered_scroll.get(),
            0,
            "expected Shift+K to scroll back up to 0"
        );

        // PgDn / Ctrl+d scrolls down smoothly and reveals lower options.
        app.handle_key(key(KeyCode::PageDown), &store);
        let _ = render_decisions(&app, &store, 55, 16);
        let after_pgdn = app.decisions_mode.as_ref().unwrap().rendered_scroll.get();
        assert!(after_pgdn > 0, "expected PageDown to advance scroll");

        app.handle_key(ctrl('d'), &store);
        let _ = render_decisions(&app, &store, 55, 16);
        let after_ctrld = app.decisions_mode.as_ref().unwrap().rendered_scroll.get();
        assert!(
            after_ctrld >= after_pgdn,
            "expected Ctrl+d to advance scroll"
        );

        // Mouse wheel down over detail pane scrolls further.
        let detail_area = app
            .decisions_mode
            .as_ref()
            .unwrap()
            .hit_map
            .borrow()
            .detail_area;
        let wheel_down = MouseEvent {
            kind: MouseEventKind::ScrollDown,
            column: detail_area.x + 2,
            row: detail_area.y + 2,
            modifiers: KeyModifiers::NONE,
        };
        for _ in 0..10 {
            app.handle_mouse(wheel_down, &store);
            let _ = render_decisions(&app, &store, 55, 16);
        }
        let scrolled_bottom = render_decisions(&app, &store, 55, 16);
        assert!(
            scrolled_bottom.contains("THIRD_END_MARKER"),
            "expected scrolling down to reveal THIRD_END_MARKER:\n{scrolled_bottom}"
        );
        assert!(
            scrolled_bottom.contains("▲"),
            "expected upward scroll indicator when scrolled down:\n{scrolled_bottom}"
        );

        // Home jumps back to top; End jumps straight to the bottom.
        app.handle_key(key(KeyCode::Home), &store);
        let _ = render_decisions(&app, &store, 55, 16);
        assert_eq!(
            app.decisions_mode.as_ref().unwrap().rendered_scroll.get(),
            0,
            "expected Home to jump back to top"
        );
        app.handle_key(key(KeyCode::End), &store);
        let jumped_bottom = render_decisions(&app, &store, 55, 16);
        assert!(
            jumped_bottom.contains("THIRD_END_MARKER"),
            "expected End key to jump to the bottom and reveal THIRD_END_MARKER:\n{jumped_bottom}"
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn clicking_partially_visible_something_else_card_scrolls_editor_into_view() {
        let dir = temp_dir("click-custom-scroll");
        let card_md = concat!(
            "# Custom editor mouse scroll regression\n\n",
            "## Decision: custom-click\n",
            "Pick an option or write a custom answer.\n\n",
            "1. Alpha option with enough words to wrap onto a second line at narrow widths\n",
            "2. Beta option with enough words to wrap onto a second line at narrow widths\n",
        );
        let row_toml = "column = \"Doing\"\nposition = 0\ntag-owner-decision = true\n";
        let store = seed_store(&dir, card_md, row_toml);
        let mut app = App::new_decisions(&store);

        // Find a viewport height where the `[S]` card (opt_idx == 2) is clipped to just its top 1 row.
        let mut target_h = None;
        for h in 12u16..30 {
            let _ = render_decisions(&app, &store, 55, h);
            let hit = app
                .decisions_mode
                .as_ref()
                .unwrap()
                .hit_map
                .borrow()
                .option_cards
                .iter()
                .find(|(_, idx)| *idx == 2)
                .map(|(rect, _)| *rect);
            if let Some(rect) = hit {
                if rect.height == 1 {
                    target_h = Some((h, rect));
                    break;
                }
            }
        }
        let (h, s_rect) = target_h.expect("expected a height where [S] card is 1 row tall at viewport bottom");

        // Click the visible top border row of `[S]`.
        let click = MouseEvent {
            kind: MouseEventKind::Down(crossterm::event::MouseButton::Left),
            column: s_rect.x + 2,
            row: s_rect.y,
            modifiers: KeyModifiers::NONE,
        };
        app.handle_mouse(click, &store);
        {
            let dec = app.decisions_mode.as_ref().unwrap();
            assert!(dec.custom_editor.is_some(), "expected custom editor to open");
            assert!(
                dec.scroll_to_highlight.get(),
                "expected mouse click on [S] to enable scroll_to_highlight"
            );
        }

        // Next render must auto-scroll so the `> ▏` input row is visible on screen.
        let rendered = render_decisions(&app, &store, 55, h);
        assert!(
            rendered.contains("> ▏") && rendered.contains("Type your custom decision"),
            "expected custom editor input row to be scrolled into view:\n{rendered}"
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn fallback_owner_decision_renders_full_markdown_attachments_and_comments_without_cutoff() {
        let dir = temp_dir("fallback-tk-23d5fe80");
        let card_md = concat!(
            "# Removed devices, part 2\n\n",
            "## Why\n",
            "Removed devices still show up with **stale provenance** in `riftpipe` sync state.\n\n",
            "## What\n",
            "Choose between **hard-delete** and *tombstone* retention for revoked device keys.\n\n",
            "## How\n",
            "Follow the two-phase revocation protocol in `plan-provenance-v2.md`.\n\n",
            "## Subtasks\n",
            "- [ ] Confirm retention window\n",
            "- [x] Draft provenance spec\n\n",
            "## Notes\n",
            "FINAL_NOTES_MARKER: needs owner sign-off before v0.2.4.\n",
        );
        let row_toml = "column = \"Doing\"\nposition = 0\ntag-owner-decision = true\n";
        let boards_dir = dir.join("boards");
        let board = boards_dir.join("riftpipe");
        write_file(&board.join("board.md"), "# Riftpipe\n\n- Todo\n- Doing\n- Done\n");
        write_file(&board.join("tickets/tk_23d5fe80/card.md"), card_md);
        write_file(&board.join("tickets/tk_23d5fe80/row.toml"), row_toml);
        write_file(
            &board.join("tickets/tk_23d5fe80/attachments/plan-provenance-v2.md"),
            "# Provenance v2\n",
        );
        write_file(
            &board.join("tickets/tk_23d5fe80/attachments/.DS_Store"),
            "hidden",
        );
        write_file(
            &board.join("tickets/tk_23d5fe80/comments/2026-12-21T14-00-00.000Z__alice.md"),
            "Recommend **tombstone** with `30d` TTL — COMMENT_BODY_MARKER.\n",
        );
        let rb_cfg = dir.join("config/riftboard");
        let rp_cfg = dir.join("config/riftpipe");
        fs::create_dir_all(&rb_cfg).unwrap();
        fs::create_dir_all(&rp_cfg).unwrap();
        let store = BoardStore::load(ResolvedConfig {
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
        });

        let stored = store.get_card("riftpipe", "tk_23d5fe80").unwrap();
        assert_eq!(stored.attachments, vec!["plan-provenance-v2.md"]);

        let mut app = App::new_decisions(&store);
        let top = render_decisions(&app, &store, 74, 20);
        // Must render markdown (stripping raw ** and ` markers) and NOT flatten
        // the headings into one crushed 3-line paragraph.
        assert!(
            !top.contains("**stale provenance**") && !top.contains("`riftpipe`"),
            "expected rendered markdown without raw ** or `:\n{top}"
        );
        assert!(
            !top.lines().any(|l| l.contains("Why") && l.contains("What")),
            "expected headings to remain separate lines rather than flattened:\n{top}"
        );
        assert!(
            top.contains("stale provenance"),
            "expected top of card description visible at scroll=0:\n{top}"
        );

        // Regression: Up/Down and j/k must scroll fallback cards that have no numbered options.
        assert_eq!(app.decisions_mode.as_ref().unwrap().rendered_scroll.get(), 0);
        app.handle_key(key(KeyCode::Down), &store);
        let _ = render_decisions(&app, &store, 74, 20);
        assert_eq!(
            app.decisions_mode.as_ref().unwrap().rendered_scroll.get(),
            1,
            "expected Down arrow to scroll fallback card by 1 line"
        );
        app.handle_key(key(KeyCode::Char('j')), &store);
        let _ = render_decisions(&app, &store, 74, 20);
        assert_eq!(
            app.decisions_mode.as_ref().unwrap().rendered_scroll.get(),
            2,
            "expected `j` to scroll fallback card by 1 line"
        );
        app.handle_key(key(KeyCode::Up), &store);
        app.handle_key(key(KeyCode::Char('k')), &store);
        let _ = render_decisions(&app, &store, 74, 20);
        assert_eq!(
            app.decisions_mode.as_ref().unwrap().rendered_scroll.get(),
            0,
            "expected Up + `k` to scroll fallback card back to top"
        );

        // Scroll through the entire fallback card to verify all sections, attachments, comments, and [S].
        let mut all_frames = top;
        for _ in 0..8 {
            app.handle_key(key(KeyCode::PageDown), &store);
            all_frames.push('\n');
            all_frames.push_str(&render_decisions(&app, &store, 74, 20));
        }
        for needle in [
            "Why",
            "What",
            "How",
            "FINAL_NOTES_MARKER",
            "Attachments (1)",
            "plan-provenance-v2.md",
            "Comments (1)",
            "alice",
            "COMMENT_BODY_MARKER",
            "Something else",
        ] {
            assert!(
                all_frames.contains(needle),
                "expected fallback stage to contain `{needle}` across scrolled frames:\n{all_frames}"
            );
        }
        assert!(
            !all_frames.contains(".DS_Store"),
            "hidden dotfile attachment should not be shown:\n{all_frames}"
        );

        // Open `[v] Card context` overlay and verify attachments + markdown render cleanly.
        app.handle_key(key(KeyCode::Char('v')), &store);
        let ctx = render_decisions(&app, &store, 80, 32);
        assert!(
            ctx.contains("plan-provenance-v2.md") && ctx.contains("stale provenance"),
            "expected context overlay to show attachment and markdown description:\n{ctx}"
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn structured_option_cards_render_inline_markdown_with_intact_borders_at_50_cols() {
        let dir = temp_dir("opt-md-50");
        let card_md = concat!(
            "# Markdown option cards\n\n",
            "## Decision: md-renderer\n",
            "Should we use **`tui-markdown`** with *pure Rust* wrapping?\n\n",
            "1. **(Recommended)** Use `tui-markdown` — **bold** and *italic* with zero C deps\n",
            "2. Keep plain text with `Wrap` only\n",
        );
        let row_toml = "column = \"Doing\"\nposition = 0\ntag-owner-decision = true\n";
        let store = seed_store(&dir, card_md, row_toml);
        let app = App::new_decisions(&store);
        let rendered = render_decisions(&app, &store, 50, 24);

        assert!(
            !rendered.contains("**bold**") && !rendered.contains("`tui-markdown`"),
            "expected raw markdown delimiters to be formatted:\n{rendered}"
        );
        assert!(
            rendered.contains("tui-markdown") && rendered.contains("bold") && rendered.contains("italic"),
            "expected formatted inline text to be visible:\n{rendered}"
        );

        // Verify every rounded option-card border row has balanced borders and identical width.
        let mut expected_border_w: Option<usize> = None;
        let mut saw_card_rows = 0usize;
        for line in rendered.lines() {
            let trimmed = line.trim();
            if trimmed.starts_with('╭') && trimmed.ends_with('╮') {
                let w = UnicodeWidthStr::width(trimmed);
                if w > 10 {
                    expected_border_w = Some(w);
                }
            }
            if trimmed.starts_with('│') && (trimmed.contains("[A]") || trimmed.contains("[B]") || trimmed.contains("tui-markdown")) {
                saw_card_rows += 1;
                assert!(
                    trimmed.ends_with('│'),
                    "option card row lost right border `│` at 50 cols: `{line}`\nfull:\n{rendered}"
                );
                if let Some(exp_w) = expected_border_w {
                    let row_w = UnicodeWidthStr::width(trimmed);
                    assert_eq!(
                        row_w, exp_w,
                        "option card row width ({row_w}) diverged from border width ({exp_w}): `{line}`"
                    );
                }
            }
        }
        assert!(saw_card_rows >= 2, "expected option card rows in render:\n{rendered}");

        let _ = fs::remove_dir_all(&dir);
    }
}
