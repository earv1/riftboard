//! `riftboard-sync`: native board sync daemon and board-management CLI for riftboard.

mod boards;
mod run;

use riftboard_boards::list::resolve_dir;

/// Parse 64 hex chars into a 32-byte array (a device id or a seed).
fn hex_to_32(s: &str) -> Option<[u8; 32]> {
    if s.len() != 64 || !s.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(out)
}

fn split_state_dir_flag(args: &[String]) -> (Option<std::path::PathBuf>, Vec<&str>) {
    let mut state_dir = None;
    let mut rest = Vec::new();
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--state-dir" {
            if let Some(v) = args.get(i + 1) {
                state_dir = Some(std::path::PathBuf::from(v));
                i += 2;
                continue;
            }
        }
        rest.push(args[i].as_str());
        i += 1;
    }
    (state_dir, rest)
}

fn print_usage() {
    eprintln!("riftboard-sync — native board sync daemon and board-management CLI");
    eprintln!("usage:");
    eprintln!("  riftboard-sync boards <host|join|list|link|remove|run|status|alive|telemetry|reset-auth-mark|delegate-claim|claim|resync>");
    eprintln!("  riftboard-sync device-id <dir|board>");
    eprintln!("  riftboard-sync requests <dir|board> [--state-dir <path>] [--json]");
    eprintln!("  riftboard-sync members <dir|board> [--state-dir <path>] [--json]");
    eprintln!("  riftboard-sync approve [<dir|board>] <device-id|safety-code> [--state-dir <path>]");
    eprintln!("  riftboard-sync access [<dir|board>] [restricted|viewer|editor] [--state-dir <path>]");
    eprintln!("  riftboard-sync grant [<dir|board>] <device-id> [--state-dir <path>]");
    eprintln!("  riftboard-sync revoke [<dir|board>] <device-id> [--state-dir <path>]");
    eprintln!("  riftboard-sync resync <dir|board>");
    eprintln!("  riftboard-sync delegate-claim <dir|board> <device-id> [--force]");
    eprintln!("  riftboard-sync claim <dir|board> [--force]");
}

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str).unwrap_or("help") {
        // Print (creating if absent) the device id for `<dir|board>/.device` — so a
        // founder can `--grant` it. The seed stays local; only the public id prints.
        "device-id" => match args.get(2) {
            Some(dir) => {
                let path = resolve_dir(dir);
                let _ = std::fs::create_dir_all(&path);
                match riftpipe::sync::mesh::load_or_create_device(&path) {
                    Ok(key) => {
                        let id: String = key.id().iter().map(|b| format!("{b:02x}")).collect();
                        println!("{id}");
                    }
                    Err(e) => {
                        eprintln!("[riftboard-sync] device-id: {}/.device: {e}", path.display());
                        std::process::exit(1);
                    }
                }
            }
            None => eprintln!("usage: riftboard-sync device-id <dir|board>"),
        },
        // Live admin commands on a running restricted peer: queue a revoke/grant by
        // appending to <dir>/.riftpipe-control, which the running mesh loop polls once a second.
        "revoke" | "grant" => {
            let verb = args[1].clone();
            let (state_dir, pos) = split_state_dir_flag(&args[2..]);
            let parsed = match (state_dir, pos.as_slice()) {
                (Some(sd), [id]) if hex_to_32(id).is_some() => Some((sd, *id)),
                (Some(sd), [_, id]) if hex_to_32(id).is_some() => Some((sd, *id)),
                (None, [dir, id]) if hex_to_32(id).is_some() => Some((resolve_dir(dir), *id)),
                _ => None,
            };
            match parsed {
                Some((path, id)) => match riftpipe::sync::control::append(&path, &verb, id) {
                    Ok(()) => println!(
                        "queued `{verb} {id}` for the running restricted peer on {}",
                        path.display()
                    ),
                    Err(e) => eprintln!("[riftboard-sync] {verb} failed: {e}"),
                },
                None => eprintln!(
                    "usage: riftboard-sync {verb} [<dir|board>] <device-id> [--state-dir <path>]"
                ),
            }
        }
        "resync" => match args.get(2) {
            Some(dir) if !dir.starts_with('-') && args.len() == 3 => {
                let path = resolve_dir(dir);
                match riftpipe::sync::control::request_resync(&path) {
                    Ok(()) => println!("queued `resync` for the running peer on {}", path.display()),
                    Err(e) => {
                        eprintln!("[riftboard-sync] resync failed: {e}");
                        std::process::exit(1);
                    }
                }
            }
            _ => {
                eprintln!("usage: riftboard-sync resync <dir|board>");
                std::process::exit(2);
            }
        },
        "delegate-claim" => {
            let mut force = false;
            let mut pos = Vec::new();
            for a in &args[2..] {
                if a == "--force" {
                    force = true;
                } else if a.starts_with('-') {
                    eprintln!("[riftboard-sync] delegate-claim: unknown flag {a}");
                    std::process::exit(2);
                } else {
                    pos.push(a.as_str());
                }
            }
            let [dir, id] = pos.as_slice() else {
                eprintln!("usage: riftboard-sync delegate-claim <dir|board> <device-id> [--force]");
                std::process::exit(2);
            };
            let Some(target) = hex_to_32(id) else {
                eprintln!("[riftboard-sync] delegate-claim: invalid device-id (expected 64 hex chars)");
                std::process::exit(2);
            };
            let path = resolve_dir(dir);
            match riftpipe::sync::mesh::delegate_claim_dir(&path, target, force) {
                Ok(token) => println!("{token}"),
                Err(e) => {
                    eprintln!("[riftboard-sync] delegate-claim: {e}");
                    std::process::exit(1);
                }
            }
        }
        "claim" => {
            let mut force = false;
            let mut pos = Vec::new();
            for a in &args[2..] {
                if a == "--force" {
                    force = true;
                } else if a.starts_with('-') {
                    eprintln!("[riftboard-sync] claim: unknown flag {a}");
                    std::process::exit(2);
                } else {
                    pos.push(a.as_str());
                }
            }
            let [dir] = pos.as_slice() else {
                eprintln!("usage: riftboard-sync claim <dir|board> [--force]");
                std::process::exit(2);
            };
            let path = resolve_dir(dir);
            match riftpipe::sync::mesh::claim_dir(&path, force) {
                Ok(true) => println!("queued claim for the running peer on {}", path.display()),
                Ok(false) => println!("claimed board in {}", path.display()),
                Err(e) => {
                    eprintln!("[riftboard-sync] claim: {e}");
                    std::process::exit(1);
                }
            }
        }
        // Read-only views of a running restricted peer's auth state, written to
        // <dir>/.riftpipe-auth.json by the mesh loop (`riftpipe::sync::control`).
        "requests" | "members" => {
            let verb = args[1].as_str();
            let (state_dir, raw_pos) = split_state_dir_flag(&args[2..]);
            let json = raw_pos.contains(&"--json");
            let pos: Vec<&str> = raw_pos.into_iter().filter(|a| *a != "--json").collect();
            let path = match (state_dir, pos.first()) {
                (Some(sd), _) => sd,
                (None, Some(dir)) => resolve_dir(dir),
                (None, None) => {
                    eprintln!("usage: riftboard-sync requests|members <dir|board> [--state-dir <path>] [--json]");
                    std::process::exit(2);
                }
            };
            let Some(state) = riftpipe::sync::control::read_state(&path) else {
                eprintln!(
                    "[riftboard-sync] no auth state in {} — run `riftboard-sync boards run` on a restricted board first",
                    path.display()
                );
                std::process::exit(1);
            };
            if let Some(w) = riftpipe::sync::control::stale_warning(&path, &state) {
                eprintln!("{w}");
            }
            if json {
                println!(
                    "{}",
                    state.get(verb).cloned().unwrap_or(serde_json::json!([]))
                );
            } else if verb == "requests" {
                let lines = riftpipe::sync::control::format_requests(&state);
                if lines.is_empty() {
                    eprintln!("no pending requests");
                }
                if riftpipe::sync::control::inbox_overflowed(&state) {
                    eprintln!(
                        "[riftboard-sync] warning: the request list overflowed this session — some requests were dropped; \
                         approve by device id, not safety code"
                    );
                }
                for line in lines {
                    println!("{line}");
                }
            } else {
                for line in riftpipe::sync::control::format_members(&state) {
                    println!("{line}");
                }
            }
        }
        // The general-access dial of a running Admin peer: print it, or queue a change
        // through the same control file `grant`/`revoke` use.
        "access" => {
            let (state_dir, pos) = split_state_dir_flag(&args[2..]);
            let (path, mode_arg) = match (state_dir, pos.as_slice()) {
                (Some(sd), []) => (sd, None),
                (Some(sd), [m]) if riftpipe_core::security::epoch::AccessMode::parse(m).is_some() => {
                    (sd, Some(*m))
                }
                (Some(sd), [_dir]) => (sd, None),
                (Some(sd), [_dir, m]) => (sd, Some(*m)),
                (None, [dir]) => (resolve_dir(dir), None),
                (None, [dir, m]) => (resolve_dir(dir), Some(*m)),
                _ => {
                    eprintln!(
                        "usage: riftboard-sync access [<dir|board>] [restricted|viewer|editor] [--state-dir <path>]"
                    );
                    std::process::exit(2);
                }
            };
            match mode_arg {
                None => match riftpipe::sync::control::read_state(&path) {
                    Some(s) => {
                        if let Some(w) = riftpipe::sync::control::stale_warning(&path, &s) {
                            eprintln!("{w}");
                        }
                        println!(
                            "{}",
                            s.get("access").and_then(|v| v.as_str()).unwrap_or("unknown")
                        );
                    }
                    None => {
                        eprintln!(
                            "[riftboard-sync] no auth state in {} — no peer with a device identity is running on it.",
                            path.display()
                        );
                        std::process::exit(1);
                    }
                },
                Some(m) if riftpipe_core::security::epoch::AccessMode::parse(m).is_some() => {
                    let state = riftpipe::sync::control::read_state(&path);
                    if state
                        .as_ref()
                        .and_then(|s| s.get("role"))
                        .and_then(|r| r.as_str())
                        != Some("admin")
                    {
                        eprintln!(
                            "[riftboard-sync] warning: the peer on {} isn't a running Admin — it will ignore this",
                            path.display()
                        );
                    }
                    match riftpipe::sync::control::append(&path, "access", m) {
                        Ok(()) => println!(
                            "queued `access {m}` for the running peer on {}",
                            path.display()
                        ),
                        Err(e) => {
                            eprintln!("[riftboard-sync] access failed: {e}");
                            std::process::exit(1);
                        }
                    }
                }
                Some(m) => {
                    eprintln!(
                        "[riftboard-sync] access: expected restricted, viewer or editor (got {m:?})"
                    );
                    std::process::exit(2);
                }
            }
        }
        // Resolve a device id or safety code against the running peer's auth
        // state, then queue it through the same control file `grant`/`revoke` use.
        "approve" => {
            let (state_dir, pos) = split_state_dir_flag(&args[2..]);
            let (path, target) = match (state_dir, pos.as_slice()) {
                (Some(sd), [t, rest @ ..])
                    if !rest.is_empty()
                        || riftpipe::sync::control::resolve_approve_target(None, t).is_ok()
                        || hex_to_32(t).is_some() =>
                {
                    if rest.is_empty() {
                        (sd, (*t).to_string())
                    } else if hex_to_32(t).is_some()
                        || t.chars().all(|c| c.is_ascii_digit() || c == '-')
                    {
                        let mut combined = (*t).to_string();
                        for r in rest {
                            combined.push_str(r);
                        }
                        (sd, combined)
                    } else {
                        (sd, rest.concat())
                    }
                }
                (Some(sd), [t]) => (sd, (*t).to_string()),
                (None, [dir, rest @ ..]) if !rest.is_empty() => (resolve_dir(dir), rest.concat()),
                _ => {
                    eprintln!(
                        "usage: riftboard-sync approve [<dir|board>] <device-id|safety-code> [--state-dir <path>]"
                    );
                    std::process::exit(2);
                }
            };
            let state = riftpipe::sync::control::read_state(&path);
            if let Some(w) = state
                .as_ref()
                .and_then(|s| riftpipe::sync::control::stale_warning(&path, s))
            {
                eprintln!("{w}");
            }
            match riftpipe::sync::control::resolve_approve_target(state.as_ref(), &target) {
                Ok((id, label)) => {
                    let hex: String = id.iter().map(|b| format!("{b:02x}")).collect();
                    match riftpipe::sync::control::append(&path, "approve", &hex) {
                        Ok(()) => {
                            let suffix = label.map(|l| format!(" {l}")).unwrap_or_default();
                            println!(
                                "queued `approve` for device {hex}{suffix} — the running restricted admin peer on {} grants it and wraps the read key",
                                path.display()
                            );
                        }
                        Err(e) => {
                            eprintln!("[riftboard-sync] approve failed: {e}");
                            std::process::exit(1);
                        }
                    }
                }
                Err(m) => {
                    eprintln!("[riftboard-sync] approve: {m}");
                    std::process::exit(1);
                }
            }
        }
        "boards" if args.get(2).map(String::as_str) == Some("run") => run::boards_run(&args).await,
        "boards" if args.get(2).map(String::as_str) == Some("telemetry") => {
            std::process::exit(boards::run_telemetry(&args).await)
        }
        "boards" => std::process::exit(boards::run(&args)),
        "-h" | "--help" | "help" => {
            print_usage();
        }
        "-V" | "--version" => {
            println!("riftboard-sync {}", env!("CARGO_PKG_VERSION"));
        }
        other => {
            eprintln!("[riftboard-sync] unknown subcommand {other:?}");
            print_usage();
            std::process::exit(2);
        }
    }
}
