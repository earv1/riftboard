//! Dedicated full-screen `ratatui` GUI for `riftboard-tui --decisions`.
//!
//! Two-pane responsive layout (wide >= 88 cols: left per-question queue + right question stage;
//! narrow < 88 cols: stacked queue + stage) with rounded `[A]`/`[B]`/`[C]`/`[S] Something else…`
//! option cards, inline cursor-aware custom editor, clickable board filter pills, live sync badge,
//! 10-second undo toast, and scrollable card-context overlay.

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
use crate::store::{BoardStore, SyncBadge};
use crate::ui::{single_line, sync_badge_style, truncate_width};

const WIDE_BREAKPOINT: u16 = 88;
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

    let chunks = if has_toast {
        Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(1), // title + progress + sync badge
                Constraint::Length(1), // board filter pills
                Constraint::Min(3),    // main body
                Constraint::Length(1), // undo toast / confirm / status
                Constraint::Length(1), // footer key hints
            ])
            .split(area)
    } else {
        Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(1), // title + progress + sync badge
                Constraint::Length(1), // board filter pills
                Constraint::Min(3),    // main body
                Constraint::Length(0), // no toast
                Constraint::Length(1), // footer key hints
            ])
            .split(area)
    };

    render_top_header(frame, chunks[0], state, store);
    render_board_pills(frame, chunks[1], state, &mut hit_map);

    if state.items.is_empty() {
        render_empty_state(frame, chunks[2], app, state, store);
    } else if chunks[2].width >= WIDE_BREAKPOINT {
        let queue_w = (chunks[2].width * 32 / 100).clamp(28, 42);
        let panes = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Length(queue_w), Constraint::Min(40)])
            .split(chunks[2]);
        render_queue_pane(frame, panes[0], state, true, &mut hit_map);
        render_detail_pane(frame, panes[1], state, store, &mut hit_map);
    } else {
        let queue_h = (state.items.len() as u16 + 2)
            .clamp(3, 6)
            .min((chunks[2].height / 3).max(3));
        let panes = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Length(queue_h), Constraint::Min(4)])
            .split(chunks[2]);
        render_queue_pane(frame, panes[0], state, false, &mut hit_map);
        render_detail_pane(frame, panes[1], state, store, &mut hit_map);
    }

    if has_toast && chunks[3].height > 0 {
        render_toast_bar(frame, chunks[3], app, &mut hit_map);
    }
    render_footer(frame, chunks[4], app, state);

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

    let title = " ⚖ Decisions ";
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
    let title_w = UnicodeWidthStr::width(title);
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
        format!(
            "No boards found in {}. Pass --dir or join a board.",
            store.config.boards_dir.display()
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
    hit_map: &mut DecisionsHitMap,
) {
    hit_map.queue_area = area;

    let title = format!(
        " Queue ({}/{}) ",
        state.selected_index.saturating_add(1).min(state.items.len()),
        state.items.len()
    );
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
            let id_str = format!("{}/{}", item.board, item.card_id);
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
            let label = match item.slug.as_deref() {
                Some(s) => format!("{}/{} [{s}] {}", item.board, item.card_id, single_line(&item.card_title)),
                None => format!("{}/{} {}", item.board, item.card_id, single_line(&item.card_title)),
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

fn render_detail_pane(
    frame: &mut Frame,
    area: Rect,
    state: &DecisionsState,
    store: &BoardStore,
    hit_map: &mut DecisionsHitMap,
) {
    hit_map.detail_area = area;
    if area.width < 6 || area.height < 5 {
        return;
    }

    let Some(item) = state.selected_item() else {
        return;
    };

    // Split right stage into rounded card header (4 lines) + scrollable question & options stage.
    let header_h = 4u16.min(area.height.saturating_sub(2));
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(header_h), Constraint::Min(2)])
        .split(area);

    render_card_header(frame, chunks[0], item, store, hit_map);
    render_question_stage(frame, chunks[1], item, state, hit_map);
}

