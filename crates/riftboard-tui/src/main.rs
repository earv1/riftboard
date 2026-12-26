//! `riftboard-tui` binary entry point: terminal lifecycle, panic hook, and synchronous event loop.

use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Stdout};
use std::process::ExitCode;
use std::time::{Duration, Instant};

use crossterm::event::{
    self, DisableMouseCapture, EnableMouseCapture, Event, KeyEventKind,
};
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
use riftboard_tui::diag_log::{resolve_log_path, DiagLog};
use riftboard_tui::store::{
    badge_from_health, BoardStore, BoardWatcher, SyncBadge, SAFETY_RESCAN_SECS,
};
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

    let log_path = resolve_log_path(args.log_file.as_deref(), |k| std::env::var(k).ok());
    let log = DiagLog::new(log_path);

    let resolved = resolve_config(&args);
    let mut store = BoardStore::load(resolved);

    if let CliSubcommand::Decisions { json } = args.subcommand {
        let mut stdout = io::stdout().lock();
        if let Err(err) = run_decisions(&store, args.board.as_deref(), json, &mut stdout) {
            log.error(&format!("decisions failed: {err}"));
            eprintln!("riftboard-tui decisions: {err}");
            return ExitCode::FAILURE;
        }
        return ExitCode::SUCCESS;
    }

    let log_display = log
        .path()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| "off".to_string());
    log.info(&format!(
        "riftboard-tui v{} pid={} author={} boards={} config={} log={}",
        env!("CARGO_PKG_VERSION"),
        std::process::id(),
        store.author,
        store.boards.len(),
        store.config.config_path.display(),
        log_display
    ));
    if let Some(ref warn) = store.last_warning {
        log.warn(&format!("board load warning: {warn}"));
    }

    let mut watcher = match BoardWatcher::start(&store) {
        Ok(w) => {
            log.info("file watcher started");
            Some(w)
        }
        Err(err) => {
            log.warn(&format!("file watcher unavailable: {err}; using 30s rescan"));
            store.last_warning = Some(format!("file watcher unavailable ({err}); using 30s rescan"));
            None
        }
    };
    let mut app = if args.decisions_only {
        App::new_decisions(&store)
    } else {
        App::new(&store)
    };

    if let Err(err) = run_tui(&mut app, &mut store, watcher.as_mut(), &log) {
        log.error(&format!("fatal error: {err}"));
        eprintln!("riftboard-tui: {err}");
        return ExitCode::FAILURE;
    }
    log.info("riftboard-tui shutting down cleanly");
    ExitCode::SUCCESS
}

struct TerminalGuard {
    terminal: Terminal<CrosstermBackend<Stdout>>,
}

impl TerminalGuard {
    fn enter() -> io::Result<Self> {
        enable_raw_mode()?;
        let mut stdout = io::stdout();
        if let Err(err) = execute!(stdout, EnterAlternateScreen, EnableMouseCapture) {
            let _ = disable_raw_mode();
            return Err(err);
        }
        let backend = CrosstermBackend::new(stdout);
        let mut terminal = match Terminal::new(backend) {
            Ok(t) => t,
            Err(err) => {
                let _ = disable_raw_mode();
                let mut out = io::stdout();
                let _ = execute!(out, DisableMouseCapture, LeaveAlternateScreen);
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
        execute!(
            self.terminal.backend_mut(),
            DisableMouseCapture,
            LeaveAlternateScreen
        )?;
        self.terminal.show_cursor()?;

        let result = f();

        let reenter_alt = execute!(
            self.terminal.backend_mut(),
            EnterAlternateScreen,
            EnableMouseCapture
        );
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
        let _ = execute!(
            self.terminal.backend_mut(),
            DisableMouseCapture,
            LeaveAlternateScreen
        );
        let _ = self.terminal.show_cursor();
    }
}

fn install_panic_hook(log: DiagLog) {
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let msg = if let Some(s) = info.payload().downcast_ref::<&str>() {
            (*s).to_string()
        } else if let Some(s) = info.payload().downcast_ref::<String>() {
            s.clone()
        } else {
            "<non-string panic payload>".to_string()
        };
        let loc = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
            .unwrap_or_else(|| "<unknown>".to_string());
        log.panic(&format!("{msg} at {loc}"));

        let _ = disable_raw_mode();
        let mut stdout = io::stdout();
        let _ = execute!(stdout, DisableMouseCapture, LeaveAlternateScreen);
        default_hook(info);
    }));
}

