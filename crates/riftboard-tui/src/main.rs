//! `riftboard-tui` binary entry point: terminal lifecycle, panic hook, and synchronous event loop.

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
