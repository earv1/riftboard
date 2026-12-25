//! CLI argument parsing, `config.toml` resolution, and `tui.toml` view loading.
//!
//! Parity with `cli/config.ts` and `docs/tui-design.md` §4.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use riftboard_core::views::TuiConfig;

/// Default Riftboard web app URL when nothing else is configured.
pub const DEFAULT_WEB_URL: &str = "https://earv1.github.io/riftboard/";

/// Subcommand mode for `riftboard-tui`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum CliSubcommand {
    /// Interactive terminal UI (default).
    #[default]
    Tui,
    /// Non-TTY open-decisions listing (`riftboard-tui decisions [--json]`).
    Decisions { json: bool },
}

/// Parsed command-line flags for `riftboard-tui`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CliArgs {
    pub subcommand: CliSubcommand,
    pub dir: Option<String>,
    pub author: Option<String>,
    pub views: Option<PathBuf>,
    pub board: Option<String>,
    pub lock_board: bool,
    pub view: Option<String>,
    pub log_file: Option<String>,
    pub decisions_only: bool,
    pub show_help: bool,
    pub show_version: bool,
}

impl CliArgs {
    /// Parse CLI arguments (excluding argv[0]).
    pub fn parse<I, S>(args: I) -> Result<Self, String>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let mut out = Self::default();
        let mut iter = args.into_iter().map(|s| s.as_ref().to_string());
        let mut is_decisions = false;
        let mut json = false;

        while let Some(arg) = iter.next() {
            match arg.as_str() {
                "-h" | "--help" => out.show_help = true,
                "-V" | "--version" => out.show_version = true,
                "decisions" if !is_decisions => is_decisions = true,
                "--json" => json = true,
                "--decisions" | "--decisions-only" => out.decisions_only = true,
                "--only" | "--lock-board" => out.lock_board = true,
                "--only-board" => {
                    let val = iter
                        .next()
                        .ok_or_else(|| "missing value for --only-board".to_string())?;
                    out.board = Some(val);
                    out.lock_board = true;
                }
                "--dir" => {
                    let val = iter
                        .next()
                        .ok_or_else(|| "missing value for --dir".to_string())?;
                    out.dir = Some(val);
                }
                "--author" => {
                    let val = iter
                        .next()
                        .ok_or_else(|| "missing value for --author".to_string())?;
                    out.author = Some(val);
                }
                "--views" => {
                    let val = iter
                        .next()
                        .ok_or_else(|| "missing value for --views".to_string())?;
                    out.views = Some(PathBuf::from(val));
                }
                "--board" => {
                    let val = iter
                        .next()
                        .ok_or_else(|| "missing value for --board".to_string())?;
                    out.board = Some(val);
                }
                "--view" => {
                    let val = iter
                        .next()
                        .ok_or_else(|| "missing value for --view".to_string())?;
                    out.view = Some(val);
                }
                "--log-file" => {
                    let val = iter
                        .next()
                        .ok_or_else(|| "missing value for --log-file".to_string())?;
                    out.log_file = Some(val);
                }
                other => {
                    if let Some(val) = other.strip_prefix("--dir=") {
                        out.dir = Some(val.to_string());
                    } else if let Some(val) = other.strip_prefix("--author=") {
                        out.author = Some(val.to_string());
                    } else if let Some(val) = other.strip_prefix("--views=") {
                        out.views = Some(PathBuf::from(val));
                    } else if let Some(val) = other.strip_prefix("--board=") {
                        out.board = Some(val.to_string());
                    } else if let Some(val) = other.strip_prefix("--only-board=") {
                        out.board = Some(val.to_string());
                        out.lock_board = true;
                    } else if let Some(val) = other.strip_prefix("--view=") {
                        out.view = Some(val.to_string());
                    } else if let Some(val) = other.strip_prefix("--log-file=") {
                        out.log_file = Some(val.to_string());
                    } else {
                        return Err(format!("unknown argument: {other}"));
                    }
                }
            }
        }

        if json && !is_decisions {
            return Err("--json is only valid with the 'decisions' subcommand".to_string());
        }
        if is_decisions && out.decisions_only {
            return Err("cannot combine 'decisions' subcommand with --decisions".to_string());
        }
        if out.lock_board && non_empty(out.board.as_deref()).is_none() {
            return Err(
                "--only / --lock-board requires --board <slug> (or use --only-board <slug>)"
                    .to_string(),
            );
        }
        if is_decisions {
            out.subcommand = CliSubcommand::Decisions { json };
        }

