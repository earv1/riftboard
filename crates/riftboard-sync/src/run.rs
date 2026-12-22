//! `riftboard-sync boards run`: board sync daemon loop, per-board worker threads, and telemetry.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use riftboard_boards::list::{config_dir, list_path, seal_list_links, BoardEntry, BoardList, Role};
use riftboard_boards::meta::{read_name, write_board_md_if_absent};
use riftboard_boards::run::{
    write_run_status, BoardRunState, RunStatus, RUN_LOCK_FILE, RUN_STATUS_FILE,
};
use riftpipe::net::rendezvous::DiscoveryConfig;
use riftpipe::security::secrets::{seal_dir, unseal, SEALED_PREFIX};
use riftpipe::sync::connect::{run_connect_accept, run_connect_dial, ConnectOptions};
use riftpipe::sync::mesh;
use riftpipe::sync::telemetry_producer::{
    load_telemetry_ticket, TelemetryProducer, TelemetryProducerConfig, TelemetryStopReason,
};

use crate::boards;

/// Parsed CLI options for `boards run`.
#[derive(Clone, Default)]
struct RunOpts {
    metrics: Option<String>,
    manifest: Option<String>,
    signal: Option<String>,
    restricted: bool,
    grant: Vec<String>,
    name: Option<String>,
    new_board: bool,
    access: Option<String>,
    discovery: Option<String>,
    pkarr_relays: Vec<String>,
    direct_dht: bool,
    print_ticket: bool,
    state_dir: Option<String>,
    file: bool,
    include: Vec<String>,
    exclude: Vec<String>,
    no_default_ignore: bool,
    once: bool,
}

/// Parse `args[3..]` (after `riftboard-sync boards run`) into [`RunOpts`].
fn parse_run_opts(args: &[String]) -> RunOpts {
    let slice = &args[3.min(args.len())..];
    let mut o = RunOpts::default();
    let mut i = 0;
    while i < slice.len() {
        match slice[i].as_str() {
            "--restricted" => o.restricted = true,
            "--new-board" => o.new_board = true,
            "--direct-dht" => o.direct_dht = true,
            "--print-ticket" => o.print_ticket = true,
            "--file" => o.file = true,
            "--no-default-ignore" | "--include-ignored" => o.no_default_ignore = true,
            "--once" => o.once = true,
            "--include" => {
                if let Some(v) = slice.get(i + 1).cloned() {
                    o.include.push(v);
                }
                i += 1;
            }
            "--exclude" => {
                if let Some(v) = slice.get(i + 1).cloned() {
                    o.exclude.push(v);
                }
                i += 1;
            }
            "--state-dir" => {
                o.state_dir = slice.get(i + 1).cloned();
                i += 1;
            }
            "--grant" => {
                if let Some(v) = slice.get(i + 1).cloned() {
                    o.grant.push(v);
                }
                i += 1;
            }
            "--name" => {
                o.name = slice.get(i + 1).cloned();
                i += 1;
            }
            "--access" => {
                o.access = slice.get(i + 1).cloned();
                i += 1;
            }
            "--metrics" => {
                o.metrics = slice.get(i + 1).cloned();
                i += 1;
            }
            "--manifest" => {
                o.manifest = slice.get(i + 1).cloned();
                i += 1;
            }
            "--signal" => {
                o.signal = slice.get(i + 1).cloned();
                i += 1;
            }
            "--discovery" => {
                o.discovery = slice.get(i + 1).cloned();
                i += 1;
            }
            "--pkarr-relay" => {
                if let Some(v) = slice.get(i + 1).cloned() {
                    o.pkarr_relays.push(v);
                }
                i += 1;
            }
            _ => {}
        }
        i += 1;
    }
    o
}