fn render_card_header(
    frame: &mut Frame,
    area: Rect,
    item: &DecisionItem,
    store: &BoardStore,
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
    let width = inner.width as usize;

    // Line 1: board/card_id · Column · Title     [v] Card context
    let ctx_btn = " [v] Card context ";
    let ctx_w = UnicodeWidthStr::width(ctx_btn);
    let show_btn = width > ctx_w + 12;

    let id_text = format!("{}/{}", item.board, item.card_id);
    let col_text = format!(" [{}]", item.column);
    let title_clean = single_line(&item.card_title);

    let left_budget = if show_btn {
        width.saturating_sub(ctx_w + 2)
    } else {
        width
    };
    let prefix_w = UnicodeWidthStr::width(id_text.as_str())
        + UnicodeWidthStr::width(col_text.as_str())
        + 2;
    let title_budget = left_budget.saturating_sub(prefix_w);
    let title_trunc = truncate_width(&title_clean, title_budget);

    let mut line1_spans = vec![
        Span::styled(
            id_text.clone(),
            Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(col_text.clone(), Style::default().fg(Color::Yellow)),
        Span::raw("  "),
        Span::styled(
            title_trunc.clone(),
            Style::default()
                .fg(Color::White)
                .add_modifier(Modifier::BOLD),
        ),
    ];

    if show_btn {
        let left_used = UnicodeWidthStr::width(id_text.as_str())
            + UnicodeWidthStr::width(col_text.as_str())
            + 2
            + UnicodeWidthStr::width(title_trunc.as_str());
        let pad = width.saturating_sub(left_used + ctx_w);
        if pad > 0 {
            line1_spans.push(Span::raw(" ".repeat(pad)));
        }
        let btn_x = inner.x.saturating_add((left_used + pad) as u16);
        hit_map.context_toggle = Some(Rect::new(btn_x, inner.y, ctx_w as u16, 1));
        line1_spans.push(Span::styled(
            ctx_btn,
            Style::default()
                .fg(Color::Cyan)
                .bg(BG_PILL_INACTIVE)
                .add_modifier(Modifier::BOLD),
        ));
    }

    let mut lines = vec![Line::from(line1_spans)];

    // Line 2: decision slug + (Question i of N on card) + tags
    if inner.height >= 2 {
        let mut line2_spans: Vec<Span> = Vec::new();
        let slug_label = match item.slug.as_deref() {
            Some(s) => format!("Decision: {s}"),
            None if item.fallback => "#owner-decision (free-text)".to_string(),
            None => "Decision".to_string(),
        };
        line2_spans.push(Span::styled(
            slug_label,
            Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        ));
        if item.total_on_card > 1 {
            line2_spans.push(Span::styled(
                format!("  ({} of {} on card)", item.index_on_card, item.total_on_card),
                Style::default().fg(Color::Yellow),
            ));
        }
        if let Some(stored) = store.get_card(&item.board, &item.card_id) {
            if !stored.card.tags.is_empty() {
                let tags_str = stored
                    .card
                    .tags
                    .iter()
                    .map(|t| format!("#{t}"))
                    .collect::<Vec<_>>()
                    .join(" ");
                line2_spans.push(Span::styled(
                    format!("  {tags_str}"),
                    Style::default().fg(Color::DarkGray),
                ));
            }
        }
        lines.push(Line::from(line2_spans));
    }

    frame.render_widget(Paragraph::new(lines), inner);
}

fn render_question_stage(
    frame: &mut Frame,
    area: Rect,
    item: &DecisionItem,
    state: &DecisionsState,
    hit_map: &mut DecisionsHitMap,
) {
    if area.width < 6 || area.height < 2 {
        return;
    }

    let pad_x: u16 = if area.width >= 44 { 1 } else { 0 };
    let content_x = area.x.saturating_add(pad_x);
    let content_w = area.width.saturating_sub(pad_x * 2);
    if content_w < 4 {
        return;
    }

    // 1. Prepare wrapped question prompt lines.
    let prompt_text = if !item.question.trim().is_empty() {
        item.question.trim().to_string()
    } else if item.fallback {
        "No structured options on this card. Press [v] for full card context or [S] to write your decision."
            .to_string()
    } else {
        "Choose an option below or press [S] to write a custom answer:".to_string()
    };
    let prompt_lines = wrap_text(&prompt_text, content_w.saturating_sub(2) as usize);

    // Build virtual blocks with (virtual_y, height).
    let mut cursor_y: i32 = 1; // 1 line top breathing room
    let prompt_start = cursor_y;
    let prompt_h = prompt_lines.len().max(1) as i32;
    cursor_y += prompt_h + 1; // 1 blank line after prompt

    // 2. Option cards (`0..item.options.len()`).
    struct CardLayout {
        opt_idx: usize,
        v_y: i32,
        height: i32,
        wrapped_body: Vec<String>,
        badge: String,
        is_recommended: bool,
    }

    let mut card_layouts: Vec<CardLayout> = Vec::with_capacity(item.options.len());
    let inner_card_w = content_w.saturating_sub(4).max(1) as usize;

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

        let prefix_w = UnicodeWidthStr::width(badge.as_str())
            + 2
            + if is_rec {
                UnicodeWidthStr::width(" ★ Recommended ") + 1
            } else {
                0
            };
        let first_w = inner_card_w.saturating_sub(prefix_w).max(12);
        let wrapped = wrap_text_with_first_width(&body_text, first_w, inner_card_w);
        let h = (wrapped.len().max(1) as i32) + 2; // top + bottom rounded border
        card_layouts.push(CardLayout {
            opt_idx: idx,
            v_y: cursor_y,
            height: h,
            wrapped_body: wrapped,
            badge,
            is_recommended: is_rec,
        });
        cursor_y += h;
    }

    // 3. `[S] Something else…` card at bottom.
    let something_idx = item.options.len();
    let something_v_y = cursor_y;
    let something_h: i32 = if state.custom_editor.is_some() { 4 } else { 3 };
    cursor_y += something_h;

    let total_virtual_h = cursor_y.max(1) as u16;
    let max_scroll = total_virtual_h.saturating_sub(area.height);
    let scroll = state.detail_scroll.min(max_scroll) as i32;

    // Helper: clip a virtual vertical band into `area` screen coordinates.
    let clip_rect = |v_y: i32, h: i32| -> Option<(Rect, usize)> {
        let screen_y_start = v_y - scroll;
        let screen_y_end = screen_y_start + h;
        if screen_y_end <= 0 || screen_y_start >= area.height as i32 {
            return None;
        }
        let clipped_top = screen_y_start.max(0) as u16;
        let clipped_bot = screen_y_end.min(area.height as i32) as u16;
        let skip_lines = (-screen_y_start).max(0) as usize;
        Some((
            Rect::new(
                content_x,
                area.y.saturating_add(clipped_top),
                content_w,
                clipped_bot.saturating_sub(clipped_top),
            ),
            skip_lines,
        ))
    };

    // Render wrapped question prompt.
    if let Some((rect, skip)) = clip_rect(prompt_start, prompt_h) {
        let lines: Vec<Line> = prompt_lines
            .iter()
            .skip(skip)
            .take(rect.height as usize)
            .map(|l| {
                Line::from(vec![
                    Span::raw(" "),
                    Span::styled(
                        l.clone(),
                        Style::default()
                            .fg(Color::White)
                            .add_modifier(Modifier::BOLD),
                    ),
                ])
            })
            .collect();
        frame.render_widget(Paragraph::new(lines), rect);
    }

    // Render each `[A]`/`[B]`/`[C]` option card.
    for card in &card_layouts {
        let Some((rect, skip)) = clip_rect(card.v_y, card.height) else {
            continue;
        };
        hit_map.option_cards.push((rect, card.opt_idx));

        let is_highlighted =
            state.highlighted_option == card.opt_idx && state.custom_editor.is_none();

        let border_color = if is_highlighted {
            Color::Cyan
        } else if card.is_recommended {
            EMERALD
        } else {
            BORDER_NORMAL
        };
        let bg = if is_highlighted {
            BG_CARD_ACTIVE
        } else {
            Color::Reset
        };

        // Full card fits vertically (no clipping) -> render bordered rounded widget cleanly.
        if skip == 0 && rect.height == card.height as u16 {
            let block = Block::default()
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .border_style(
                    Style::default()
                        .fg(border_color)
                        .add_modifier(if is_highlighted {
                            Modifier::BOLD
                        } else {
                            Modifier::empty()
                        }),
                )
                .style(Style::default().bg(bg));
            let inner = block.inner(rect);
            frame.render_widget(block, rect);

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

            let mut lines: Vec<Line> = Vec::with_capacity(card.wrapped_body.len());
            for (li, text_line) in card.wrapped_body.iter().enumerate() {
                if li == 0 {
                    let mut spans = vec![
                        Span::styled(" ", Style::default().bg(bg)),
                        Span::styled(card.badge.clone(), badge_style),
                        Span::styled(" ", Style::default().bg(bg)),
                    ];
                    if card.is_recommended {
                        spans.push(Span::styled(
                            " ★ Recommended ",
                            Style::default()
                                .fg(Color::Black)
                                .bg(EMERALD)
                                .add_modifier(Modifier::BOLD),
                        ));
                        spans.push(Span::styled(" ", Style::default().bg(bg)));
                    }
                    spans.push(Span::styled(
                        text_line.clone(),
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
                    ));
                    lines.push(Line::from(spans));
                } else {
                    lines.push(Line::from(vec![
                        Span::styled("     ", Style::default().bg(bg)),
                        Span::styled(
                            text_line.clone(),
                            Style::default()
                                .fg(if is_highlighted {
                                    Color::White
                                } else {
                                    Color::Gray
                                })
                                .bg(bg),
                        ),
                    ]));
                }
            }
            frame.render_widget(Paragraph::new(lines).style(Style::default().bg(bg)), inner);
        } else {
            // Partially clipped at top/bottom edge while scrolling: render compact visible lines.
            let line = Line::from(vec![
                Span::styled(" ", Style::default().bg(bg)),
                Span::styled(
                    card.badge.clone(),
                    Style::default()
                        .fg(Color::Cyan)
                        .bg(bg)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(" ", Style::default().bg(bg)),
                Span::styled(
                    card.wrapped_body.first().cloned().unwrap_or_default(),
                    Style::default().fg(Color::White).bg(bg),
                ),
            ]);
            frame.render_widget(Paragraph::new(line).style(Style::default().bg(bg)), rect);
        }
    }

    // Render `[S] Something else…` card (or active inline custom editor).
    if let Some((rect, skip)) = clip_rect(something_v_y, something_h) {
        hit_map.option_cards.push((rect, something_idx));
        render_something_else_card(
            frame,
            rect,
            skip == 0 && rect.height == something_h as u16,
            state.highlighted_option == something_idx,
            state.custom_editor.as_ref(),
        );
    }
}

fn render_something_else_card(
    frame: &mut Frame,
    rect: Rect,
    full_fit: bool,
    is_highlighted: bool,
    editor: Option<&CustomAnswerEditor>,
) {
    if let Some(ed) = editor {
        let block = Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(
                Style::default()
                    .fg(Color::Yellow)
                    .add_modifier(Modifier::BOLD),
            )
            .title(Span::styled(
                " [S] Custom answer — Enter to submit · Esc to cancel ",
                Style::default()
                    .fg(Color::Yellow)
                    .add_modifier(Modifier::BOLD),
            ))
            .style(Style::default().bg(BG_CARD_EDITOR));

        if !full_fit {
            let line = Line::from(Span::styled(
                format!(" > {}▏", ed.buffer),
                Style::default().fg(Color::White).bg(BG_CARD_EDITOR),
            ));
            frame.render_widget(Paragraph::new(line), rect);
            return;
        }

        let inner = block.inner(rect);
        frame.render_widget(block, rect);
        if inner.width == 0 || inner.height == 0 {
            return;
        }

        let prompt = " > ";
        let avail = inner.width as usize;
        let text_budget = avail.saturating_sub(UnicodeWidthStr::width(prompt) + 1).max(1);

        let before = &ed.buffer[..ed.cursor];
        let after = &ed.buffer[ed.cursor..];
        let before_w = UnicodeWidthStr::width(before);

        // Horizontal scroll window so cursor is always visible.
        let (vis_before, vis_after) = if before_w <= text_budget {
            let rem = text_budget.saturating_sub(before_w);
            (before.to_string(), take_prefix_width(after, rem))
        } else {
            let tail = take_suffix_width(before, text_budget);
            (tail, String::new())
        };

        let input_line = if ed.buffer.is_empty() {
            Line::from(vec![
                Span::styled(
                    prompt,
                    Style::default()
                        .fg(Color::Yellow)
                        .bg(BG_CARD_EDITOR)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    "▏",
                    Style::default()
                        .fg(Color::Yellow)
                        .bg(BG_CARD_EDITOR)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    "Type your custom decision…",
                    Style::default().fg(Color::DarkGray).bg(BG_CARD_EDITOR),
                ),
            ])
        } else {
            Line::from(vec![
                Span::styled(
                    prompt,
                    Style::default()
                        .fg(Color::Yellow)
                        .bg(BG_CARD_EDITOR)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    vis_before,
                    Style::default().fg(Color::White).bg(BG_CARD_EDITOR),
                ),
                Span::styled(
                    "▏",
                    Style::default()
                        .fg(Color::Yellow)
                        .bg(BG_CARD_EDITOR)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    vis_after,
                    Style::default().fg(Color::White).bg(BG_CARD_EDITOR),
                ),
            ])
        };

        frame.render_widget(
            Paragraph::new(input_line).style(Style::default().bg(BG_CARD_EDITOR)),
            inner,
        );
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

    if !full_fit {
        let line = Line::from(vec![
            Span::styled(" [S] ", Style::default().fg(Color::Yellow).bg(bg)),
            Span::styled("Something else…", Style::default().fg(Color::Gray).bg(bg)),
        ]);
        frame.render_widget(Paragraph::new(line), rect);
        return;
    }

    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(
            Style::default()
                .fg(border_color)
                .add_modifier(if is_highlighted {
                    Modifier::BOLD
                } else {
                    Modifier::empty()
                }),
        )
        .style(Style::default().bg(bg));
    let inner = block.inner(rect);
    frame.render_widget(block, rect);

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

    let line = Line::from(vec![
        Span::styled(" ", Style::default().bg(bg)),
        Span::styled("[S]", badge_style),
        Span::styled(" ", Style::default().bg(bg)),
        Span::styled(
            "Something else…",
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
        Span::styled(
            "  (write a custom answer)",
            Style::default().fg(Color::DarkGray).bg(bg),
        ),
    ]);
    frame.render_widget(Paragraph::new(line).style(Style::default().bg(bg)), inner);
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

fn render_footer(frame: &mut Frame, area: Rect, app: &App, state: &DecisionsState) {
    let width = area.width as usize;
    let hints = if state.context_open {
        " ↑↓/j/k/PgUp/PgDn scroll · v/Space/Esc close context "
    } else if state.custom_editor.is_some() {
        " Type custom answer · ←→/Home/End cursor · Enter submit · Esc cancel "
    } else if app.pending_confirm.is_some() {
        " y/Enter confirm · n/Esc cancel "
    } else if state.items.is_empty() {
        " u undo · r rescan · click board pills · q quit "
    } else {
        " a-c/1-9 pick · ↑↓+Enter · y rec · s custom · ←→/Tab switch · v context · u undo · q quit "
    };

    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(
            truncate_width(hints, width),
            Style::default().fg(Color::Gray).bg(BG_HEADER),
        )))
        .style(Style::default().bg(BG_HEADER)),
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

        if stored.card.description.trim().is_empty() {
            lines.push(Line::from(Span::styled(
                "(no card description)",
                Style::default().fg(Color::DarkGray),
            )));
        } else {
            for raw in stored.card.description.lines() {
                let style = if raw.starts_with("## ") || raw.starts_with("# ") {
                    Style::default()
                        .fg(Color::Cyan)
                        .add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(Color::White)
                };
                lines.push(Line::from(Span::styled(raw.to_string(), style)));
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
            "─".repeat(inner.width as usize),
            Style::default().fg(BORDER_NORMAL),
        )));

        if stored.comments.is_empty() {
            lines.push(Line::from(Span::styled(
                "(no comments yet)",
                Style::default().fg(Color::DarkGray),
            )));
        } else {
            for comment in &stored.comments {
                lines.push(Line::from(vec![
                    Span::styled(
                        comment.author.clone(),
                        Style::default()
                            .fg(Color::Cyan)
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(
                        format!("  {}", comment.ts),
                        Style::default().fg(Color::DarkGray),
                    ),
                ]));
                for cl in comment.text.lines() {
                    lines.push(Line::from(Span::styled(
                        format!("  {cl}"),
                        Style::default().fg(Color::Gray),
                    )));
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
