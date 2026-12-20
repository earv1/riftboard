//! Lightweight std-only rotating local diagnostic log for `riftboard-tui`.
//!
//! Writes single-line UTC-timestamped records (`<ISO-8601-UTC> [<LEVEL>] <message>`) to
//! `$XDG_STATE_HOME/riftboard/tui.log` (or `$HOME/.local/state/riftboard/tui.log`), rotating
//! into `tui.log.1` when a write would exceed 1 MiB. All I/O errors are swallowed so diagnostic
//! logging can never crash the TUI.

use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use crate::config::expand_home;
use crate::store::now_iso8601;

/// Maximum size in bytes of the active diagnostic log before rotating to `.1` (1 MiB).
pub const MAX_LOG_BYTES: u64 = 1024 * 1024;

/// Severity level for diagnostic log entries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogLevel {
    Info,
    Warn,
    Error,
    Panic,
}

impl LogLevel {
    pub fn as_str(self) -> &'static str {
        match self {
            LogLevel::Info => "INFO",
            LogLevel::Warn => "WARN",
            LogLevel::Error => "ERROR",
            LogLevel::Panic => "PANIC",
        }
    }
}

/// Resolve the diagnostic log path with precedence:
/// `--log-file` flag > `RIFTBOARD_TUI_LOG` env > `$XDG_STATE_HOME/riftboard/tui.log`
/// > `$HOME/.local/state/riftboard/tui.log`.
///
/// Passing `"off"` (case-insensitive) via flag or env disables file logging (`None`).
pub fn resolve_log_path<E>(flag: Option<&str>, mut env: E) -> Option<PathBuf>
where
    E: FnMut(&str) -> Option<String>,
{
    let home = env("HOME");
    let explicit = flag
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| {
            env("RIFTBOARD_TUI_LOG")
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        });

    if let Some(raw) = explicit {
        if raw.eq_ignore_ascii_case("off") {
            return None;
        }
        return Some(expand_home(&raw, home.as_deref()));
    }

    let state_base = env("XDG_STATE_HOME")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .map(|p| expand_home(&p, home.as_deref()))
        .unwrap_or_else(|| {
            PathBuf::from(home.as_deref().unwrap_or("."))
                .join(".local")
                .join("state")
        });

    Some(state_base.join("riftboard").join("tui.log"))
}

/// Compute the rotated backup path (`<path>.1`, e.g. `tui.log` -> `tui.log.1`).
pub fn rotated_path(path: &Path) -> PathBuf {
    let mut os = OsString::from(path.as_os_str());
    os.push(".1");
    PathBuf::from(os)
}

/// Format a single structured diagnostic log line (`<ISO-8601-UTC> [<LEVEL>] <message>\n`).
/// Embedded CR/LF characters are replaced with spaces so every record stays single-line.
pub fn format_log_line(ts: &str, level: LogLevel, message: &str) -> String {
    let clean = message.replace("\r\n", " ").replace(['\r', '\n'], " ");
    format!("{ts} [{}] {clean}\n", level.as_str())
}

#[derive(Debug)]
struct DiagLogInner {
    path: Option<PathBuf>,
    max_bytes: u64,
}

/// Thread-safe, cloneable handle to the rotating local diagnostic log.
#[derive(Debug, Clone)]
pub struct DiagLog {
    inner: Arc<Mutex<DiagLogInner>>,
}

impl DiagLog {
    /// Create a diagnostic logger targeting `path` (`None` disables file logging) with a 1 MiB cap.
    pub fn new(path: Option<PathBuf>) -> Self {
        Self::with_max_bytes(path, MAX_LOG_BYTES)
    }

    /// Create a no-op diagnostic logger (file logging disabled).
    pub fn disabled() -> Self {
        Self::new(None)
    }

    /// Create a diagnostic logger with a custom rotation threshold (useful in tests).
    pub fn with_max_bytes(path: Option<PathBuf>, max_bytes: u64) -> Self {
        Self {
            inner: Arc::new(Mutex::new(DiagLogInner { path, max_bytes })),
        }
    }

    /// Configured log file path, or `None` when logging is disabled (`off`).
    pub fn path(&self) -> Option<PathBuf> {
        let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        guard.path.clone()
    }

    /// Append a structured log entry at `level`. Never panics or returns an error.
    pub fn log(&self, level: LogLevel, message: &str) {
        let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let Some(ref path) = guard.path else {
            return;
        };
        let line = format_log_line(&now_iso8601(), level, message);
        let _ = write_rotating_line(path, &line, guard.max_bytes);
    }

    pub fn info(&self, message: &str) {
        self.log(LogLevel::Info, message);
    }

    pub fn warn(&self, message: &str) {
        self.log(LogLevel::Warn, message);
    }

    pub fn error(&self, message: &str) {
        self.log(LogLevel::Error, message);
    }

    pub fn panic(&self, message: &str) {
        self.log(LogLevel::Panic, message);
    }
}