/// Discovery settings from `--discovery` / `--pkarr-relay` / `--direct-dht`.
fn discovery_config(opts: &RunOpts) -> Result<DiscoveryConfig, String> {
    use riftpipe_core::network::rendezvous::{parse_relays, DiscoveryMode};
    let v = opts.discovery.as_deref().unwrap_or("");
    let mode = DiscoveryMode::parse(v)
        .ok_or_else(|| format!("unknown --discovery {v} (expected n0|dht|both)"))?;
    let pkarr_relays = if opts.pkarr_relays.is_empty() {
        None
    } else {
        parse_relays(&opts.pkarr_relays.join(",")).map_err(|p| format!("bad --pkarr-relay {p}"))?
    };
    if mode == DiscoveryMode::N0 && pkarr_relays.is_some() {
        eprintln!("[discovery] --pkarr-relay ignored with --discovery n0");
    }
    if !mode.uses_rendezvous() && opts.direct_dht {
        eprintln!("[discovery] --direct-dht ignored with --discovery n0");
    }
    let direct_dht = mode.uses_rendezvous() && opts.direct_dht;
    Ok(DiscoveryConfig {
        mode,
        pkarr_relays,
        direct_dht,
    })
}

fn to_connect_options(opts: &RunOpts, discovery: DiscoveryConfig) -> ConnectOptions {
    ConnectOptions {
        manifest: opts.manifest.as_ref().map(std::path::PathBuf::from),
        metrics: opts.metrics.as_ref().map(std::path::PathBuf::from),
        signal: opts.signal.clone(),
        restricted: opts.restricted,
        grant: opts.grant.clone(),
        name: opts.name.clone(),
        new_board: opts.new_board,
        access: opts.access.clone(),
        discovery,
        print_ticket: opts.print_ticket,
        state_dir: opts.state_dir.as_ref().map(std::path::PathBuf::from),
        file: opts.file,
        include: opts.include.clone(),
        exclude: opts.exclude.clone(),
        no_default_ignore: opts.no_default_ignore,
        once: opts.once,
    }
}

fn unix_now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn entry_without_name(e: &BoardEntry) -> BoardEntry {
    let mut c = e.clone();
    c.name = None;
    c
}

/// Before `boards run` starts a board: seal its dir, seed a missing host board.md, and open the
/// link. `list_seal_error` = why the list's plaintext links couldn't be sealed; a board still
/// holding one isn't started. Returns the plaintext link (a join) or None (a host);
/// Err = why the board isn't started (no secret in it).
fn prepare_managed_board(
    entry: &BoardEntry,
    list_seal_error: Option<&str>,
) -> Result<Option<String>, String> {
    std::fs::create_dir_all(&entry.dir)
        .and_then(|()| seal_dir(&entry.dir))
        .map_err(|e| format!("sealing its secrets in {}: {e}", entry.dir.display()))?;
    if entry.role == Role::Host {
        let name = read_name(&entry.dir);
        let name = name
            .as_deref()
            .or(entry.name.as_deref())
            .unwrap_or(&entry.slug);
        write_board_md_if_absent(&entry.dir, name)
            .map_err(|e| format!("seeding {}: {e}", entry.dir.join("board.md").display()))?;
    }
    let Some(link) = entry.link.as_deref() else {
        return Ok(None);
    };
    if let Some(why) = list_seal_error.filter(|_| !link.starts_with(SEALED_PREFIX)) {
        return Err(format!(
            "its link is still in plaintext and couldn't be sealed: {why}"
        ));
    }
    let plain = unseal(link).map_err(|e| format!("its link: {e}"))?;
    String::from_utf8(plain)
        .map(Some)
        .map_err(|_| "its link isn't text".to_string())
}

