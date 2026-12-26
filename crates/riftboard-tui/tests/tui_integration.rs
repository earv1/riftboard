//! End-to-end integration tests for `riftboard-tui`:
//! - `App` key navigation, group folding, search, board picker, detail + seen marking
//! - Live `BoardWatcher` (`notify` + debounce) reacting to on-disk card edits
//! - `TestBackend` narrow-pane rendering at 64×24 and 80×40 across grouped & board views

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::backend::TestBackend;
use ratatui::Terminal;
use riftboard_tui::app::{App, AppEffect, InputMode, ListRow, Overlay, Screen};
use riftboard_tui::config::ResolvedConfig;
use riftboard_tui::store::{BoardStore, BoardWatcher};
use riftboard_tui::ui;

static INT_DIR_COUNTER: AtomicU64 = AtomicU64::new(1);

fn temp_dir(label: &str) -> PathBuf {
    let n = INT_DIR_COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "riftboard-tui-int-{label}-{}-{n}",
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

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn ctrl(c: char) -> KeyEvent {
    KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL)
}

fn make_config(root: &Path) -> ResolvedConfig {
    ResolvedConfig {
        boards_dir: root.join("boards"),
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
    }
}

fn seed_two_boards(root: &Path) -> BoardStore {
    let boards = root.join("boards");
    let a = boards.join("alpha");
    write_file(&a.join("board.md"), "# Alpha\n\n- Todo\n- Doing\n- Done\n");
    write_file(
        &a.join("tickets/tk_a1/card.md"),
        "# Alpha decision task\n\n## Decision\nPick transport?\n\n1. QUIC (recommended)\n2. TCP\n",
    );
    write_file(
        &a.join("tickets/tk_a1/row.toml"),
        "column = \"Doing\"\nposition = 0\ntag-owner-decision = true\n",
    );
    write_file(
        &a.join("tickets/tk_a2/card.md"),
        "# Alpha backlog item\n\nSome notes.\n",
    );
    write_file(
        &a.join("tickets/tk_a2/row.toml"),
        "column = \"Todo\"\nposition = 0\n",
    );

    let b = boards.join("beta");
    write_file(&b.join("board.md"), "# Beta\n\n- Todo\n- Done\n");
    write_file(
        &b.join("tickets/tk_b1/card.md"),
        "# Beta triage item\n\nNeeds review.\n",
    );
    write_file(
        &b.join("tickets/tk_b1/row.toml"),
        "column = \"Todo\"\nposition = 0\ntag-ungroomed = true\n",
    );

    BoardStore::load(make_config(root))
}

