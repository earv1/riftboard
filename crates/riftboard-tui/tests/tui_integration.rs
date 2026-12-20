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
    let mut store = seed_two_boards(&root);
    let mut app = App::new(&store);

    // Default view is Needs me (index 0) or first built-in view; switch through tabs.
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

    // Add a structured decision card on alpha.
    write_file(
        &root.join("boards/alpha/tickets/tk_dec/card.md"),
        "# Choose transport\n\n## Decision: transport\nWhich transport?\n1. QUIC (recommended)\n2. TCP\n",
    );
    write_file(
        &root.join("boards/alpha/tickets/tk_dec/row.toml"),
        "column = \"Doing\"\nposition = 5\ntag-owner-decision = true\n",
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
        arr.iter().any(|item| item["card_id"] == "tk_dec" && item["slug"] == "transport"),
        "expected tk_dec/transport in JSON: {parsed}"
    );

    let text_out = std::process::Command::new(bin)
        .args(["decisions", "--board", "alpha", "--dir"])
        .arg(&boards_dir)
        .env("HOME", &root)
        .output()
        .expect("run riftboard-tui decisions --board alpha");
    assert!(text_out.status.success());
    let text = String::from_utf8_lossy(&text_out.stdout);
    assert!(text.contains("alpha/tk_dec"), "text output:\n{text}");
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
    for expected in ["comment.add", "card.edit", "card.move", "card.tag", "card.create"] {
        assert!(kinds.contains(&expected), "missing {expected} in {kinds:?}");
    }

    let _ = fs::remove_dir_all(&root);
}