pub async fn boards_run(args: &[String]) {
    let opts = parse_run_opts(args);
    if let Err(e) = discovery_config(&opts) {
        eprintln!("[riftboard-sync] {e}");
        std::process::exit(2);
    }

    let status_path = config_dir().join(RUN_STATUS_FILE);
    if let Some(parent) = status_path.parent().filter(|p| !p.as_os_str().is_empty()) {
        let _ = std::fs::create_dir_all(parent);
    }
    // Held for the whole run (the kernel drops it however we exit): one `boards run` per config
    // dir, and `boards status` reads a live run from it — no heartbeat rewrites. Retried for a
    // second: `boards alive` and riftboard probe it.
    let _run_lock = match riftpipe::sync::control::hold_lock_retrying(&config_dir().join(RUN_LOCK_FILE)) {
        Ok(Some(lock)) => lock,
        Ok(None) => {
            let pid = std::fs::read_to_string(&status_path)
                .ok()
                .and_then(|t| serde_json::from_str::<RunStatus>(&t).ok())
                .map(|s| format!(" (pid {})", s.pid))
                .unwrap_or_default();
            eprintln!("riftboard-sync boards run is already running{pid}");
            std::process::exit(1);
        }
        Err(e) => {
            eprintln!(
                "[boards] can't lock {}: {e}",
                config_dir().join(RUN_LOCK_FILE).display()
            );
            std::process::exit(1);
        }
    };
    let mut last_status = Vec::new();

    let status = Arc::new(Mutex::new(RunStatus::default()));
    let mut running: HashMap<String, RunningBoard> = HashMap::new();
    // Threads of boards stopped because the list changed, until they end.
    let mut stopping: Vec<std::thread::JoinHandle<()>> = Vec::new();
    let mut tick = tokio::time::interval(Duration::from_secs(5));
    let mut warned_empty = false;
    // Boards that couldn't be prepared, with the reason last printed (printed once per reason).
    let mut failed: HashMap<String, String> = HashMap::new();

    #[cfg(unix)]
    let mut sigterm = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        .expect("install SIGTERM handler");

    loop {
        #[cfg(unix)]
        {
            tokio::select! {
                _ = tick.tick() => {}
                _ = tokio::signal::ctrl_c() => break,
                _ = sigterm.recv() => break,
            }
        }
        #[cfg(not(unix))]
        {
            tokio::select! {
                _ = tick.tick() => {}
                _ = tokio::signal::ctrl_c() => break,
            }
        }
        stopping.retain(|t| !t.is_finished());

        let lp = list_path();
        match BoardList::load(&lp) {
            Ok(mut list) => {
                // A join from before sealing holds its link in plaintext: seal it in the list
                // first. If that fails, those boards don't start (below).
                let mut list_seal_error = None;
                if list
                    .boards
                    .iter()
                    .any(|b| b.link.as_deref().is_some_and(|l| !l.starts_with(SEALED_PREFIX)))
                {
                    match seal_list_links(&lp) {
                        Ok(sealed) => list = sealed,
                        Err(e) => list_seal_error = Some(e.to_string()),
                    }
                }

                let to_stop: Vec<String> = running
                    .iter()
                    .filter(|(slug, cur)| match list.get(slug) {
                        Some(next) => entry_without_name(next) != entry_without_name(&cur.entry),
                        None => true,
                    })
                    .map(|(slug, _)| slug.clone())
                    .collect();
                for slug in to_stop {
                    if let Some(board) = running.remove(&slug) {
                        let _ = board.stop.send(());
                        stopping.push(board.thread);
                    }
                    status.lock().unwrap().boards.remove(&slug);
                }
                failed.retain(|slug, _| {
                    let keep = list.get(slug).is_some();
                    if !keep {
                        status.lock().unwrap().boards.remove(slug);
                    }
                    keep
                });

                if list.boards.is_empty() {
                    if !warned_empty {
                        eprintln!(
                            "[boards] no boards on this device's list ({}) — riftboard-sync boards host|join",
                            lp.display()
                        );
                        warned_empty = true;
                    }
                } else {
                    warned_empty = false;
                }

                for entry in list.boards {
                    if running.contains_key(&entry.slug) {
                        continue;
                    }
                    let slug = entry.slug.clone();
                    // The board's secrets sealed, its link opened: else it isn't started.
                    let link = match prepare_managed_board(&entry, list_seal_error.as_deref()) {
                        Ok(link) => link,
                        Err(why) => {
                            if failed.get(&slug) != Some(&why) {
                                eprintln!("[boards] {slug}: not started — {why}");
                            }
                            status.lock().unwrap().boards.insert(
                                slug.clone(),
                                BoardRunState {
                                    state: "retrying".to_string(),
                                    since: unix_now_secs(),
                                    error: Some(why.clone()),
                                },
                            );
                            failed.insert(slug, why);
                            continue;
                        }
                    };
                    failed.remove(&slug);
                    let (stop_tx, stop_rx) = tokio::sync::oneshot::channel();
                    let mut thread_entry = entry.clone();
                    thread_entry.link = link;
                    let thread_opts = opts.clone();
                    let thread_status = Arc::clone(&status);
                    match std::thread::Builder::new()
                        .name(format!("board-{slug}"))
                        .spawn(move || {
                            board_thread(thread_entry, thread_opts, stop_rx, thread_status)
                        }) {
                        Ok(thread) => {
                            running.insert(
                                slug,
                                RunningBoard {
                                    entry,
                                    stop: stop_tx,
                                    thread,
                                },
                            );
                        }
                        Err(e) => {
                            eprintln!("[boards] {slug}: failed to spawn thread: {e}");
                        }
                    }
                }
            }
            Err(e) => {
                eprintln!(
                    "[boards] can't read {}: {e} — keeping the boards running",
                    lp.display()
                );
            }
        }

        // Only when a board's state changed: an idle run writes nothing. A failed write is
        // retried on the next tick.
        let _ = write_run_status(
            &status_path,
            &mut status.lock().unwrap(),
            &mut last_status,
            unix_now_secs(),
        );
    }
    // Ctrl-C or SIGTERM.
    stop_boards(running, stopping).await;
    let _ = std::fs::remove_file(&status_path);
    std::process::exit(0);
}