        Ok(out)
    }
}

/// Usage text printed for `-h` / `--help`.
pub fn usage_text() -> String {
    format!(
        "riftboard-tui {} — native terminal client for riftboard\n\n\
         USAGE:\n\
         \x20   riftboard-tui [OPTIONS]\n\
         \x20   riftboard-tui --only-board <slug> [--dir <boards>]\n\
         \x20   riftboard-tui --decisions [--board <slug>] [--only] [--dir <boards>]\n\
         \x20   riftboard-tui decisions [--json] [--board <slug>] [--dir <boards>]\n\n\
         SUBCOMMANDS:\n\
         \x20   decisions          List open decisions across boards (non-TTY)\n\n\
         OPTIONS:\n\
         \x20   --decisions        Open standalone full-screen Decisions inbox (alias: --decisions-only)\n\
         \x20   --dir <boards>     Boards root directory (default: ~/boards or config.toml)\n\
         \x20   --author <name>    Author name for attribution & device id\n\
         \x20   --views <path>     Path to tui.toml saved-views config\n\
         \x20   --board <slug>     Initial active board (TUI) or board filter (decisions)\n\
         \x20   --only             Lock TUI to --board <slug> only (alias: --lock-board)\n\
         \x20   --only-board <slug>  Shorthand for --board <slug> --only\n\
         \x20   --view <id>        Initial saved view id (overrides default_view)\n\
         \x20   --log-file <path>  Diagnostic log file path (or 'off'; env: RIFTBOARD_TUI_LOG)\n\
         \x20   --json             Emit structured JSON (with `decisions` subcommand)\n\
         \x20   -V, --version      Print version and exit\n\
         \x20   -h, --help         Print help and exit\n",
        env!("CARGO_PKG_VERSION")
    )
}

/// Resolved runtime paths and settings for `riftboard-tui`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedConfig {
    /// Root directory containing board folders (fallback discovery alongside `boards.toml`).
    pub boards_dir: PathBuf,
    /// Optional author name (`--author`, `$RIFTBOARD_AUTHOR`, or `config.toml`).
    pub author: Option<String>,
    /// Riftboard web app URL (`$RIFTBOARD_WEB_URL`, `config.toml`, or default).
    pub web_url: String,
    /// Path to `~/.config/riftboard/config.toml`.
    pub config_path: PathBuf,
    /// Directory for riftboard local state (`seen.json`, `install-id`, default `tui.toml`).
    pub riftboard_config_dir: PathBuf,
    /// Path to `tui.toml` (`--views`, `$RIFTBOARD_TUI_CONFIG`, or `<config_dir>/tui.toml`).
    pub tui_config_path: PathBuf,
    /// Directory for riftpipe config (`boards.toml`, `boards-run.json`, `boards-run.lock`).
    pub riftpipe_config_dir: PathBuf,
    /// Path to `seen.json`.
    pub seen_path: PathBuf,
    /// Optional startup board slug override (`--board`).
    pub initial_board: Option<String>,
    /// Optional strict single-board lock (`--only-board <slug>` or `--board <slug> --only`).
    pub locked_board: Option<String>,
    /// Optional startup view id override (`--view`).
    pub initial_view: Option<String>,
}

/// Expand leading `~` or `~/` using `home`.
pub fn expand_home(path: &str, home: Option<&str>) -> PathBuf {
    if path == "~" {
        return PathBuf::from(home.unwrap_or(path));
    }
    if let Some(rest) = path.strip_prefix("~/") {
        if let Some(h) = home {
            return PathBuf::from(h).join(rest);
        }
    }
    PathBuf::from(path)
}

/// Strip one pair of surrounding `"` and unescape `\\`, `\"` (parity with `cli/config.ts`).
fn unquote(raw: &str) -> String {
    let s = raw.trim();
    let inner = if s.len() >= 2 && s.starts_with('"') && s.ends_with('"') {
        &s[1..s.len() - 1]
    } else {
        s
    };
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.next() {
                Some('"') => out.push('"'),
                Some('\\') => out.push('\\'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(ch);
        }
    }
    out
}