fn format_sync_badge(badge: &SyncBadge) -> String {
    match badge {
        SyncBadge::Synced { peers } => format!("connected (peers={peers})"),
        SyncBadge::Offline => "disconnected".to_string(),
        SyncBadge::Held { reason } => format!("blocked ({reason})"),
        SyncBadge::Stopped => "stopped".to_string(),
    }
}

fn snapshot_sync_states(store: &BoardStore) -> BTreeMap<String, SyncBadge> {
    store
        .boards
        .iter()
        .map(|(slug, b)| (slug.clone(), badge_from_health(&b.sync_health)))
        .collect()
}

fn log_sync_transitions(
    prev: &mut BTreeMap<String, SyncBadge>,
    store: &BoardStore,
    log: &DiagLog,
) {
    let next = snapshot_sync_states(store);
    for (slug, next_badge) in &next {
        match prev.get(slug) {
            Some(old_badge) if old_badge != next_badge => {
                let msg = format!(
                    "sync {slug}: {} -> {}",
                    format_sync_badge(old_badge),
                    format_sync_badge(next_badge)
                );
                if matches!(next_badge, SyncBadge::Synced { .. }) {
                    log.info(&msg);
                } else {
                    log.warn(&msg);
                }
            }
            None => {
                log.info(&format!(
                    "sync {slug}: discovered ({})",
                    format_sync_badge(next_badge)
                ));
            }
            _ => {}
        }
    }
    *prev = next;
}