/// A board `boards run` started: its list entry, the sender that stops its session, its thread.
struct RunningBoard {
    entry: BoardEntry,
    stop: tokio::sync::oneshot::Sender<()>,
    thread: std::thread::JoinHandle<()>,
}

/// How long `boards run`, on Ctrl-C or SIGTERM, waits for its boards' sessions to end.
const BOARDS_STOP_WAIT: Duration = Duration::from_secs(2);

/// `boards run` got Ctrl-C or SIGTERM: stop every board and wait (up to [`BOARDS_STOP_WAIT`]) for
/// their threads (`threads`: those already told to stop), so each session writes "stopped" to its
/// `.riftpipe-sync.json` while it still holds its peer lock.
async fn stop_boards(
    running: HashMap<String, RunningBoard>,
    mut threads: Vec<std::thread::JoinHandle<()>>,
) {
    for board in running.into_values() {
        let _ = board.stop.send(());
        threads.push(board.thread);
    }
    let deadline = tokio::time::Instant::now() + BOARDS_STOP_WAIT;
    while threads.iter().any(|t| !t.is_finished()) && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

type BoardTelemetryHandles = (
    Option<tokio::sync::watch::Sender<riftpipe_core::sync::telemetry::SyncTelemetrySnapshot>>,
    Option<tokio::sync::oneshot::Sender<()>>,
    Option<tokio::task::JoinHandle<()>>,
);

fn spawn_board_telemetry(entry: &BoardEntry, discovery: DiscoveryConfig) -> BoardTelemetryHandles {
    let telemetry_ticket = match load_telemetry_ticket(&entry.dir) {
        Ok(Some(t)) => t,
        Ok(None) => {
            eprintln!(
                "[telemetry] {}: telemetry enabled in boards.toml, but no sealed telemetry ticket is stored — run `riftboard-sync boards telemetry enable {}`",
                entry.slug, entry.slug
            );
            return (None, None, None);
        }
        Err(e) => {
            eprintln!(
                "[telemetry] {}: failed to read sealed telemetry ticket: {e}",
                entry.slug
            );
            return (None, None, None);
        }
    };

    let board_binding = match boards::resolve_board_binding(entry) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("[telemetry] {}: {e}", entry.slug);
            return (None, None, None);
        }
    };

    let device_key = match mesh::load_or_create_device(&entry.dir) {
        Ok(k) => k,
        Err(e) => {
            eprintln!("[telemetry] {}: could not load device key: {e}", entry.slug);
            return (None, None, None);
        }
    };

    let mut cfg = TelemetryProducerConfig::new(
        entry.dir.clone(),
        board_binding,
        device_key,
        telemetry_ticket,
        discovery,
    );
    cfg.cap_bytes = entry.effective_telemetry_cap_bytes();

    let (tx, rx) = mesh::telemetry_channel();
    let (stop_tx, stop_rx) = tokio::sync::oneshot::channel();
    let slug = entry.slug.clone();
    let handle = tokio::spawn(async move {
        match TelemetryProducer::run(cfg, rx, stop_rx).await {
            Ok(TelemetryStopReason::Shutdown) => {}
            Ok(TelemetryStopReason::ManifestInvalidated(why)) => {
                eprintln!("[telemetry] {slug}: stopped cleanly ({why})");
            }
            Ok(TelemetryStopReason::MeshEnded) => {
                eprintln!("[telemetry] {slug}: telemetry mesh session ended");
            }
            Err(e) => {
                eprintln!("[telemetry] {slug}: producer error: {e}");
            }
        }
    });

    (Some(tx), Some(stop_tx), Some(handle))
}