fn render_text(app: &App, store: &BoardStore, w: u16, h: u16) -> String {
    let backend = TestBackend::new(w, h);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal.draw(|f| ui::render(f, app, store)).unwrap();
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
fn app_navigation_search_folding_picker_detail_and_quit() {
    let root = temp_dir("app-nav");
    // Seed a custom multi-view tui.toml to verify Tab/BackTab switching and grouped folding.
    write_file(
        &root.join("config/tui.toml"),
        "default_view = \"board\"\n\n\
         [[view]]\nid = \"board\"\nname = \"Board\"\nkind = \"board\"\nsort = \"board\"\ngroup_by = \"column\"\n\n\
         [[view]]\nid = \"grouped\"\nname = \"All\"\nkind = \"list\"\nsort = \"updated\"\ndesc = true\ngroup_by = \"board\"\n",
    );
    let mut store = seed_two_boards(&root);
    let mut app = App::new(&store);

    // Default view is Board (index 0); switch through tabs.
    let initial_view = app.active_view;
    app.handle_key(key(KeyCode::Tab), &store);
    assert_ne!(app.active_view, initial_view);
    app.handle_key(key(KeyCode::BackTab), &store);
    assert_eq!(app.active_view, initial_view);
    // Jump to "All" or a grouped view by number (4 = All in default builtins, or find grouped view).
    let grouped_idx = store
        .tui_config
        .views
        .iter()
        .position(|v| v.group_by != riftboard_core::views::GroupBy::None && v.kind != riftboard_core::views::ViewKind::Board)
        .expect("default tui config has at least one grouped view");
    app.handle_key(
        key(KeyCode::Char(char::from_digit((grouped_idx + 1) as u32, 10).unwrap())),
        &store,
    );
    assert_eq!(app.active_view, grouped_idx);

    // Verify rendering at 64x24 and 80x40 on grouped view.
    let g64 = render_text(&app, &store, 64, 24);
    assert!(!g64.trim().is_empty());
    let g80 = render_text(&app, &store, 80, 40);
    assert!(!g80.trim().is_empty());

    // Jump to top (should be a GroupHeader) and collapse/expand with Enter.
    app.handle_key(key(KeyCode::Char('g')), &store);
    if matches!(app.rows.first(), Some(ListRow::GroupHeader { .. })) {
        let count_before = app.rows.len();
        app.handle_key(key(KeyCode::Enter), &store);
        assert!(app.rows.len() < count_before, "collapsing group header hides its cards");
        let collapsed_frame = render_text(&app, &store, 64, 24);
        assert!(collapsed_frame.contains('▸'));
        app.handle_key(key(KeyCode::Enter), &store);
        assert_eq!(app.rows.len(), count_before, "re-expanding restores rows");
    }

    // Incremental search.
    app.handle_key(key(KeyCode::Char('/')), &store);
    assert_eq!(app.input_mode, InputMode::Search);
    for ch in "Beta".chars() {
        app.handle_key(key(KeyCode::Char(ch)), &store);
    }
    app.handle_key(key(KeyCode::Enter), &store);
    assert_eq!(app.input_mode, InputMode::Normal);
    assert_eq!(app.search_query, "Beta");

    // Esc clears search query.
    app.handle_key(key(KeyCode::Esc), &store);
    assert!(app.search_query.is_empty());

    // Board picker switches to beta in Board view.
    app.handle_key(key(KeyCode::Char('b')), &store);
    assert!(matches!(app.overlay, Overlay::BoardPicker { .. }));
    app.handle_key(key(KeyCode::Char('j')), &store);
    app.handle_key(key(KeyCode::Enter), &store);
    assert_eq!(app.overlay, Overlay::None);
    assert_eq!(app.active_board.as_deref(), Some("beta"));

    // Open selected card (tk_b1) -> Detail screen + MarkSeen effect.
    let eff = app.handle_key(key(KeyCode::Enter), &store);
    assert_eq!(
        eff,
        AppEffect::MarkSeen {
            board: "beta".to_string(),
            card_id: "tk_b1".to_string(),
        }
    );
    assert!(matches!(
        app.screen,
        Screen::Detail {
            ref board,
            ref card_id,
            scroll: 0,
            ..
        } if board == "beta" && card_id == "tk_b1"
    ));

    // Apply MarkSeen to store and confirm persistence.
    store.mark_card_seen("beta", "tk_b1").unwrap();
    assert!(store.config.seen_path.exists());

    // Scroll detail & reload & close.
    app.handle_key(key(KeyCode::Char('j')), &store);
    assert_eq!(app.handle_key(key(KeyCode::Char('r')), &store), AppEffect::ForceRescan);
    app.handle_key(key(KeyCode::Esc), &store);
    assert_eq!(app.screen, Screen::List);

    // Help overlay + Quit.
    app.handle_key(key(KeyCode::Char('?')), &store);
    assert_eq!(app.overlay, Overlay::Help);
    app.handle_key(key(KeyCode::Esc), &store);
    assert_eq!(app.overlay, Overlay::None);
    assert_eq!(app.handle_key(key(KeyCode::Char('q')), &store), AppEffect::Quit);
    assert_eq!(app.handle_key(ctrl('c'), &store), AppEffect::Quit);

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn live_notify_watcher_detects_card_edit_and_reloads_incrementally() {
    let root = temp_dir("watcher");
    let mut store = seed_two_boards(&root);
    let mut watcher = BoardWatcher::start(&store).expect("watcher starts");

    // Mutate alpha/tickets/tk_a2/card.md on disk.
    let card_path = root.join("boards/alpha/tickets/tk_a2/card.md");
    write_file(&card_path, "# Alpha backlog item UPDATED\n\nLive edit.\n");

    let deadline = Instant::now() + Duration::from_secs(3);
    let mut observed = false;
    while Instant::now() < deadline {
        if let Some(batch) = watcher.poll_batch(&store) {
            let outcome = store.apply_watch_batch(&batch);
            if outcome.cards_changed || outcome.boards_changed {
                if let Some(c) = store.get_card("alpha", "tk_a2") {
                    if c.card.title == "Alpha backlog item UPDATED" {
                        observed = true;
                        break;
                    }
                }
            }
        }
        thread::sleep(Duration::from_millis(25));
    }

    assert!(
        observed,
        "watcher should observe and incrementally reload updated card title"
    );

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn decisions_subcommand_cli_lists_open_decisions_json_and_text() {
    let root = temp_dir("decisions-cli");
    let _store = seed_two_boards(&root);

    // Add a structured decision artifact on alpha (strictly in `decisions/`).
    write_file(
        &root.join("boards/alpha/decisions/dc_transport/meta.toml"),
        "id = \"dc_transport\"\ntitle = \"Choose transport\"\nkind = \"decision\"\ncreated_at = \"2026-12-20T01:00:00Z\"\nupdated_at = \"2026-12-20T01:00:00Z\"\nauthor = \"agent\"\nticket = \"tk_a1\"\n",
    );
    write_file(
        &root.join("boards/alpha/decisions/dc_transport/decision.md"),
        "Which transport?\n\n1. **(Recommended)** QUIC\n2. TCP\n",
    );

    let bin = env!("CARGO_BIN_EXE_riftboard-tui");
    let boards_dir = root.join("boards");

    let json_out = std::process::Command::new(bin)
        .args(["decisions", "--json", "--dir"])
        .arg(&boards_dir)
        .env("HOME", &root)
        .output()
        .expect("run riftboard-tui decisions --json");
    assert!(
        json_out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&json_out.stderr)
    );
    let parsed: serde_json::Value =
        serde_json::from_slice(&json_out.stdout).expect("valid JSON output");
    let arr = parsed.as_array().expect("JSON array");
    assert!(
        arr.iter().any(|item| item["id"] == "dc_transport" && item["ticket"] == "tk_a1"),
        "expected dc_transport/tk_a1 in JSON: {parsed}"
    );

    let text_out = std::process::Command::new(bin)
        .args(["decisions", "--board", "alpha", "--dir"])
        .arg(&boards_dir)
        .env("HOME", &root)
        .output()
        .expect("run riftboard-tui decisions --board alpha");
    assert!(text_out.status.success());
    let text = String::from_utf8_lossy(&text_out.stdout);
    assert!(text.contains("alpha/dc_transport"), "text output:\n{text}");
    assert!(text.contains("[rec: #1]"), "text output:\n{text}");

    let _ = fs::remove_dir_all(&root);
}

fn type_text(app: &mut App, store: &BoardStore, text: &str) {
    for ch in text.chars() {
        app.handle_key(key(KeyCode::Char(ch)), store);
    }
}

#[test]
fn phase3_quick_actions_links_and_editor_handoff() {
    use riftboard_tui::actions::{
        ensure_tui_config_exists, osc52_copy_sequence, run_editor_command, write_osc52,
    };
    use riftboard_tui::app::InputMode;
    use riftpipe::sync::events::read_events;

    let root = temp_dir("phase3-actions");
    let mut store = seed_two_boards(&root);
    // Add a card with subtasks on alpha.
    write_file(
        &root.join("boards/alpha/tickets/tk_sub/card.md"),
        "# Ship Phase 3\n\nChecklist:\n- [ ] Write actions\n- [ ] Add tests\n",
    );
    write_file(
        &root.join("boards/alpha/tickets/tk_sub/row.toml"),
        "column = \"Todo\"\nposition = 0\ntag-tui = true\n",
    );
    store.reload_all();
    let mut app = App::new(&store);
    // Switch to Board view on alpha so we can test all card actions cleanly.
    app.active_board = Some("alpha".to_string());
    app.active_view = store
        .tui_config
        .views
        .iter()
        .position(|v| v.name.eq_ignore_ascii_case("board"))
        .unwrap();
    app.rebuild(&store);
    assert!(app.select_card("alpha", "tk_sub"));

    // 1. Inline comment (`c`) from List view.
    assert_eq!(app.handle_key(key(KeyCode::Char('c')), &store), AppEffect::None);
    assert!(matches!(app.input_mode, InputMode::Comment { .. }));
    type_text(&mut app, &store, "Quick note from TUI");
    let eff = app.handle_key(key(KeyCode::Enter), &store);
    assert_eq!(
        eff,
        AppEffect::AddComment {
            board: "alpha".to_string(),
            card_id: "tk_sub".to_string(),
            text: "Quick note from TUI".to_string(),
        }
    );
    let comment = store
        .add_comment_at("alpha", "tk_sub", "Quick note from TUI", "2026-06-01T12:00:00Z")
        .unwrap();
    assert_eq!(comment.text, "Quick note from TUI");
    assert_eq!(store.get_card("alpha", "tk_sub").unwrap().comments.len(), 1);

    // 2. Detail view subtask focus (`Tab`/`BackTab`) and toggle (`Space`).
    let _ = app.handle_key(key(KeyCode::Enter), &store);
    assert!(matches!(
        app.screen,
        Screen::Detail { focused_subtask: Some(0), .. }
    ));
    // Cycle forward to subtask 1, then back to 0, then toggle 0.
    app.handle_key(key(KeyCode::Tab), &store);
    assert!(matches!(
        app.screen,
        Screen::Detail { focused_subtask: Some(1), .. }
    ));
    app.handle_key(key(KeyCode::BackTab), &store);
    assert!(matches!(
        app.screen,
        Screen::Detail { focused_subtask: Some(0), .. }
    ));
    assert_eq!(
        app.handle_key(key(KeyCode::Char(' ')), &store),
        AppEffect::ToggleSubtask {
            board: "alpha".to_string(),
            card_id: "tk_sub".to_string(),
            subtask_index: 0,
        }
    );
    let (done_now, text) = store
        .toggle_subtask_at("alpha", "tk_sub", 0, "2026-06-01T12:01:00Z")
        .unwrap();
    assert!(done_now);
    assert_eq!(text, "Write actions");
    let reloaded = store.get_card("alpha", "tk_sub").unwrap();
    assert_eq!(reloaded.card.subtasks.done, 1);
    assert_eq!(reloaded.card.subtasks.total, 2);
    assert!(reloaded.card.description.contains("- [x] Write actions"));

    // 3. Column step (`[` / `]`) and ColumnPicker (`m`).
    assert_eq!(
        app.handle_key(key(KeyCode::Char('[')), &store),
        AppEffect::MoveCardStep {
            board: "alpha".to_string(),
            card_id: "tk_sub".to_string(),
            delta: -1,
        }
    );
    // Already in first column ("Todo") -> None.
    assert_eq!(store.move_card_step_at("alpha", "tk_sub", -1, "2026-06-01T12:02:00Z").unwrap(), None);
    // Step right -> "Doing".
    assert_eq!(
        app.handle_key(key(KeyCode::Char(']')), &store),
        AppEffect::MoveCardStep {
            board: "alpha".to_string(),
            card_id: "tk_sub".to_string(),
            delta: 1,
        }
    );
    assert_eq!(
        store.move_card_step_at("alpha", "tk_sub", 1, "2026-06-01T12:02:01Z").unwrap(),
        Some("Doing".to_string())
    );
    assert!(!store.get_card("alpha", "tk_sub").unwrap().card.done);

    // Open ColumnPicker (`m`) and press `3` ("Done").
    app.handle_key(key(KeyCode::Char('m')), &store);
    assert!(matches!(app.overlay, Overlay::ColumnPicker { selected: 1, .. }));
    assert_eq!(
        app.handle_key(key(KeyCode::Char('3')), &store),
        AppEffect::MoveCard {
            board: "alpha".to_string(),
            card_id: "tk_sub".to_string(),
            column: "Done".to_string(),
        }
    );
    assert_eq!(app.overlay, Overlay::None);
    assert!(store.move_card_at("alpha", "tk_sub", "Done", "2026-06-01T12:02:02Z").unwrap());
    assert!(store.get_card("alpha", "tk_sub").unwrap().card.done);

    // 4. Toggle done / reopen (`x`).
    assert_eq!(
        app.handle_key(key(KeyCode::Char('x')), &store),
        AppEffect::ToggleDone {
            board: "alpha".to_string(),
            card_id: "tk_sub".to_string(),
        }
    );
    // Currently Done -> reopen moves to first non-Done column ("Todo").
    let (is_done, col) = store.toggle_done_at("alpha", "tk_sub", "2026-06-01T12:03:00Z").unwrap();
    assert!(!is_done);
    assert_eq!(col, "Todo");
    assert!(!store.get_card("alpha", "tk_sub").unwrap().card.done);
    // Toggle again -> moves to "Done" with done=true.
    let (is_done, col) = store.toggle_done_at("alpha", "tk_sub", "2026-06-01T12:03:01Z").unwrap();
    assert!(is_done);
    assert_eq!(col, "Done");
    // Reopen back to Todo for further tests.
    let _ = store.toggle_done_at("alpha", "tk_sub", "2026-06-01T12:03:02Z").unwrap();

    // 5. Inline tag editor (`t`) prefilled with current tags.
    app.handle_key(key(KeyCode::Char('t')), &store);
    assert_eq!(
        app.input_mode,
        InputMode::EditTags {
            board: "alpha".to_string(),
            card_id: "tk_sub".to_string(),
            buffer: "tui".to_string(),
        }
    );
    type_text(&mut app, &store, " #Urgent");
    assert_eq!(
        app.handle_key(key(KeyCode::Enter), &store),
        AppEffect::SetTags {
            board: "alpha".to_string(),
            card_id: "tk_sub".to_string(),
            raw_tags: "tui #Urgent".to_string(),
        }
    );
    let tag_diff = store
        .set_card_tags_at("alpha", "tk_sub", "tui #Urgent", "2026-06-01T12:04:00Z")
        .unwrap();
    assert_eq!(tag_diff.added, vec!["urgent".to_string()]);
    assert!(tag_diff.removed.is_empty());
    assert_eq!(
        store.get_card("alpha", "tk_sub").unwrap().card.tags,
        vec!["tui".to_string(), "urgent".to_string()]
    );

    // 6. Card link copy (`o`) & browser open (`O`).
    assert_eq!(
        app.handle_key(key(KeyCode::Char('o')), &store),
        AppEffect::CopyCardLink {
            board: "alpha".to_string(),
            card_id: "tk_sub".to_string(),
        }
    );
    assert_eq!(
        app.handle_key(key(KeyCode::Char('O')), &store),
        AppEffect::OpenCardLink {
            board: "alpha".to_string(),
            card_id: "tk_sub".to_string(),
        }
    );
    let url = store.card_link("alpha", "tk_sub").unwrap();
    assert_eq!(url, "https://example.test/?b=alpha&card=tk_sub");
    let mut osc_buf = Vec::new();
    write_osc52(&mut osc_buf, &url).unwrap();
    assert_eq!(String::from_utf8(osc_buf).unwrap(), osc52_copy_sequence(&url));

    // 7. External `$EDITOR` on `card.md` (`e`).
    assert_eq!(
        app.handle_key(key(KeyCode::Char('e')), &store),
        AppEffect::EditCard {
            board: "alpha".to_string(),
            card_id: "tk_sub".to_string(),
        }
    );
    let card_md_path = store.card_md_path("alpha", "tk_sub").unwrap();
    let before = fs::read_to_string(&card_md_path).unwrap();
    // Unchanged editor run -> Ok(false), no extra event.
    run_editor_command("true", &card_md_path).unwrap();
    assert!(!store.record_external_card_edit_at("alpha", "tk_sub", &before, "2026-06-01T12:05:00Z").unwrap());
    // Modified editor run -> Ok(true), reloads title + logs card.edit.
    run_editor_command("sh -c 'printf \"# Ship Phase 3 Edited\\n\\nUpdated body\\n\" > \"$1\"' _", &card_md_path).unwrap();
    assert!(store.record_external_card_edit_at("alpha", "tk_sub", &before, "2026-06-01T12:05:01Z").unwrap());
    assert_eq!(store.get_card("alpha", "tk_sub").unwrap().card.title, "Ship Phase 3 Edited");

    // Exit Detail to List view.
    app.handle_key(key(KeyCode::Esc), &store);
    assert_eq!(app.screen, Screen::List);

    // 8. New card (`n`) in List view: plain open card, no `#ungroomed` tag.
    app.handle_key(key(KeyCode::Char('n')), &store);
    assert!(matches!(app.input_mode, InputMode::NewCard { .. }));
    type_text(&mut app, &store, "Brand new ticket");
    let create_eff = app.handle_key(key(KeyCode::Enter), &store);
    let AppEffect::CreateCard { board, column, title } = create_eff else {
        panic!("expected CreateCard effect, got {create_eff:?}");
    };
    assert_eq!(board, "alpha");
    assert_eq!(column, "Todo");
    assert_eq!(title, "Brand new ticket");
    let new_id = store.create_card_at(&board, &column, &title, "2026-06-01T12:06:00Z").unwrap();
    assert!(new_id.starts_with("tk_") && new_id.len() == 11);
    let created = store.get_card("alpha", &new_id).unwrap();
    assert_eq!(created.card.title, "Brand new ticket");
    assert!(!created.card.done);
    assert!(created.card.tags.is_empty(), "human TUI card must not force #ungroomed");
    app.rebuild(&store);
    assert!(app.select_card("alpha", &new_id));
    assert_eq!(app.selected_card(), Some(("alpha", new_id.as_str())));

    // 9. `E` seeds and reloads `tui.toml`, retaining previous config on parse error.
    assert_eq!(app.handle_key(key(KeyCode::Char('E')), &store), AppEffect::EditTuiConfig);
    let tui_path = store.config.tui_config_path.clone();
    assert!(!tui_path.exists());
    assert!(ensure_tui_config_exists(&tui_path).unwrap());
    assert!(!ensure_tui_config_exists(&tui_path).unwrap());
    assert!(store.reload_tui_config_from_disk().is_ok());
    let prev_views_len = store.tui_config.views.len();
    fs::write(&tui_path, "this is = [invalid toml").unwrap();
    assert!(store.reload_tui_config_from_disk().is_err());
    assert_eq!(store.tui_config.views.len(), prev_views_len);

    // Verify event log recorded every expected event type.
    let events = read_events(&root.join("boards/alpha"), None).unwrap();
    let kinds: Vec<&str> = events
        .iter()
        .filter_map(|e| e.get("kind").and_then(|v| v.as_str()))
        .collect();
    for expected in ["file.create", "file.update", "record.create", "record.update"] {
        assert!(kinds.contains(&expected), "missing {expected} in {kinds:?}");
    }

    let _ = fs::remove_dir_all(&root);
}

fn seed_multi_decisions_store(root: &Path, initial_board: Option<&str>) -> BoardStore {
    let boards = root.join("boards");

    let alpha = boards.join("alpha");
    write_file(
        &alpha.join("board.md"),
        "# Alpha\n\n- Todo\n- Doing\n- Needs Decision\n- Done\n",
    );
    write_file(
        &alpha.join("tickets/tk_multi/card.md"),
        "# Multi-decision architecture\n\nBackground context for the card.\n",
    );
    write_file(
        &alpha.join("tickets/tk_multi/row.toml"),
        "column = \"Needs Decision\"\nposition = 10\n",
    );

    // Legacy ticket with `## Decision` + `#owner-decision` must NOT appear in `decisions/` queue.
    write_file(
        &alpha.join("tickets/tk_legacy/card.md"),
        "# Legacy ticket\n\n## Decision\n\nIgnored legacy prompt?\n\n1. Yes\n",
    );
    write_file(
        &alpha.join("tickets/tk_legacy/row.toml"),
        "column = \"Todo\"\nposition = 20\ntag-owner-decision = true\n",
    );

    // Already-answered decision artifact should be skipped.
    write_file(
        &alpha.join("decisions/dc_old/meta.toml"),
        "id = \"dc_old\"\ntitle = \"Old settled decision\"\nkind = \"decision\"\ncreated_at = \"2026-12-20T00:00:00Z\"\nupdated_at = \"2026-12-20T00:00:00Z\"\nauthor = \"agent\"\nticket = \"tk_multi\"\n",
    );
    write_file(
        &alpha.join("decisions/dc_old/decision.md"),
        "Already settled?\n\n1. Yes\n2. No\n",
    );
    write_file(
        &alpha.join("decisions/dc_old/answers/2026-12-20T00-00-00Z__owner.md"),
        "1 (Yes)\n",
    );

    // Open decision #1 on `alpha` linked to `tk_multi` with recommended #1 and return_column.
    write_file(
        &alpha.join("decisions/dc_stack/meta.toml"),
        "id = \"dc_stack\"\ntitle = \"TUI stack choice\"\nkind = \"decision\"\ncreated_at = \"2026-12-20T01:00:00Z\"\nupdated_at = \"2026-12-20T01:00:00Z\"\nauthor = \"agent\"\nticket = \"tk_multi\"\nreturn_column = \"Doing\"\n",
    );
    write_file(
        &alpha.join("decisions/dc_stack/decision.md"),
        "Which TUI stack should we ship?\n\n1. **(Recommended)** Rust ratatui\n2. Deno Ink\n3. Web-only\n",
    );

    // Open decision #2 on `alpha` linked to `tk_multi` with return_column.
    write_file(
        &alpha.join("decisions/dc_deploy/meta.toml"),
        "id = \"dc_deploy\"\ntitle = \"Build runner choice\"\nkind = \"decision\"\ncreated_at = \"2026-12-20T02:00:00Z\"\nupdated_at = \"2026-12-20T02:00:00Z\"\nauthor = \"agent\"\nticket = \"tk_multi\"\nreturn_column = \"Doing\"\n",
    );
    write_file(
        &alpha.join("decisions/dc_deploy/decision.md"),
        "Where should builds run?\n\n1. Hal container\n2. GitHub Actions\n",
    );

    // Standalone free-text question artifact on `beta` (no ticket, no options).
    let beta = boards.join("beta");
    write_file(&beta.join("board.md"), "# Beta\n\n- Todo\n- Done\n");
    write_file(
        &beta.join("decisions/dc_q1/meta.toml"),
        "id = \"dc_q1\"\ntitle = \"Rollout timing\"\nkind = \"question\"\ncreated_at = \"2026-12-20T03:00:00Z\"\nupdated_at = \"2026-12-20T03:00:00Z\"\nauthor = \"agent\"\n",
    );
    write_file(
        &beta.join("decisions/dc_q1/decision.md"),
        "Need your call on rollout timing for Q1.\n",
    );

    let mut cfg = make_config(root);
    cfg.initial_board = initial_board.map(str::to_string);
    BoardStore::load(cfg)
}

fn mouse_click(col: u16, row: u16) -> crossterm::event::MouseEvent {
    crossterm::event::MouseEvent {
        kind: crossterm::event::MouseEventKind::Down(crossterm::event::MouseButton::Left),
        column: col,
        row,
        modifiers: KeyModifiers::NONE,
    }
}

fn mouse_scroll(down: bool, col: u16, row: u16) -> crossterm::event::MouseEvent {
    crossterm::event::MouseEvent {
        kind: if down {
            crossterm::event::MouseEventKind::ScrollDown
        } else {
            crossterm::event::MouseEventKind::ScrollUp
        },
        column: col,
        row,
        modifiers: KeyModifiers::NONE,
    }
}

#[test]
fn standalone_decisions_loads_artifacts_strictly_and_filters_by_board_and_kind() {
    let root = temp_dir("dec-flatten");
    let store = seed_multi_decisions_store(&root, None);
    let mut app = App::new_decisions(&store);
    assert!(app.is_standalone_decisions());

    let state = app.decisions_mode.as_ref().unwrap();
    assert_eq!(state.total_open_all_boards, 3);
    assert_eq!(state.kind_counts, (3, 2, 1));
    assert_eq!(
        state.board_counts,
        vec![("alpha".to_string(), 2), ("beta".to_string(), 1)]
    );
    assert_eq!(state.items.len(), 3);

    // Open artifacts in deterministic order: `alpha/dc_deploy`, `alpha/dc_stack` (or by id/created_at).
    // Check both alpha decisions are present, `dc_old` and `tk_legacy` are excluded.
    let ids: Vec<&str> = state.items.iter().map(|i| i.id.as_str()).collect();
    assert!(!ids.contains(&"dc_old"), "answered decision must be skipped");
    assert!(!ids.contains(&"tk_legacy"), "legacy ticket must not appear in decisions queue");

    assert_eq!(state.items[0].board, "alpha");
    assert_eq!(state.items[0].id, "dc_stack");
    assert_eq!(state.items[0].ticket.as_deref(), Some("tk_multi"));
    assert_eq!(state.items[0].recommended, Some(1));
    assert_eq!(state.highlighted_option, 0);

    assert_eq!(state.items[1].board, "alpha");
    assert_eq!(state.items[1].id, "dc_deploy");
    assert_eq!(state.items[1].ticket.as_deref(), Some("tk_multi"));
    assert_eq!(state.items[1].recommended, None);

    assert_eq!(state.items[2].board, "beta");
    assert_eq!(state.items[2].id, "dc_q1");
    assert_eq!(state.items[2].kind, riftboard_core::decisions::DecisionKind::Question);
    assert!(state.items[2].ticket.is_none());
    assert!(state.items[2].options.is_empty());

    // `Tab` cycles kind filter: All -> Decisions -> Questions -> All.
    let t0 = Instant::now();
    app.handle_key_at(key(KeyCode::Tab), &store, t0);
    assert_eq!(app.decisions_mode.as_ref().unwrap().items.len(), 2);
    app.handle_key_at(key(KeyCode::Tab), &store, t0);
    assert_eq!(app.decisions_mode.as_ref().unwrap().items.len(), 1);
    assert_eq!(app.decisions_mode.as_ref().unwrap().items[0].id, "dc_q1");
    app.handle_key_at(key(KeyCode::Tab), &store, t0);
    assert_eq!(app.decisions_mode.as_ref().unwrap().items.len(), 3);

    // `--board beta` initial filter starts filtered to beta.
    let store_beta = seed_multi_decisions_store(&root, Some("beta"));
    let app_beta = App::new_decisions(&store_beta);
    let state_beta = app_beta.decisions_mode.as_ref().unwrap();
    assert_eq!(state_beta.board_filter.as_deref(), Some("beta"));
    assert_eq!(state_beta.items.len(), 1);
    assert_eq!(state_beta.items[0].id, "dc_q1");
    assert_eq!(state_beta.total_open_all_boards, 3);

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn standalone_decisions_keyboard_abc_arrows_custom_editor_context_undo_and_empty_state() {
    let root = temp_dir("dec-keys");
    let mut store = seed_multi_decisions_store(&root, None);
    let mut app = App::new_decisions(&store);
    let t0 = Instant::now();

    // Render wide (120x36) and narrow (72x24) views.
    let wide = render_text(&app, &store, 120, 36);
    assert!(wide.contains("Decisions"));
    assert!(wide.contains("Queue (1/3)"));
    assert!(wide.contains("[A]"));
    assert!(wide.contains("[B]"));
    assert!(wide.contains("[C]"));
    assert!(wide.contains("Recommended"));
    assert!(wide.contains("[S]"));
    assert!(wide.contains("Something else"));
    assert!(wide.contains("[v] Ticket tk_multi"));
    assert!(wide.contains("All (3)"));
    assert!(wide.contains("alpha (2)"));
    assert!(wide.contains("beta (1)"));

    let narrow = render_text(&app, &store, 72, 24);
    assert!(narrow.contains("Decisions"));
    assert!(narrow.contains("[A]"));

    // Narrow queue drawer toggles with `o` and `w`.
    assert!(!app.decisions_mode.as_ref().unwrap().queue_expanded);
    app.handle_key_at(key(KeyCode::Char('o')), &store, t0);
    assert!(app.decisions_mode.as_ref().unwrap().queue_expanded);
    app.handle_key_at(key(KeyCode::Char('w')), &store, t0);
    assert!(!app.decisions_mode.as_ref().unwrap().queue_expanded);

    // Down/j and Up/k scroll the decision viewport without mutating highlighted_option.
    let _ = render_text(&app, &store, 72, 14);
    assert_eq!(app.decisions_mode.as_ref().unwrap().rendered_scroll.get(), 0);
    app.handle_key_at(key(KeyCode::Down), &store, t0);
    let _ = render_text(&app, &store, 72, 14);
    assert_eq!(app.decisions_mode.as_ref().unwrap().rendered_scroll.get(), 1);
    app.handle_key_at(key(KeyCode::Char('j')), &store, t0);
    let _ = render_text(&app, &store, 72, 14);
    assert_eq!(app.decisions_mode.as_ref().unwrap().rendered_scroll.get(), 2);
    app.handle_key_at(key(KeyCode::Up), &store, t0);
    app.handle_key_at(key(KeyCode::Char('k')), &store, t0);
    let _ = render_text(&app, &store, 72, 14);
    assert_eq!(app.decisions_mode.as_ref().unwrap().rendered_scroll.get(), 0);
    assert_eq!(app.decisions_mode.as_ref().unwrap().highlighted_option, 0);

    // `s` opens the cursor-aware inline custom editor.
    assert_eq!(
        app.handle_key_at(key(KeyCode::Char('s')), &store, t0),
        AppEffect::None
    );
    assert!(app.decisions_mode.as_ref().unwrap().custom_editor.is_some());
    for ch in "abXcd".chars() {
        app.handle_key_at(key(KeyCode::Char(ch)), &store, t0);
    }
    app.handle_key_at(key(KeyCode::Left), &store, t0);
    app.handle_key_at(key(KeyCode::Left), &store, t0);
    app.handle_key_at(key(KeyCode::Backspace), &store, t0); // removes 'X' -> "abcd"
    app.handle_key_at(key(KeyCode::Home), &store, t0);
    app.handle_key_at(key(KeyCode::Delete), &store, t0); // removes 'a' -> "bcd"
    app.handle_key_at(key(KeyCode::End), &store, t0);
    app.handle_key_at(key(KeyCode::Char('!')), &store, t0); // "bcd!"
    assert_eq!(
        app.decisions_mode
            .as_ref()
            .unwrap()
            .custom_editor
            .as_ref()
            .unwrap()
            .buffer,
        "bcd!"
    );
    let editor_view = render_text(&app, &store, 120, 36);
    assert!(editor_view.contains("bcd!"));

    // Esc cancels editor.
    app.handle_key_at(key(KeyCode::Esc), &store, t0);
    assert!(app.decisions_mode.as_ref().unwrap().custom_editor.is_none());

    // `v` opens scrollable card-context overlay for linked ticket; `Down` scrolls; `Space` closes.
    app.handle_key_at(key(KeyCode::Char('v')), &store, t0);
    assert!(app.decisions_mode.as_ref().unwrap().context_open);
    let ctx_view = render_text(&app, &store, 120, 36);
    assert!(ctx_view.contains("Linked Ticket:"));
    assert!(ctx_view.contains("Background context for the card."));
    app.handle_key_at(key(KeyCode::Down), &store, t0);
    assert_eq!(app.decisions_mode.as_ref().unwrap().context_scroll, 1);
    app.handle_key_at(key(KeyCode::Char(' ')), &store, t0);
    assert!(!app.decisions_mode.as_ref().unwrap().context_open);

    // Switch questions with `Right`, `l`, `]`, `Left`, `h`, `[` (clamps at ends).
    app.handle_key_at(key(KeyCode::Right), &store, t0);
    assert_eq!(app.decisions_mode.as_ref().unwrap().selected_index, 1);
    app.handle_key_at(key(KeyCode::Char('l')), &store, t0);
    assert_eq!(app.decisions_mode.as_ref().unwrap().selected_index, 2);
    app.handle_key_at(key(KeyCode::Char(']')), &store, t0); // clamps at end
    assert_eq!(app.decisions_mode.as_ref().unwrap().selected_index, 2);
    app.handle_key_at(key(KeyCode::Char('h')), &store, t0);
    assert_eq!(app.decisions_mode.as_ref().unwrap().selected_index, 1);
    app.handle_key_at(key(KeyCode::Left), &store, t0);
    assert_eq!(app.decisions_mode.as_ref().unwrap().selected_index, 0);
    app.handle_key_at(key(KeyCode::Char('[')), &store, t0); // clamps at start
    assert_eq!(app.decisions_mode.as_ref().unwrap().selected_index, 0);

    // Answer #1 (`dc_stack`) with `y` (accept recommended #1).
    let eff1 = app.handle_key_at(key(KeyCode::Char('y')), &store, t0);
    match eff1 {
        AppEffect::AnswerDecisionArtifact {
            board,
            decision_id,
            answer,
        } => {
            assert_eq!(board, "alpha");
            assert_eq!(decision_id, "dc_stack");
            let posted = store
                .answer_decision_artifact(&board, &decision_id, &answer)
                .unwrap();
            assert!(
                posted.returned_ticket.is_none(),
                "tk_multi still has dc_deploy open, so must stay in Needs Decision"
            );
            assert_eq!(
                store.get_card("alpha", "tk_multi").unwrap().card.column,
                "Needs Decision"
            );
            app.record_posted_decision_artifact(posted, t0);
            app.rebuild(&store);
        }
        other => panic!("expected AnswerDecisionArtifact, got {other:?}"),
    }
    assert_eq!(app.decisions_mode.as_ref().unwrap().items.len(), 2);
    assert_eq!(app.decisions_mode.as_ref().unwrap().answered_session, 1);

    // Answer #2 (`dc_deploy`) with direct key `b` (option #2) -> auto-returns tk_multi to Doing!
    let eff2 = app.handle_key_at(key(KeyCode::Char('b')), &store, t0);
    match eff2 {
        AppEffect::AnswerDecisionArtifact {
            board,
            decision_id,
            answer,
        } => {
            assert_eq!(decision_id, "dc_deploy");
            let posted = store
                .answer_decision_artifact(&board, &decision_id, &answer)
                .unwrap();
            assert_eq!(
                posted.returned_ticket.as_ref(),
                Some(&("tk_multi".to_string(), "Needs Decision".to_string())),
                "last open decision on tk_multi should auto-return from Needs Decision to Doing"
            );
            assert_eq!(
                store.get_card("alpha", "tk_multi").unwrap().card.column,
                "Doing"
            );
            app.record_posted_decision_artifact(posted, t0);
            app.rebuild(&store);
        }
        other => panic!("expected AnswerDecisionArtifact, got {other:?}"),
    }
    assert_eq!(app.decisions_mode.as_ref().unwrap().items.len(), 1);

    // Answer #3 (standalone question `dc_q1`) using `s` custom editor.
    app.handle_key_at(key(KeyCode::Char('s')), &store, t0);
    for ch in "Ship in Q1".chars() {
        app.handle_key_at(key(KeyCode::Char(ch)), &store, t0);
    }
    let eff3 = app.handle_key_at(key(KeyCode::Enter), &store, t0);
    match eff3 {
        AppEffect::AnswerDecisionArtifact {
            board,
            decision_id,
            answer,
        } => {
            assert_eq!(board, "beta");
            assert_eq!(decision_id, "dc_q1");
            let posted = store
                .answer_decision_artifact(&board, &decision_id, &answer)
                .unwrap();
            assert!(posted.returned_ticket.is_none());
            app.record_posted_decision_artifact(posted, t0);
            app.rebuild(&store);
        }
        other => panic!("expected AnswerDecisionArtifact, got {other:?}"),
    }

    // Queue is now empty -> renders "All caught up!" while staying alive with undo toast.
    assert!(app.decisions_mode.as_ref().unwrap().items.is_empty());
    let empty_view = render_text(&app, &store, 120, 36);
    assert!(empty_view.contains("All caught up!"));
    assert!(empty_view.contains("Answered 3"));
    assert!(empty_view.contains("[u] Undo"));

    // Undo from empty state within 10s brings `beta/dc_q1` right back!
    let undo_eff = app.handle_key_at(key(KeyCode::Char('u')), &store, t0 + Duration::from_secs(2));
    match undo_eff {
        AppEffect::UndoDecisionArtifact(posted) => {
            store.undo_decision_artifact(&posted).unwrap();
            app.record_undone_decision();
            app.rebuild(&store);
        }
        other => panic!("expected UndoDecisionArtifact, got {other:?}"),
    }
    assert_eq!(app.decisions_mode.as_ref().unwrap().items.len(), 1);
    assert_eq!(app.decisions_mode.as_ref().unwrap().answered_session, 2);

    // `q` quits cleanly.
    assert_eq!(
        app.handle_key_at(key(KeyCode::Char('q')), &store, t0),
        AppEffect::Quit
    );

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn standalone_decisions_mouse_clicks_and_scroll() {
    let root = temp_dir("dec-mouse");
    let mut store = seed_multi_decisions_store(&root, None);
    let mut app = App::new_decisions(&store);
    let t0 = Instant::now();

    // Initial render populates hit_map with exact screen rects.
    let _ = render_text(&app, &store, 120, 36);
    let hit = app.decisions_mode.as_ref().unwrap().hit_map.borrow().clone();
    assert_eq!(hit.queue_items.len(), 3);
    assert_eq!(hit.option_cards.len(), 4); // A, B, C, Something else
    assert!(hit.context_toggle.is_some());
    assert_eq!(hit.board_pills.len(), 3); // All, alpha, beta

    // 1. Click second queue item (`deploy`).
    let q1 = hit.queue_items[1].0;
    app.handle_mouse_at(mouse_click(q1.x + 1, q1.y), &store, t0);
    assert_eq!(app.decisions_mode.as_ref().unwrap().selected_index, 1);

    // Re-render for `deploy` (2 options + Something else = 3 option cards).
    let _ = render_text(&app, &store, 120, 36);
    let hit = app.decisions_mode.as_ref().unwrap().hit_map.borrow().clone();
    assert_eq!(hit.option_cards.len(), 3);

    // 2. Click `[S] Something else…` card -> opens inline custom editor.
    let s_rect = hit.option_cards[2].0;
    assert_eq!(
        app.handle_mouse_at(mouse_click(s_rect.x + 2, s_rect.y + 1), &store, t0),
        AppEffect::None
    );
    assert!(app.decisions_mode.as_ref().unwrap().custom_editor.is_some());

    // 3. Click option card `[B]` -> directly submits option #2 and closes editor.
    let b_rect = hit.option_cards[1].0;
    let eff = app.handle_mouse_at(mouse_click(b_rect.x + 2, b_rect.y + 1), &store, t0);
    match eff {
        AppEffect::AnswerDecisionArtifact {
            board,
            decision_id,
            answer,
        } => {
            assert_eq!(decision_id, "dc_deploy");
            let posted = store
                .answer_decision_artifact(&board, &decision_id, &answer)
                .unwrap();
            app.record_posted_decision_artifact(posted, t0);
            app.rebuild(&store);
        }
        other => panic!("expected AnswerDecisionArtifact from option card click, got {other:?}"),
    }

    // 4. Render with undo toast visible, then click undo toast -> emits UndoDecisionArtifact.
    let _ = render_text(&app, &store, 120, 36);
    let undo_rect = app
        .decisions_mode
        .as_ref()
        .unwrap()
        .hit_map
        .borrow()
        .undo_toast
        .expect("undo toast rect should be recorded");
    let undo_eff = app.handle_mouse_at(
        mouse_click(undo_rect.x + 3, undo_rect.y),
        &store,
        t0 + Duration::from_secs(1),
    );
    match undo_eff {
        AppEffect::UndoDecisionArtifact(posted) => {
            store.undo_decision_artifact(&posted).unwrap();
            app.record_undone_decision();
            app.rebuild(&store);
        }
        other => panic!("expected UndoDecisionArtifact from clicking undo toast, got {other:?}"),
    }
    assert_eq!(app.decisions_mode.as_ref().unwrap().items.len(), 3);

    // 5. Select `dc_stack` (index 0, linked to `tk_multi`), then click `[v] Ticket tk_multi`.
    let _ = render_text(&app, &store, 120, 36);
    let q0 = app.decisions_mode.as_ref().unwrap().hit_map.borrow().queue_items[0].0;
    app.handle_mouse_at(mouse_click(q0.x + 1, q0.y), &store, t0);
    let _ = render_text(&app, &store, 120, 36);
    let ctx_btn = app
        .decisions_mode
        .as_ref()
        .unwrap()
        .hit_map
        .borrow()
        .context_toggle
        .unwrap();
    app.handle_mouse_at(mouse_click(ctx_btn.x + 1, ctx_btn.y), &store, t0);
    assert!(app.decisions_mode.as_ref().unwrap().context_open);
    let _ = render_text(&app, &store, 120, 36);
    app.handle_mouse_at(mouse_scroll(true, 60, 18), &store, t0);
    assert_eq!(app.decisions_mode.as_ref().unwrap().context_scroll, 3);
    app.handle_mouse_at(mouse_scroll(false, 60, 18), &store, t0);
    assert_eq!(app.decisions_mode.as_ref().unwrap().context_scroll, 0);
    // Click outside modal (top-left corner 0,0) closes it.
    app.handle_mouse_at(mouse_click(0, 0), &store, t0);
    assert!(!app.decisions_mode.as_ref().unwrap().context_open);

    // 6. Click board filter pill `beta (1)` -> filters to 1 item; click `All (3)` -> restores 3.
    let _ = render_text(&app, &store, 120, 36);
    let pills = app
        .decisions_mode
        .as_ref()
        .unwrap()
        .hit_map
        .borrow()
        .board_pills
        .clone();
    let beta_pill = pills
        .iter()
        .find(|(_, slug)| slug.as_deref() == Some("beta"))
        .unwrap()
        .0;
    app.handle_mouse_at(mouse_click(beta_pill.x + 1, beta_pill.y), &store, t0);
    assert_eq!(app.decisions_mode.as_ref().unwrap().items.len(), 1);
    assert_eq!(app.decisions_mode.as_ref().unwrap().items[0].board, "beta");

    let all_pill = pills.iter().find(|(_, slug)| slug.is_none()).unwrap().0;
    app.handle_mouse_at(mouse_click(all_pill.x + 1, all_pill.y), &store, t0);
    assert_eq!(app.decisions_mode.as_ref().unwrap().items.len(), 3);

    // 7. Mouse wheel down/up over queue pane switches questions.
    let _ = render_text(&app, &store, 120, 36);
    let q_area = app
        .decisions_mode
        .as_ref()
        .unwrap()
        .hit_map
        .borrow()
        .queue_area;
    // Selection was preserved on `beta/tk_fb` (index 2) when unfiltering back to `All`.
    assert_eq!(app.decisions_mode.as_ref().unwrap().selected_index, 2);
    app.handle_mouse_at(mouse_scroll(false, q_area.x + 2, q_area.y + 2), &store, t0);
    assert_eq!(app.decisions_mode.as_ref().unwrap().selected_index, 1);
    app.handle_mouse_at(mouse_scroll(true, q_area.x + 2, q_area.y + 2), &store, t0);
    assert_eq!(app.decisions_mode.as_ref().unwrap().selected_index, 2);

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn single_board_lock_mode_hides_other_boards_and_switching() {
    let root = temp_dir("lock_board");
    let _ = seed_two_boards(&root);
    // Seed a decision artifact on `alpha` (linked to `tk_a1`) and one on `beta`
    // to prove `beta` is never surfaced when locked to `alpha`.
    write_file(
        &root.join("boards/alpha/decisions/dc_a1/meta.toml"),
        "id = \"dc_a1\"\ntitle = \"Alpha transport\"\nkind = \"decision\"\ncreated_at = \"2026-12-20T01:00:00Z\"\nupdated_at = \"2026-12-20T01:00:00Z\"\nauthor = \"agent\"\nticket = \"tk_a1\"\n",
    );
    write_file(
        &root.join("boards/alpha/decisions/dc_a1/decision.md"),
        "Pick transport?\n\n1. **(Recommended)** QUIC\n2. TCP\n",
    );
    write_file(
        &root.join("boards/beta/decisions/dc_b1/meta.toml"),
        "id = \"dc_b1\"\ntitle = \"Beta hidden decision\"\nkind = \"decision\"\ncreated_at = \"2026-12-20T01:00:00Z\"\nupdated_at = \"2026-12-20T01:00:00Z\"\nauthor = \"agent\"\n",
    );
    write_file(
        &root.join("boards/beta/decisions/dc_b1/decision.md"),
        "Pick beta option?\n\n1. **(Recommended)** Beta One\n2. Beta Two\n",
    );

    let mut cfg = make_config(&root);
    cfg.initial_board = Some("alpha".to_string());
    cfg.locked_board = Some("alpha".to_string());
    let store = BoardStore::load(cfg);
    assert_eq!(store.board_slugs(), vec!["alpha"]);

    // 1. Standard TUI view: defaults to Board view when --view is omitted, only alpha cards,
    //    `b` does NOT open board picker, help omits board switching.
    let mut app = App::new(&store);
    assert_eq!(
        store.tui_config.views[app.active_view].kind,
        riftboard_core::views::ViewKind::Board,
        "locked mode without --view should default to Board view"
    );
    let frame = render_text(&app, &store, 80, 24);
    assert!(frame.contains("alpha"), "expected locked board slug in header:\n{frame}");
    assert!(!frame.contains("beta") && !frame.contains("tk_b1") && !frame.contains("tk_bdec"), "beta must not appear:\n{frame}");
    assert!(!frame.contains("1 board"), "locked summary should not show board count:\n{frame}");

    let first_line = frame.lines().next().unwrap_or("");
    assert!(!first_line.contains("Board"), "single-view locked mode collapses view-tab bar:\n{frame}");
    assert!(frame.contains("f:me(1)"), "footer should show f:me(1) for alpha's open decision:\n{frame}");

    // Toggling `f` Needs me filter in locked mode stays scoped to `alpha` and never surfaces `beta`.
    app.handle_key(key(KeyCode::Char('f')), &store);
    let me_frame = render_text(&app, &store, 80, 24);
    assert!(me_frame.contains("alpha") && me_frame.contains("Needs me (1)"), "expected locked Needs me header:\n{me_frame}");
    assert!(me_frame.contains("f:me ON"), "expected active f:me ON footer:\n{me_frame}");
    assert!(!me_frame.contains("beta") && !me_frame.contains("tk_bdec"), "beta must not appear in Needs me:\n{me_frame}");
    assert!(!me_frame.contains("1 board"), "locked Needs me should not show board count:\n{me_frame}");
    app.handle_key(key(KeyCode::Esc), &store);
    assert!(!app.needs_me_only);

    app.handle_key(key(KeyCode::Char('b')), &store);
    assert_eq!(app.overlay, Overlay::None, "`b` must not open BoardPicker when locked");

    app.handle_key(key(KeyCode::Char('?')), &store);
    let help = render_text(&app, &store, 80, 24);
    assert!(!help.contains("switch board"), "help overlay should omit board switching when locked:\n{help}");
    app.handle_key(key(KeyCode::Esc), &store);

    // 2. Standalone `--decisions` mode: header shows `Decisions · alpha`, pills hidden, beta excluded.
    let dec_app = App::new_decisions(&store);
    let dec_state = dec_app.decisions_mode.as_ref().unwrap();
    assert_eq!(dec_state.board_filter.as_deref(), Some("alpha"));
    assert_eq!(dec_state.items.len(), 1);
    assert_eq!(dec_state.items[0].board, "alpha");
    assert_eq!(dec_state.items[0].id, "dc_a1");
    assert_eq!(dec_state.items[0].ticket.as_deref(), Some("tk_a1"));

    let dec_frame = render_text(&dec_app, &store, 80, 24);
    assert!(dec_frame.contains("Decisions · alpha"), "expected locked decisions title:\n{dec_frame}");
    assert!(!dec_frame.contains("alpha ("), "board filter pills must be hidden when locked:\n{dec_frame}");
    assert!(!dec_frame.contains("beta") && !dec_frame.contains("dc_b1"), "beta decision must not appear:\n{dec_frame}");
    assert!(dec_state.hit_map.borrow().board_pills.is_empty(), "board pill hit rects must be empty when locked");

    // 3. Locked board with zero open decisions shows clean single-board empty state without `[All]` hint.
    let mut cfg_beta = make_config(&root);
    cfg_beta.initial_board = Some("gamma".to_string());
    cfg_beta.locked_board = Some("gamma".to_string());
    write_file(&root.join("boards/gamma/board.md"), "# Gamma\n\n- Todo\n");
    let store_gamma = BoardStore::load(cfg_beta);
    let dec_gamma = App::new_decisions(&store_gamma);
    let empty_frame = render_text(&dec_gamma, &store_gamma, 80, 24);
    assert!(empty_frame.contains("Decisions · gamma"), "expected locked empty title:\n{empty_frame}");
    assert!(empty_frame.contains("No open decisions or questions on \"gamma\""), "expected single-board empty text:\n{empty_frame}");
    assert!(!empty_frame.contains("Click [All]"), "must not mention [All] when locked:\n{empty_frame}");
    assert!(!empty_frame.contains("click board pills"), "footer must not mention board pills when locked:\n{empty_frame}");

    let _ = fs::remove_dir_all(&root);
}