/// Parse flat `key = "value"` pairs from `config.toml` (parity with `cli/config.ts` `parseRawRow`).
fn parse_flat_config(text: &str) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with('[') {
            continue;
        }
        let Some((key, val)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        if key.is_empty() {
            continue;
        }
        map.insert(key.to_string(), unquote(val));
    }
    map
}

fn non_empty(val: Option<&str>) -> Option<String> {
    val.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// Resolve configuration from CLI flags, an environment lookup closure, and a file reader closure.
pub fn resolve_config_with<E, R>(
    args: &CliArgs,
    mut env: E,
    mut read_file: R,
) -> ResolvedConfig
where
    E: FnMut(&str) -> Option<String>,
    R: FnMut(&Path) -> Option<String>,
{
    let home = env("HOME");
    let xdg_config = env("XDG_CONFIG_HOME")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(home.as_deref().unwrap_or(".")).join(".config")
        });

    let riftboard_config_dir = env("RIFTBOARD_CONFIG_DIR")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| xdg_config.join("riftboard"));

    let config_path = env("RIFTBOARD_CONFIG")
        .filter(|s| !s.is_empty())
        .map(|p| expand_home(&p, home.as_deref()))
        .unwrap_or_else(|| riftboard_config_dir.join("config.toml"));

    let riftpipe_config_dir = env("RIFTPIPE_CONFIG_DIR")
        .filter(|s| !s.is_empty())
        .map(|p| expand_home(&p, home.as_deref()))
        .unwrap_or_else(|| xdg_config.join("riftpipe"));

    let file_values = read_file(&config_path)
        .map(|text| parse_flat_config(&text))
        .unwrap_or_default();

    let dir_raw = args
        .dir
        .clone()
        .or_else(|| env("RIFTBOARD_DIR").filter(|s| !s.is_empty()))
        .or_else(|| file_values.get("dir").cloned())
        .unwrap_or_else(|| "~/boards".to_string());
    let boards_dir = expand_home(&dir_raw, home.as_deref());

    let author = non_empty(args.author.as_deref())
        .or_else(|| non_empty(env("RIFTBOARD_AUTHOR").as_deref()))
        .or_else(|| non_empty(file_values.get("author").map(String::as_str)));

    let web_url = non_empty(env("RIFTBOARD_WEB_URL").as_deref())
        .or_else(|| non_empty(file_values.get("web_url").map(String::as_str)))
        .unwrap_or_else(|| DEFAULT_WEB_URL.to_string());

    let tui_config_path = args
        .views
        .clone()
        .or_else(|| {
            env("RIFTBOARD_TUI_CONFIG")
                .filter(|s| !s.is_empty())
                .map(|p| expand_home(&p, home.as_deref()))
        })
        .unwrap_or_else(|| riftboard_config_dir.join("tui.toml"));

    let seen_path = riftboard_config_dir.join("seen.json");

    let initial_board = non_empty(args.board.as_deref());
    let locked_board = if args.lock_board {
        initial_board.clone()
    } else {
        None
    };

    ResolvedConfig {
        boards_dir,
        author,
        web_url,
        config_path,
        riftboard_config_dir,
        tui_config_path,
        riftpipe_config_dir,
        seen_path,
        initial_board,
        locked_board,
        initial_view: args.view.clone(),
    }
}

/// Resolve configuration from the live process environment and filesystem.
pub fn resolve_config(args: &CliArgs) -> ResolvedConfig {
    resolve_config_with(
        args,
        |key| std::env::var(key).ok(),
        |path| std::fs::read_to_string(path).ok(),
    )
}

/// Load `TuiConfig` from `path`, falling back to built-in defaults if the file does not exist.
pub fn load_tui_config(path: &Path) -> Result<TuiConfig, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => TuiConfig::from_toml_str(&text)
            .map_err(|e| format!("invalid {}: {e}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(TuiConfig::default()),
        Err(e) => Err(format!("could not read {}: {e}", path.display())),
    }
}

/// Resolve a guaranteed non-empty author name for writing comments and events:
/// explicit `--author` / `RIFTBOARD_AUTHOR` / `config.toml`, falling back to `$USER`, then `"owner"`.
pub fn resolve_effective_author(configured: Option<&str>, user_env: Option<&str>) -> String {
    non_empty(configured)
        .or_else(|| non_empty(user_env))
        .unwrap_or_else(|| "owner".to_string())
}

