//! Card quick-action helpers: web card share URLs (parity with `src/projects.ts` `cardShareLink`),
//! OSC 52 terminal clipboard encoding, native browser launch, `$EDITOR` command execution, and
//! default `tui.toml` seeding.

use std::fs;
use std::io::{self, Write};
use std::path::Path;
use std::process::{Command, Stdio};

use riftboard_core::views::TuiConfig;

/// Query params preserved from the configured web app URL (parity with `SHARED_URL_PARAMS` in
/// `src/projects.ts`).
const SHARED_URL_PARAMS: &[&str] = &["discovery", "pkarr"];

/// Check whether `fp` is a valid 8-char lowercase hex board fingerprint (`isBoardFingerprint`).
pub fn is_board_fingerprint(fp: &str) -> bool {
    fp.len() == 8
        && fp
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Build the web app share link for `(board_slug, card_id)` matching `cli/riftboard.ts` `link`
/// and `src/projects.ts` `cardShareLink`.
///
/// Format: `<origin><path>?[discovery=...&pkarr=...&]b=<board>[&fp=<8hex>]&card=<id>`
/// Any fragment and any non-shared query params on `web_url` are dropped.
pub fn card_share_link(
    web_url: &str,
    board_slug: &str,
    card_id: &str,
    fingerprint: Option<&str>,
) -> Result<String, String> {
    let trimmed = web_url.trim();
    let without_frag = trimmed.split('#').next().unwrap_or(trimmed);
    let (base, orig_query) = match without_frag.split_once('?') {
        Some((b, q)) => (b, Some(q)),
        None => (without_frag, None),
    };

    // Validate scheme + host (must be http:// or https:// with a non-empty authority).
    let rest = base
        .strip_prefix("https://")
        .or_else(|| base.strip_prefix("http://"))
        .ok_or_else(|| format!("the web app URL \"{web_url}\" isn't a URL"))?;
    let (authority, has_path) = match rest.find('/') {
        Some(idx) => (&rest[..idx], true),
        None => (rest, false),
    };
    if authority.is_empty() || authority.chars().any(char::is_whitespace) {
        return Err(format!("the web app URL \"{web_url}\" isn't a URL"));
    }

    let mut out = String::from(base);
    if !has_path {
        out.push('/');
    }

    let mut params: Vec<String> = Vec::new();
    if let Some(q) = orig_query {
        for key in SHARED_URL_PARAMS {
            for pair in q.split('&') {
                if pair.is_empty() {
                    continue;
                }
                let (k, v) = match pair.split_once('=') {
                    Some((k, v)) => (k, v),
                    None => (pair, ""),
                };
                if k == *key {
                    params.push(format!("{k}={v}"));
                }
            }
        }
    }

    params.push(format!("b={}", encode_query_component(board_slug)));
    if let Some(fp) = fingerprint.filter(|fp| is_board_fingerprint(fp)) {
        params.push(format!("fp={fp}"));
    }
    params.push(format!("card={}", encode_query_component(card_id)));

    out.push('?');
    out.push_str(&params.join("&"));
    Ok(out)
}

/// Percent-encode a single query parameter value (application/x-www-form-urlencoded compatible
/// with JS `URLSearchParams`).
fn encode_query_component(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char);
            }
            b' ' => out.push('+'),
            other => {
                use std::fmt::Write as _;
                let _ = write!(out, "%{other:02X}");
            }
        }
    }
    out
}

