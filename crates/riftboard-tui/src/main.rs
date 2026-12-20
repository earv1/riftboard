//! `riftboard-tui` binary entry point: terminal lifecycle, panic hook, and synchronous event loop.

use std::fs;
use std::io::{self, Stdout};
use std::process::ExitCode;
use std::time::{Duration, Instant};

use crossterm::event::{self, Event, KeyEventKind};
use crossterm::execute;
use crossterm::terminal::{
    disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen,
};
use ratatui::backend::CrosstermBackend;
use ratatui::Terminal;

use riftboard_tui::actions::{
    ensure_tui_config_exists, open_url_in_browser, resolve_editor_command_env, run_editor_command,
    write_osc52,
};
use riftboard_tui::app::{App, AppEffect};
use riftboard_tui::config::{resolve_config, usage_text, CliArgs, CliSubcommand};
use riftboard_tui::decisions_cmd::run_decisions;
use riftboard_tui::store::{BoardStore, BoardWatcher, SAFETY_RESCAN_SECS};
use riftboard_tui::ui;

const EVENT_POLL_MS: u64 = 50;

fn main() -> ExitCode {
    let args = match CliArgs::parse(std::env::args().skip(1)) {
        Ok(a) => a,
        Err(err) => {
            eprintln!("riftboard-tui: {err}\n\n{}", usage_text());
            return ExitCode::from(2);
        }
    };

    if args.show_help {
        print!("{}", usage_text());
        return ExitCode::SUCCESS;
    }
    if args.show_version {
        println!("riftboard-tui {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }

    let resolved = resolve_config(&args);
    let mut store = BoardStore::load(resolved);

    if let CliSubcommand::Decisions { json } = args.subcommand {
        let mut stdout = io::stdout().lock();
        if let Err(err) = run_decisions(&store, args.board.as_deref(), json, &mut stdout) {
            eprintln!("riftboard-tui decisions: {err}");
            return ExitCode::FAILURE;
        }
        return ExitCode::SUCCESS;
    }

    let mut watcher = match BoardWatcher::start(&store) {
        Ok(w) => Some(w),
        Err(err) => {
            store.last_warning = Some(format!("file watcher unavailable ({err}); using 30s rescan"));
            None
        }
    };
    let mut app = App::new(&store);

    if let Err(err) = run_tui(&mut app, &mut store, watcher.as_mut()) {
        eprintln!("riftboard-tui: {err}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

struct TerminalGuard {
    terminal: Terminal<CrosstermBackend<Stdout>>,
}

impl TerminalGuard {
    fn enter() -> io::Result<Self> {
        enable_raw_mode()?;
        let mut stdout = io::stdout();
        if let Err(err) = execute!(stdout, EnterAlternateScreen) {
            let _ = disable_raw_mode();
            return Err(err);
        }
        let backend = CrosstermBackend::new(stdout);
        let mut terminal = match Terminal::new(backend) {
            Ok(t) => t,
            Err(err) => {
                let _ = disable_raw_mode();
                let mut out = io::stdout();
                let _ = execute!(out, LeaveAlternateScreen);
                return Err(err);
            }
        };
        terminal.clear()?;
        Ok(Self { terminal })
    }

    /// Temporarily suspend raw mode & alternate screen, run `f` (e.g. `$EDITOR`), then restore TUI.
    fn suspend_and_run<F, R>(&mut self, f: F) -> io::Result<R>
    where
        F: FnOnce() -> R,
    {
        disable_raw_mode()?;
        execute!(self.terminal.backend_mut(), LeaveAlternateScreen)?;
        self.terminal.show_cursor()?;

        let result = f();

        let reenter_alt = execute!(self.terminal.backend_mut(), EnterAlternateScreen);
        let reenter_raw = enable_raw_mode();
        let clear_res = self.terminal.clear();
        reenter_alt?;
        reenter_raw?;
        clear_res?;
        Ok(result)
    }
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        let _ = disable_raw_mode();
        let _ = execute!(self.terminal.backend_mut(), LeaveAlternateScreen);
        let _ = self.terminal.show_cursor();
    }
}

fn install_panic_hook() {
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = disable_raw_mode();
        let mut stdout = io::stdout();
        let _ = execute!(stdout, LeaveAlternateScreen);
        default_hook(info);
    }));
}

fn run_tui(
    app: &mut App,
    store: &mut BoardStore,
    mut watcher: Option<&mut BoardWatcher>,
) -> io::Result<()> {
    install_panic_hook();
    let mut guard = TerminalGuard::enter()?;
    let mut last_rescan = Instant::now();
    let rescan_interval = Duration::from_secs(SAFETY_RESCAN_SECS);
    let poll_timeout = Duration::from_millis(EVENT_POLL_MS);

    loop {
        guard.terminal.draw(|frame| ui::render(frame, app, store))?;

        // 1. Poll keyboard / resize events.
        if event::poll(poll_timeout)? {
            match event::read()? {
                Event::Key(key) if matches!(key.kind, KeyEventKind::Press | KeyEventKind::Repeat) => {
                    match app.handle_key(key, store) {
                        AppEffect::None => {}
                        AppEffect::Quit => break,
                        AppEffect::ForceRescan => {
                            store.reload_all();
                            if let Some(w) = watcher.as_deref_mut() {
                                w.sync_watches(store);
                            }
                            last_rescan = Instant::now();
                            app.status_message = store
                                .last_warning
                                .clone()
                                .or_else(|| Some("Reloaded".to_string()));
                            app.rebuild(store);
                        }
                        AppEffect::MarkSeen { board, card_id } => {
                            if let Err(err) = store.mark_card_seen(&board, &card_id) {
                                app.status_message = Some(format!("seen.json save failed: {err}"));
                            } else {
                                app.rebuild(store);
                            }
                        }
                        AppEffect::AnswerDecision {
                            board,
                            card_id,
                            slug,
                            answer,
                        } => match store.answer_decision(&board, &card_id, slug.as_deref(), &answer)
                        {
                            Ok(posted) => {
                                app.record_posted_decision(posted, Instant::now());
                                app.rebuild(store);
                            }
                            Err(err) => {
                                app.status_message = Some(format!("decision failed: {err}"));
                            }
                        },
                        AppEffect::UndoDecision(posted) => match store.undo_decision(&posted) {
                            Ok(()) => {
                                app.status_message = Some(format!("Undid {}", posted.summary));
                                app.rebuild(store);
                            }
                            Err(err) => {
                                app.status_message = Some(format!("undo failed: {err}"));
                            }
                        },
                        AppEffect::AddComment {
                            board,
                            card_id,
                            text,
                        } => match store.add_comment(&board, &card_id, &text) {
                            Ok(_) => {
                                app.status_message = Some(format!("Commented on {card_id}"));
                                app.rebuild(store);
                            }
                            Err(err) => {
                                app.status_message = Some(format!("comment failed: {err}"));
                            }
                        },
                        AppEffect::ToggleSubtask {
                            board,
                            card_id,
                            subtask_index,
                        } => match store.toggle_subtask(&board, &card_id, subtask_index) {
                            Ok((done, _)) => {
                                let mark = if done { "✓" } else { "○" };
                                app.status_message = Some(format!(
                                    "{mark} Subtask #{}",
                                    subtask_index + 1
                                ));
                                app.rebuild(store);
                            }
                            Err(err) => {
                                app.status_message = Some(format!("subtask failed: {err}"));
                            }
                        },
                        AppEffect::MoveCard {
                            board,
                            card_id,
                            column,
                        } => match store.move_card(&board, &card_id, &column) {
                            Ok(true) => {
                                app.status_message = Some(format!("Moved to {column}"));
                                app.rebuild(store);
                            }
                            Ok(false) => {
                                app.status_message = Some(format!("Already in {column}"));
                            }
                            Err(err) => {
                                app.status_message = Some(format!("move failed: {err}"));
                            }
                        },
                        AppEffect::MoveCardStep {
                            board,
                            card_id,
                            delta,
                        } => match store.move_card_step(&board, &card_id, delta) {
                            Ok(Some(col)) => {
                                app.status_message = Some(format!("Moved to {col}"));
                                app.rebuild(store);
                            }
                            Ok(None) => {
                                let edge = if delta < 0 { "first" } else { "last" };
                                app.status_message = Some(format!("Already in {edge} column"));
                            }
                            Err(err) => {
                                app.status_message = Some(format!("move failed: {err}"));
                            }
                        },
                        AppEffect::ToggleDone { board, card_id } => {
                            match store.toggle_done(&board, &card_id) {
                                Ok((true, col)) => {
                                    app.status_message = Some(format!("Marked done ({col})"));
                                    app.rebuild(store);
                                }
                                Ok((false, col)) => {
                                    app.status_message = Some(format!("Reopened ({col})"));
                                    app.rebuild(store);
                                }
                                Err(err) => {
                                    app.status_message = Some(format!("toggle done failed: {err}"));
                                }
                            }
                        }
                        AppEffect::SetTags {
                            board,
                            card_id,
                            raw_tags,
                        } => match store.set_card_tags(&board, &card_id, &raw_tags) {
                            Ok(changes) => {
                                if changes.added.is_empty() && changes.removed.is_empty() {
                                    app.status_message = Some("Tags unchanged".to_string());
                                } else {
                                    app.status_message = Some(format!(
                                        "Tags updated (+{} -{})",
                                        changes.added.len(),
                                        changes.removed.len()
                                    ));
                                    app.rebuild(store);
                                }
                            }
                            Err(err) => {
                                app.status_message = Some(format!("tags failed: {err}"));
                            }
                        },
                        AppEffect::CreateCard {
                            board,
                            column,
                            title,
                        } => match store.create_card(&board, &column, &title) {
                            Ok(card_id) => {
                                app.rebuild(store);
                                app.select_card(&board, &card_id);
                                app.status_message = Some(format!("Created {card_id}"));
                            }
                            Err(err) => {
                                app.status_message = Some(format!("create failed: {err}"));
                            }
                        },
                        AppEffect::CopyCardLink { board, card_id } => {
                            match store.card_link(&board, &card_id) {
                                Ok(url) => {
                                    if let Err(err) =
                                        write_osc52(guard.terminal.backend_mut(), &url)
                                    {
                                        app.status_message = Some(format!("copy failed: {err}"));
                                    } else {
                                        app.status_message = Some(format!("Copied {url}"));
                                    }
                                }
                                Err(err) => {
                                    app.status_message = Some(format!("link failed: {err}"));
                                }
                            }
                        }
                        AppEffect::OpenCardLink { board, card_id } => {
                            match store.card_link(&board, &card_id) {
                                Ok(url) => match open_url_in_browser(&url) {
                                    Ok(()) => {
                                        app.status_message = Some("Opened in browser".to_string());
                                    }
                                    Err(err) => {
                                        app.status_message = Some(format!("open failed: {err}"));
                                    }
                                },
                                Err(err) => {
                                    app.status_message = Some(format!("link failed: {err}"));
                                }
                            }
                        }
                        AppEffect::EditCard { board, card_id } => {
                            if let Some(card_path) = store.card_md_path(&board, &card_id) {
                                let before_raw = fs::read_to_string(&card_path).unwrap_or_default();
                                let editor = resolve_editor_command_env();
                                let edit_res = guard.suspend_and_run(|| {
                                    run_editor_command(&editor, &card_path)
                                })?;
                                match edit_res {
                                    Ok(()) => match store.record_external_card_edit(
                                        &board,
                                        &card_id,
                                        &before_raw,
                                    ) {
                                        Ok(true) => {
                                            app.status_message = Some(format!("Edited {card_id}"));
                                            app.rebuild(store);
                                        }
                                        Ok(false) => {
                                            app.status_message = Some("No changes".to_string());
                                        }
                                        Err(err) => {
                                            app.status_message = Some(format!("reload failed: {err}"));
                                        }
                                    },
                                    Err(err) => {
                                        app.status_message = Some(format!("editor failed: {err}"));
                                    }
                                }
                            } else {
                                app.status_message = Some(format!("card {card_id} not found"));
                            }
                        }
                        AppEffect::EditTuiConfig => {
                            let tui_path = store.config.tui_config_path.clone();
                            match ensure_tui_config_exists(&tui_path) {
                                Ok(_) => {
                                    let editor = resolve_editor_command_env();
                                    let edit_res = guard.suspend_and_run(|| {
                                        run_editor_command(&editor, &tui_path)
                                    })?;
                                    match edit_res {
                                        Ok(()) => match store.reload_tui_config_from_disk() {
                                            Ok(()) => {
                                                app.status_message =
                                                    Some("Reloaded tui.toml".to_string());
                                                app.rebuild(store);
                                            }
                                            Err(err) => {
                                                app.status_message = Some(err);
                                            }
                                        },
                                        Err(err) => {
                                            app.status_message =
                                                Some(format!("editor failed: {err}"));
                                        }
                                    }
                                }
                                Err(err) => {
                                    app.status_message = Some(format!("tui.toml seed failed: {err}"));
                                }
                            }
                        }
                    }
                }
                Event::Resize(_, _) => {
                    // Next iteration redraws automatically at the new size.
                }
                _ => {}
            }
        }

        // Expire 10-second undo toast automatically when its window elapses.
        app.expire_undo(Instant::now());

        // 2. Drain debounced filesystem watcher events.
        if let Some(w) = watcher.as_deref_mut() {
            if let Some(batch) = w.poll_batch(store) {
                let outcome = store.apply_watch_batch(&batch);
                if outcome.boards_changed {
                    w.sync_watches(store);
                }
                if let Some(warn) = outcome.warning {
                    app.status_message = Some(warn);
                }
                if outcome.boards_changed
                    || outcome.cards_changed
                    || outcome.sync_changed
                    || outcome.tui_config_reloaded
                {
                    app.rebuild(store);
                }
            }
        }

        // 3. 30-second safety-net rescan + sync status refresh.
        if last_rescan.elapsed() >= rescan_interval {
            store.reload_all();
            if let Some(w) = watcher.as_deref_mut() {
                w.sync_watches(store);
            }
            last_rescan = Instant::now();
            app.rebuild(store);
        }
    }

    Ok(())
}