fn board_thread(
    entry: BoardEntry,
    mut opts: RunOpts,
    stop: tokio::sync::oneshot::Receiver<()>,
    status: Arc<Mutex<RunStatus>>,
) {
    let rt = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(r) => r,
        Err(e) => {
            eprintln!("[boards] {}: failed to build runtime: {e}", entry.slug);
            return;
        }
    };

    let dir = entry.dir.to_string_lossy().into_owned();
    rt.block_on(async move {
        let stopped = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);
        {
            let stopped = stopped.clone();
            tokio::spawn(async move {
                let _ = stop.await;
                stopped.store(true, std::sync::atomic::Ordering::SeqCst);
                let _ = shutdown_tx.send(true);
            });
        }

        loop {
            if stopped.load(std::sync::atomic::Ordering::SeqCst) {
                return;
            }
            match entry.role {
                Role::Host => {
                    opts.access = entry.access.clone();
                    eprintln!("[boards] {}: starting host in {dir}", entry.slug);
                }
                Role::Join => {
                    opts.restricted = entry.restricted;
                    opts.name = entry.request_name.clone();
                    eprintln!("[boards] {}: starting join in {dir}", entry.slug);
                }
            }

            {
                let mut st = status.lock().unwrap();
                st.boards.insert(
                    entry.slug.clone(),
                    BoardRunState {
                        state: "running".to_string(),
                        since: unix_now_secs(),
                        error: None,
                    },
                );
            }

            let discovery = discovery_config(&opts).expect("checked");
            let connect_opts = to_connect_options(&opts, discovery.clone());
            let (session_stop_tx, session_stop_rx) = tokio::sync::oneshot::channel();
            let mut watch_stop = shutdown_rx.clone();
            let stop_bridge = tokio::spawn(async move {
                if *watch_stop.borrow() || watch_stop.changed().await.is_ok() {
                    let _ = session_stop_tx.send(());
                }
            });
            let (telemetry_tx, telemetry_stop_tx, telemetry_task) = if entry.telemetry {
                spawn_board_telemetry(&entry, discovery)
            } else {
                (None, None, None)
            };
            let res = match entry.role {
                Role::Host => {
                    run_connect_accept(
                        Path::new(&dir),
                        &connect_opts,
                        Some(session_stop_rx),
                        telemetry_tx,
                    )
                    .await
                }
                Role::Join => {
                    let link = entry.link.as_deref().unwrap_or("");
                    run_connect_dial(
                        link,
                        Path::new(&dir),
                        &connect_opts,
                        Some(session_stop_rx),
                        telemetry_tx,
                    )
                    .await
                }
            };
            stop_bridge.abort();
            if let Some(stop_tx) = telemetry_stop_tx {
                let _ = stop_tx.send(());
            }
            if let Some(handle) = telemetry_task {
                let _ = handle.await;
            }
            if stopped.load(std::sync::atomic::Ordering::SeqCst) {
                return;
            }

            let (msg, err_opt) = match res {
                Ok(()) => ("ok".to_string(), None),
                Err(e) => {
                    let s = e.to_string();
                    (s.clone(), Some(s))
                }
            };
            eprintln!(
                "[boards] {}: session ended ({msg}) — restarting in 10 s",
                entry.slug
            );
            {
                let mut st = status.lock().unwrap();
                st.boards.insert(
                    entry.slug.clone(),
                    BoardRunState {
                        state: "retrying".to_string(),
                        since: unix_now_secs(),
                        error: err_opt,
                    },
                );
            }

            let mut watch_sleep = shutdown_rx.clone();
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_secs(10)) => {}
                _ = watch_sleep.changed() => return,
            }
        }
    });
}