fn run_tui(
    app: &mut App,
    store: &mut BoardStore,
    mut watcher: Option<&mut BoardWatcher>,
    log: &DiagLog,
) -> io::Result<()> {
    install_panic_hook(log.clone());
    let mut guard = TerminalGuard::enter()?;
    let mut last_rescan = Instant::now();
    let rescan_interval = Duration::from_secs(SAFETY_RESCAN_SECS);
    let poll_timeout = Duration::from_millis(EVENT_POLL_MS);
    let mut sync_states = snapshot_sync_states(store);
    for (slug, badge) in &sync_states {
        log.info(&format!("sync {slug}: {}", format_sync_badge(badge)));
    }

    loop {
        guard.terminal.draw(|frame| ui::render(frame, app, store))?;

        // 1. Poll keyboard / mouse / resize events.
        if event::poll(poll_timeout)? {
            let effect = match event::read()? {
                Event::Key(key)
                    if matches!(key.kind, KeyEventKind::Press | KeyEventKind::Repeat) =>
                {
                    Some(app.handle_key(key, store))
                }
                Event::Mouse(mouse) => Some(app.handle_mouse(mouse, store)),
                Event::Resize(_, _) => None,
                _ => None,
            };
            if let Some(effect) = effect {
                match effect {
                        AppEffect::None => {}
                        AppEffect::Quit => break,
                        AppEffect::ForceRescan => {
                            store.reload_all();
                            if let Some(w) = watcher.as_deref_mut() {
                                w.sync_watches(store);
                            }
                            if let Some(ref warn) = store.last_warning {
                                log.warn(&format!("rescan warning: {warn}"));
                            }
                            log_sync_transitions(&mut sync_states, store, log);
                            last_rescan = Instant::now();
                            app.status_message = store
                                .last_warning
                                .clone()
                                .or_else(|| Some("Reloaded".to_string()));
                            app.rebuild(store);
                        }
                        AppEffect::MarkSeen { board, card_id } => {
                            if let Err(err) = store.mark_card_seen(&board, &card_id) {
                                log.warn(&format!("mark_card_seen failed ({board}/{card_id}): {err}"));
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
                                log.info(&format!(
                                    "decision posted: {board}/{card_id} ({})",
                                    posted.summary
                                ));
                                app.record_posted_decision(posted, Instant::now());
                                app.rebuild(store);
                            }
                            Err(err) => {
                                log.error(&format!(
                                    "decision post failed ({board}/{card_id}): {err}"
                                ));
                                app.status_message = Some(format!("decision failed: {err}"));
                            }
                        },
                        AppEffect::UndoDecision(posted) => match store.undo_decision(&posted) {
                            Ok(()) => {
                                log.info(&format!(
                                    "decision undone: {}/{} ({})",
                                    posted.board, posted.card_id, posted.summary
                                ));
                                app.record_undone_decision();
                                app.status_message = Some(format!("Undid {}", posted.summary));
                                app.rebuild(store);
                            }
                            Err(err) => {
                                log.error(&format!(
                                    "decision undo failed ({}/{}): {err}",
                                    posted.board, posted.card_id
                                ));
                                app.status_message = Some(format!("undo failed: {err}"));
                            }
                        },
                        AppEffect::AnswerDecisionArtifact {
                            board,
                            decision_id,
                            answer,
                        } => match store.answer_decision_artifact(&board, &decision_id, &answer) {
                            Ok(posted) => {
                                log.info(&format!(
                                    "decision artifact answered: {board}/{decision_id} ({})",
                                    posted.summary
                                ));
                                app.record_posted_decision_artifact(posted, Instant::now());
                                app.rebuild(store);
                            }
                            Err(err) => {
                                log.error(&format!(
                                    "decision artifact answer failed ({board}/{decision_id}): {err}"
                                ));
                                app.status_message = Some(format!("decision failed: {err}"));
                            }
                        },
                        AppEffect::UndoDecisionArtifact(posted) => {
                            match store.undo_decision_artifact(&posted) {
                                Ok(()) => {
                                    log.info(&format!(
                                        "decision artifact undone: {}/{} ({})",
                                        posted.board, posted.decision_id, posted.summary
                                    ));
                                    app.record_undone_decision();
                                    app.status_message = Some(format!("Undid {}", posted.summary));
                                    app.rebuild(store);
                                }
                                Err(err) => {
                                    log.error(&format!(
                                        "decision artifact undo failed ({}/{}): {err}",
                                        posted.board, posted.decision_id
                                    ));
                                    app.status_message = Some(format!("undo failed: {err}"));
                                }
                            }
                        }
                        AppEffect::AddComment {
                            board,
                            card_id,
                            text,
                        } => match store.add_comment(&board, &card_id, &text) {
                            Ok(comment) => {
                                log.info(&format!(
                                    "comment added: {board}/{card_id} ({})",
                                    comment.id
                                ));
                                app.status_message = Some(format!("Commented on {card_id}"));
                                app.rebuild(store);
                            }
                            Err(err) => {
                                log.error(&format!("comment failed ({board}/{card_id}): {err}"));
                                app.status_message = Some(format!("comment failed: {err}"));
                            }
                        },
                        AppEffect::ToggleSubtask {
                            board,
                            card_id,
                            subtask_index,
                        } => match store.toggle_subtask(&board, &card_id, subtask_index) {
                            Ok((done, _)) => {
                                log.info(&format!(
                                    "subtask toggled: {board}/{card_id} #{} done={done}",
                                    subtask_index + 1
                                ));
                                let mark = if done { "✓" } else { "○" };
                                app.status_message = Some(format!(
                                    "{mark} Subtask #{}",
                                    subtask_index + 1
                                ));
                                app.rebuild(store);
                            }
                            Err(err) => {
                                log.error(&format!(
                                    "subtask toggle failed ({board}/{card_id} #{}): {err}",
                                    subtask_index + 1
                                ));
                                app.status_message = Some(format!("subtask failed: {err}"));
                            }
                        },
                        AppEffect::MoveCard {
                            board,
                            card_id,
                            column,
                        } => match store.move_card(&board, &card_id, &column) {
                            Ok(true) => {
                                log.info(&format!("card moved: {board}/{card_id} -> {column}"));
                                app.status_message = Some(format!("Moved to {column}"));
                                app.rebuild(store);
                            }
                            Ok(false) => {
                                app.status_message = Some(format!("Already in {column}"));
                            }
                            Err(err) => {
                                log.error(&format!(
                                    "card move failed ({board}/{card_id} -> {column}): {err}"
                                ));
                                app.status_message = Some(format!("move failed: {err}"));
                            }
                        },
                        AppEffect::MoveCardStep {
                            board,
                            card_id,
                            delta,
                        } => match store.move_card_step(&board, &card_id, delta) {
                            Ok(Some(col)) => {
                                log.info(&format!("card moved: {board}/{card_id} -> {col}"));
                                app.status_message = Some(format!("Moved to {col}"));
                                app.rebuild(store);
                            }
                            Ok(None) => {
                                let edge = if delta < 0 { "first" } else { "last" };
                                app.status_message = Some(format!("Already in {edge} column"));
                            }
                            Err(err) => {
                                log.error(&format!("card move failed ({board}/{card_id}): {err}"));
                                app.status_message = Some(format!("move failed: {err}"));
                            }
                        },
                        AppEffect::ToggleDone { board, card_id } => {
                            match store.toggle_done(&board, &card_id) {
                                Ok((true, col)) => {
                                    log.info(&format!("card done: {board}/{card_id} ({col})"));
                                    app.status_message = Some(format!("Marked done ({col})"));
                                    app.rebuild(store);
                                }
                                Ok((false, col)) => {
                                    log.info(&format!("card reopened: {board}/{card_id} ({col})"));
                                    app.status_message = Some(format!("Reopened ({col})"));
                                    app.rebuild(store);
                                }
                                Err(err) => {
                                    log.error(&format!(
                                        "toggle done failed ({board}/{card_id}): {err}"
                                    ));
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
                                    log.info(&format!(
                                        "card tags updated: {board}/{card_id} +{} -{}",
                                        changes.added.len(),
                                        changes.removed.len()
                                    ));
                                    app.status_message = Some(format!(
                                        "Tags updated (+{} -{})",
                                        changes.added.len(),
                                        changes.removed.len()
                                    ));
                                    app.rebuild(store);
                                }
                            }
                            Err(err) => {
                                log.error(&format!("tags update failed ({board}/{card_id}): {err}"));
                                app.status_message = Some(format!("tags failed: {err}"));
                            }
                        },
                        AppEffect::CreateCard {
                            board,
                            column,
                            title,
                        } => match store.create_card(&board, &column, &title) {
                            Ok(card_id) => {
                                log.info(&format!("card created: {board}/{card_id} in {column}"));
                                app.rebuild(store);
                                app.select_card(&board, &card_id);
                                app.status_message = Some(format!("Created {card_id}"));
                            }
                            Err(err) => {
                                log.error(&format!("card create failed ({board}/{column}): {err}"));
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
                                log.info(&format!(
                                    "editor launch: {editor} {}",
                                    card_path.display()
                                ));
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
                                            log.info(&format!(
                                                "card edited via editor: {board}/{card_id}"
                                            ));
                                            app.status_message = Some(format!("Edited {card_id}"));
                                            app.rebuild(store);
                                        }
                                        Ok(false) => {
                                            log.info(&format!(
                                                "editor exited with no changes: {board}/{card_id}"
                                            ));
                                            app.status_message = Some("No changes".to_string());
                                        }
                                        Err(err) => {
                                            log.error(&format!(
                                                "card edit reload failed ({board}/{card_id}): {err}"
                                            ));
                                            app.status_message = Some(format!("reload failed: {err}"));
                                        }
                                    },
                                    Err(err) => {
                                        log.error(&format!(
                                            "editor failed ({board}/{card_id}): {err}"
                                        ));
                                        app.status_message = Some(format!("editor failed: {err}"));
                                    }
                                }
                            } else {
                                log.warn(&format!("editor target missing: {board}/{card_id}"));
                                app.status_message = Some(format!("card {card_id} not found"));
                            }
                        }
                        AppEffect::EditTuiConfig => {
                            let tui_path = store.config.tui_config_path.clone();
                            match ensure_tui_config_exists(&tui_path) {
                                Ok(_) => {
                                    let editor = resolve_editor_command_env();
                                    log.info(&format!(
                                        "editor launch: {editor} {}",
                                        tui_path.display()
                                    ));
                                    let edit_res = guard.suspend_and_run(|| {
                                        run_editor_command(&editor, &tui_path)
                                    })?;
                                    match edit_res {
                                        Ok(()) => match store.reload_tui_config_from_disk() {
                                            Ok(()) => {
                                                log.info("reloaded tui.toml");
                                                app.status_message =
                                                    Some("Reloaded tui.toml".to_string());
                                                app.rebuild(store);
                                            }
                                            Err(err) => {
                                                log.error(&format!("tui.toml reload failed: {err}"));
                                                app.status_message = Some(err);
                                            }
                                        },
                                        Err(err) => {
                                            log.error(&format!("tui.toml editor failed: {err}"));
                                            app.status_message =
                                                Some(format!("editor failed: {err}"));
                                        }
                                    }
                                }
                                Err(err) => {
                                    log.error(&format!("tui.toml seed failed: {err}"));
                                    app.status_message = Some(format!("tui.toml seed failed: {err}"));
                                }
                            }
                        }
                }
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
                    log.warn(&format!("reload warning: {warn}"));
                    app.status_message = Some(warn);
                }
                if outcome.boards_changed || outcome.sync_changed {
                    log_sync_transitions(&mut sync_states, store, log);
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
            if let Some(ref warn) = store.last_warning {
                log.warn(&format!("rescan warning: {warn}"));
            }
            log_sync_transitions(&mut sync_states, store, log);
            last_rescan = Instant::now();
            app.rebuild(store);
        }
    }

    Ok(())
}