/// Resolve the effective author using the live process `$USER` environment variable.
pub fn effective_author(config: &ResolvedConfig) -> String {
    let user_env = std::env::var("USER").ok();
    resolve_effective_author(config.author.as_deref(), user_env.as_deref())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cli_args_parse_flags_and_equals_form() {
        let parsed = CliArgs::parse([
            "--dir",
            "/tmp/boards",
            "--author=alice",
            "--views",
            "/tmp/tui.toml",
            "--board=riftpipe",
            "--view",
            "review",
        ])
        .unwrap();
        assert_eq!(parsed.dir.as_deref(), Some("/tmp/boards"));
        assert_eq!(parsed.author.as_deref(), Some("alice"));
        assert_eq!(parsed.views, Some(PathBuf::from("/tmp/tui.toml")));
        assert_eq!(parsed.board.as_deref(), Some("riftpipe"));
        assert_eq!(parsed.view.as_deref(), Some("review"));
        assert!(!parsed.show_help);
        assert!(!parsed.show_version);
    }

    #[test]
    fn cli_args_reject_unknown_or_missing_value() {
        assert!(CliArgs::parse(["--unknown"]).is_err());
        assert!(CliArgs::parse(["--dir"]).is_err());
        assert!(CliArgs::parse(["--view"]).is_err());
    }

    #[test]
    fn resolve_config_precedence_matches_cli_config_ts() {
        let env_map = BTreeMap::from([
            ("HOME", "/Users/tester"),
            ("RIFTBOARD_DIR", "~/env-boards"),
            ("RIFTBOARD_AUTHOR", "env-author"),
        ]);
        let config_text = r#"
# comment
dir = "~/file-boards"
author = "file-author"
web_url = "https://board.example.test/"
"#;

        // Env overrides file, flags override env.
        let cfg = resolve_config_with(
            &CliArgs::default(),
            |k| env_map.get(k).map(|s| s.to_string()),
            |_| Some(config_text.to_string()),
        );
        assert_eq!(cfg.boards_dir, PathBuf::from("/Users/tester/env-boards"));
        assert_eq!(cfg.author.as_deref(), Some("env-author"));
        assert_eq!(cfg.web_url, "https://board.example.test/");
        assert_eq!(
            cfg.tui_config_path,
            PathBuf::from("/Users/tester/.config/riftboard/tui.toml")
        );
        assert_eq!(
            cfg.riftpipe_config_dir,
            PathBuf::from("/Users/tester/.config/riftpipe")
        );

        let flag_args = CliArgs {
            dir: Some("/custom/boards".into()),
            author: Some("flag-author".into()),
            views: Some(PathBuf::from("/custom/views.toml")),
            ..Default::default()
        };
        let cfg2 = resolve_config_with(
            &flag_args,
            |k| env_map.get(k).map(|s| s.to_string()),
            |_| Some(config_text.to_string()),
        );
        assert_eq!(cfg2.boards_dir, PathBuf::from("/custom/boards"));
        assert_eq!(cfg2.author.as_deref(), Some("flag-author"));
        assert_eq!(cfg2.tui_config_path, PathBuf::from("/custom/views.toml"));
    }

    #[test]
    fn resolve_config_defaults_without_file_or_env() {
        let cfg = resolve_config_with(
            &CliArgs::default(),
            |k| (k == "HOME").then(|| "/home/u".to_string()),
            |_| None,
        );
        assert_eq!(cfg.boards_dir, PathBuf::from("/home/u/boards"));
        assert_eq!(cfg.author, None);
        assert_eq!(cfg.web_url, DEFAULT_WEB_URL);
    }

    #[test]
    fn load_tui_config_falls_back_to_builtins_when_missing() {
        let missing = std::env::temp_dir().join("riftboard-tui-nonexistent-views.toml");
        let cfg = load_tui_config(&missing).unwrap();
        let names: Vec<&str> = cfg.views.iter().map(|v| v.name.as_str()).collect();
        assert_eq!(names, vec!["Dec", "Me", "Rev", "Board"]);
    }

    #[test]
    fn cli_args_parse_decisions_subcommand_and_json() {
        let parsed = CliArgs::parse(["decisions", "--json", "--board", "riftpipe", "--dir=/tmp/b"])
            .unwrap();
        assert_eq!(parsed.subcommand, CliSubcommand::Decisions { json: true });
        assert_eq!(parsed.board.as_deref(), Some("riftpipe"));
        assert_eq!(parsed.dir.as_deref(), Some("/tmp/b"));

        let text = CliArgs::parse(["decisions"]).unwrap();
        assert_eq!(text.subcommand, CliSubcommand::Decisions { json: false });

        assert!(CliArgs::parse(["--json"]).is_err());
        assert!(usage_text().contains("riftboard-tui decisions [--json]"));
    }

    #[test]
    fn effective_author_falls_back_to_user_then_owner() {
        assert_eq!(
            resolve_effective_author(Some("alice"), Some("bob")),
            "alice"
        );
        assert_eq!(resolve_effective_author(Some("  "), Some("bob")), "bob");
        assert_eq!(resolve_effective_author(None, Some("bob")), "bob");
        assert_eq!(resolve_effective_author(None, Some("  ")), "owner");
        assert_eq!(resolve_effective_author(None, None), "owner");
    }

    #[test]
    fn cli_args_parse_log_file_flag_and_equals_form() {
        let parsed = CliArgs::parse(["--log-file", "/tmp/custom.log"]).unwrap();
        assert_eq!(parsed.log_file.as_deref(), Some("/tmp/custom.log"));

        let parsed_eq = CliArgs::parse(["--log-file=off"]).unwrap();
        assert_eq!(parsed_eq.log_file.as_deref(), Some("off"));

        assert!(CliArgs::parse(["--log-file"]).is_err());
        assert!(usage_text().contains("--log-file <path>"));
    }

    #[test]
    fn cli_args_parse_decisions_only_flags() {
        let a = CliArgs::parse(["--decisions", "--board", "riftpipe"]).unwrap();
        assert_eq!(a.subcommand, CliSubcommand::Tui);
        assert!(a.decisions_only);
        assert_eq!(a.board.as_deref(), Some("riftpipe"));

        let b = CliArgs::parse(["--decisions-only"]).unwrap();
        assert_eq!(b.subcommand, CliSubcommand::Tui);
        assert!(b.decisions_only);

        assert!(CliArgs::parse(["decisions", "--decisions"]).is_err());
        assert!(usage_text().contains("--decisions"));
        assert!(usage_text().contains("--decisions-only"));
    }

    #[test]
    fn cli_args_parse_single_board_lock_flags() {
        let a = CliArgs::parse(["--only-board", "riftpipe"]).unwrap();
        assert_eq!(a.board.as_deref(), Some("riftpipe"));
        assert!(a.lock_board);

        let b = CliArgs::parse(["--only-board=homeserver", "--decisions"]).unwrap();
        assert_eq!(b.board.as_deref(), Some("homeserver"));
        assert!(b.lock_board);
        assert!(b.decisions_only);

        let c = CliArgs::parse(["--board", "riftpipe", "--only"]).unwrap();
        assert_eq!(c.board.as_deref(), Some("riftpipe"));
        assert!(c.lock_board);

        let d = CliArgs::parse(["--board=riftpipe", "--lock-board"]).unwrap();
        assert_eq!(d.board.as_deref(), Some("riftpipe"));
        assert!(d.lock_board);

        // Validation errors.
        assert!(CliArgs::parse(["--only"]).is_err());
        assert!(CliArgs::parse(["--lock-board"]).is_err());
        assert!(CliArgs::parse(["--only-board"]).is_err());
        assert!(CliArgs::parse(["--only-board="]).is_err());
        assert!(CliArgs::parse(["--board", "  ", "--only"]).is_err());

        let resolved = resolve_config_with(&a, |_| None, |_| None);
        assert_eq!(resolved.initial_board.as_deref(), Some("riftpipe"));
        assert_eq!(resolved.locked_board.as_deref(), Some("riftpipe"));

        let unlocked = CliArgs::parse(["--board", "riftpipe"]).unwrap();
        let resolved_unlocked = resolve_config_with(&unlocked, |_| None, |_| None);
        assert_eq!(resolved_unlocked.initial_board.as_deref(), Some("riftpipe"));
        assert_eq!(resolved_unlocked.locked_board, None);

        assert!(usage_text().contains("--only-board"));
        assert!(usage_text().contains("--only"));
        assert!(usage_text().contains("--lock-board"));
    }
}