fn write_rotating_line(path: &Path, line: &str, max_bytes: u64) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }

    let current_size = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    if current_size > 0 && current_size.saturating_add(line.len() as u64) > max_bytes {
        let backup = rotated_path(path);
        let _ = fs::remove_file(&backup);
        fs::rename(path, &backup)?;
    }

    let mut file = OpenOptions::new().create(true).append(true).open(path)?;
    file.write_all(line.as_bytes())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEST_COUNTER: AtomicU64 = AtomicU64::new(1);

    fn temp_dir(label: &str) -> PathBuf {
        let n = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "riftboard-diag-log-{label}-{}-{n}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn resolve_log_path_respects_precedence_and_off() {
        let env_default = BTreeMap::from([("HOME", "/Users/alice")]);
        assert_eq!(
            resolve_log_path(None, |k| env_default.get(k).map(|s| s.to_string())),
            Some(PathBuf::from("/Users/alice/.local/state/riftboard/tui.log"))
        );

        let env_xdg = BTreeMap::from([
            ("HOME", "/Users/alice"),
            ("XDG_STATE_HOME", "/var/state/alice"),
        ]);
        assert_eq!(
            resolve_log_path(None, |k| env_xdg.get(k).map(|s| s.to_string())),
            Some(PathBuf::from("/var/state/alice/riftboard/tui.log"))
        );

        let env_override = BTreeMap::from([
            ("HOME", "/Users/alice"),
            ("XDG_STATE_HOME", "/var/state/alice"),
            ("RIFTBOARD_TUI_LOG", "~/custom/my.log"),
        ]);
        assert_eq!(
            resolve_log_path(None, |k| env_override.get(k).map(|s| s.to_string())),
            Some(PathBuf::from("/Users/alice/custom/my.log"))
        );

        // CLI flag overrides env.
        assert_eq!(
            resolve_log_path(Some("/tmp/flag.log"), |k| {
                env_override.get(k).map(|s| s.to_string())
            }),
            Some(PathBuf::from("/tmp/flag.log"))
        );

        // `off` disables via flag or env.
        assert_eq!(
            resolve_log_path(Some("off"), |k| env_override.get(k).map(|s| s.to_string())),
            None
        );
        assert_eq!(
            resolve_log_path(Some("OFF"), |k| env_override.get(k).map(|s| s.to_string())),
            None
        );

        let env_off = BTreeMap::from([("HOME", "/Users/alice"), ("RIFTBOARD_TUI_LOG", "off")]);
        assert_eq!(
            resolve_log_path(None, |k| env_off.get(k).map(|s| s.to_string())),
            None
        );
    }

    #[test]
    fn format_log_line_produces_single_structured_line() {
        let line = format_log_line(
            "2026-12-20T18:00:00.123Z",
            LogLevel::Warn,
            "first line\nsecond line\r\nthird",
        );
        assert_eq!(
            line,
            "2026-12-20T18:00:00.123Z [WARN] first line second line third\n"
        );
    }

    #[test]
    fn diag_log_creates_missing_parent_dirs_and_formats_levels() {
        let root = temp_dir("create");
        let log_path = root.join("nested/state/riftboard/tui.log");
        let log = DiagLog::new(Some(log_path.clone()));

        log.info("startup ok");
        log.warn("watcher slow");
        log.error("write failed");
        log.panic("boom at src/main.rs:1");

        let content = fs::read_to_string(&log_path).unwrap();
        let lines: Vec<&str> = content.lines().collect();
        assert_eq!(lines.len(), 4);
        assert!(lines[0].contains("Z [INFO] startup ok"));
        assert!(lines[1].contains("Z [WARN] watcher slow"));
        assert!(lines[2].contains("Z [ERROR] write failed"));
        assert!(lines[3].contains("Z [PANIC] boom at src/main.rs:1"));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn diag_log_rotates_into_dot_one_at_1_mib_cap() {
        let root = temp_dir("rotate-1mib");
        let log_path = root.join("tui.log");
        let backup_path = rotated_path(&log_path);

        // Seed an active log just below 1 MiB so the next write tips it over MAX_LOG_BYTES.
        let seed_len = (MAX_LOG_BYTES as usize) - 10;
        let seed = "a".repeat(seed_len);
        fs::write(&log_path, &seed).unwrap();
        // Pre-existing .1 should be replaced on rotation.
        fs::write(&backup_path, "old-backup\n").unwrap();

        let log = DiagLog::new(Some(log_path.clone()));
        log.info("line after 1mib rollover");

        let rotated = fs::read_to_string(&backup_path).unwrap();
        assert_eq!(rotated.len(), seed_len);
        let active = fs::read_to_string(&log_path).unwrap();
        assert!(active.contains("[INFO] line after 1mib rollover"));
        assert!(active.len() < 128);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn diag_log_off_mode_writes_nothing_and_io_errors_do_not_panic() {
        let disabled = DiagLog::disabled();
        assert_eq!(disabled.path(), None);
        disabled.info("ignored");
        disabled.error("also ignored");

        // Pointing at an existing directory causes an I/O error on open; must not panic.
        let root = temp_dir("io-err");
        let bad_log = DiagLog::new(Some(root.clone()));
        bad_log.error("should be swallowed");

        let _ = fs::remove_dir_all(&root);
    }
}