/// Standard RFC 4648 base64 encoder (zero extra crate dependencies).
pub fn base64_encode(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let triple = (b0 << 16) | (b1 << 8) | b2;

        out.push(TABLE[((triple >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3F) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((triple >> 6) & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(triple & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

/// Format an OSC 52 clipboard-copy escape sequence (`\x1b]52;c;<base64>\x07`).
pub fn osc52_copy_sequence(text: &str) -> String {
    let encoded = base64_encode(text.as_bytes());
    format!("\x1b]52;c;{encoded}\x07")
}

/// Write an OSC 52 clipboard-copy sequence to `writer` and flush it.
pub fn write_osc52<W: Write>(writer: &mut W, text: &str) -> io::Result<()> {
    writer.write_all(osc52_copy_sequence(text).as_bytes())?;
    writer.flush()
}

/// Open `url` in the system browser (`open` on macOS, `xdg-open` on Linux) with stdio redirected
/// to null so the child process never corrupts the TUI.
pub fn open_url_in_browser(url: &str) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    let program = "open";
    #[cfg(not(target_os = "macos"))]
    let program = "xdg-open";

    Command::new(program)
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("failed to launch {program}: {e}"))
}

/// Resolve the editor command from `$VISUAL`, `$EDITOR`, or `"vi"` fallback.
pub fn resolve_editor_command(visual: Option<&str>, editor: Option<&str>) -> String {
    visual
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| editor.map(str::trim).filter(|s| !s.is_empty()))
        .unwrap_or("vi")
        .to_string()
}

/// Resolve the editor command from the live process environment.
pub fn resolve_editor_command_env() -> String {
    resolve_editor_command(
        std::env::var("VISUAL").ok().as_deref(),
        std::env::var("EDITOR").ok().as_deref(),
    )
}

/// Run `editor_cmd` on `path`, passing `path` as positional shell argument `"$1"` so filenames
/// with spaces or special characters are safe from shell injection while multi-word `$EDITOR`
/// commands (e.g. `nvim -u ...`, `code --wait`) work naturally.
pub fn run_editor_command(editor_cmd: &str, path: &Path) -> Result<(), String> {
    let cmd = editor_cmd.trim();
    if cmd.is_empty() {
        return Err("editor command is empty".to_string());
    }
    let status = Command::new("sh")
        .arg("-c")
        .arg(format!("{cmd} \"$1\""))
        .arg("riftboard-editor")
        .arg(path)
        .status()
        .map_err(|e| format!("failed to launch editor ({cmd}): {e}"))?;
    if !status.success() {
        return Err(format!("editor exited with {status}"));
    }
    Ok(())
}

/// Serialize a clean, commented default `tui.toml` from [`TuiConfig::default`].
pub fn default_tui_config_toml() -> String {
    let body = toml::to_string_pretty(&TuiConfig::default())
        .expect("default TuiConfig serializes to TOML");
    format!(
        "# riftboard-tui saved views & preferences\n\
         # Edit [[view]] entries to customize tabs, filters, sorting, and grouping.\n\
         # Changes reload automatically on save.\n\n\
         {body}"
    )
}

/// Ensure `path` exists, seeding it with [`default_tui_config_toml`] atomically if missing.
/// Returns `Ok(true)` if a new file was seeded, `Ok(false)` if it already existed.
pub fn ensure_tui_config_exists(path: &Path) -> Result<bool, String> {
    if path.exists() {
        return Ok(false);
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("failed to create {}: {e}", parent.display()))?;
    }
    let content = default_tui_config_toml();
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("tui.toml");
    let tmp = parent.join(format!(".{file_name}.tmp.{}", std::process::id()));
    fs::write(&tmp, &content).map_err(|e| format!("failed to write {}: {e}", tmp.display()))?;
    fs::rename(&tmp, path).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        format!("failed to create {}: {e}", path.display())
    })?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn card_share_link_matches_cli_and_projects_ts() {
        assert_eq!(
            card_share_link(
                "https://riftboard.example.ts.net",
                "riftpipe",
                "tk_1b2c3d4e",
                None
            )
            .unwrap(),
            "https://riftboard.example.ts.net/?b=riftpipe&card=tk_1b2c3d4e"
        );
        assert_eq!(
            card_share_link(
                "https://riftboard.example.ts.net",
                "riftpipe",
                "tk_1b2c3d4e",
                Some("e7c05b0d")
            )
            .unwrap(),
            "https://riftboard.example.ts.net/?b=riftpipe&fp=e7c05b0d&card=tk_1b2c3d4e"
        );
        // Drops fragment and non-shared params, keeps discovery & pkarr.
        assert_eq!(
            card_share_link(
                "http://127.0.0.1:8150/?discovery=dht&pkarr=http%3A%2F%2F127.0.0.1%3A9%2F&b=old&card=tk_0#secret",
                "alpha",
                "tk_1b2c3d4e",
                Some("NOTHEX12")
            )
            .unwrap(),
            "http://127.0.0.1:8150/?discovery=dht&pkarr=http%3A%2F%2F127.0.0.1%3A9%2F&b=alpha&card=tk_1b2c3d4e"
        );
        assert_eq!(
            card_share_link(
                "https://x.example/app/?b=old#frag",
                "new",
                "tk_00000003",
                None
            )
            .unwrap(),
            "https://x.example/app/?b=new&card=tk_00000003"
        );
        assert!(card_share_link("not-a-url", "riftpipe", "tk_1", None).is_err());
    }

    #[test]
    fn base64_and_osc52_encoding_are_rfc4648() {
        assert_eq!(base64_encode(b""), "");
        assert_eq!(base64_encode(b"f"), "Zg==");
        assert_eq!(base64_encode(b"fo"), "Zm8=");
        assert_eq!(base64_encode(b"foo"), "Zm9v");
        assert_eq!(base64_encode(b"foobar"), "Zm9vYmFy");
        let seq = osc52_copy_sequence("https://earv1.github.io/riftboard/?b=riftpipe&card=tk_1");
        assert!(seq.starts_with("\x1b]52;c;"));
        assert!(seq.ends_with('\x07'));
        let mut buf = Vec::new();
        write_osc52(&mut buf, "hi").unwrap();
        assert_eq!(String::from_utf8(buf).unwrap(), "\x1b]52;c;aGk=\x07");
    }

    #[test]
    fn resolve_editor_precedence_visual_then_editor_then_vi() {
        assert_eq!(
            resolve_editor_command(Some("nvim -u NONE"), Some("nano")),
            "nvim -u NONE"
        );
        assert_eq!(resolve_editor_command(Some("  "), Some("nano")), "nano");
        assert_eq!(resolve_editor_command(None, Some("code --wait")), "code --wait");
        assert_eq!(resolve_editor_command(None, None), "vi");
    }

    #[test]
    fn default_tui_config_toml_roundtrips_to_default() {
        let raw = default_tui_config_toml();
        assert!(raw.starts_with("# riftboard-tui"));
        let parsed = TuiConfig::from_toml_str(&raw).expect("seeded tui.toml must parse");
        assert_eq!(parsed, TuiConfig::default());
    }
}
