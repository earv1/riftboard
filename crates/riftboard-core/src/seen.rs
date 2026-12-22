//! Unread / "changed since seen" tracking (parity with `src/seen.ts` and `docs/tui-design.md` §2).
//!
//! Pure, sans-I/O, wasm32-safe. All timestamps are passed explicitly (`now_iso`).
//! Persisted locally as `~/.config/riftboard/seen.json` (never synced), keyed by board topic
//! fingerprint (`riftpipe_core::sync::board_meta::topic_fingerprint`).

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

/// Per-board seen watermarks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SeenState {
    /// Timestamp when this device first opened the board (cards untouched since then are seen).
    pub since: String,
    /// Per-card last-seen timestamps (`card_id -> ISO-8601 timestamp`).
    #[serde(default)]
    pub cards: BTreeMap<String, String>,
}

impl SeenState {
    /// Create a fresh `SeenState` starting at `now_iso`.
    pub fn new(now_iso: impl Into<String>) -> Self {
        Self {
            since: now_iso.into(),
            cards: BTreeMap::new(),
        }
    }
}

/// Top-level `seen.json` document: map from board topic fingerprint to [`SeenState`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SeenStore {
    pub boards: BTreeMap<String, SeenState>,
}

impl SeenStore {
    /// Parse a `seen.json` string leniently.
    ///
    /// Invalid JSON or non-object top-level values return an empty store; invalid per-board
    /// entries or non-string card timestamps are dropped rather than failing the whole load.
    pub fn from_json_str(raw: &str) -> Self {
        let Ok(serde_json::Value::Object(map)) = serde_json::from_str::<serde_json::Value>(raw)
        else {
            return Self::default();
        };
        let mut boards = BTreeMap::new();
        for (fp, val) in map {
            if let Some(state) = parse_seen_value(&val) {
                boards.insert(fp, state);
            }
        }
        Self { boards }
    }

    /// Serialize to pretty JSON for `seen.json`.
    pub fn to_json_string(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string_pretty(self)
    }

    /// Return the board's `SeenState`, initializing it with `now_iso` if absent.
    pub fn get_or_init(&mut self, fingerprint: &str, now_iso: &str) -> &SeenState {
        self.boards
            .entry(fingerprint.to_string())
            .or_insert_with(|| SeenState::new(now_iso))
    }

    /// Mark `card_id` seen on board `fingerprint`, initializing the board if absent.
    pub fn mark_seen(
        &mut self,
        fingerprint: &str,
        card_id: &str,
        now_iso: &str,
        last_change: Option<&str>,
        keep_ids: Option<&BTreeSet<String>>,
    ) {
        let current = self
            .boards
            .get(fingerprint)
            .cloned()
            .unwrap_or_else(|| SeenState::new(now_iso));
        let next = mark_seen(&current, card_id, now_iso, last_change, keep_ids);
        self.boards.insert(fingerprint.to_string(), next);
    }
}

/// Parse a single board's `SeenState` JSON string leniently (parity with `parseSeen` in `src/seen.ts`).
///
/// Returns `None` if `raw` is not valid JSON, missing a valid ISO-8601 `since`, or not an object.
/// Non-string entries in `cards` are dropped.
pub fn parse_seen(raw: &str) -> Option<SeenState> {
    let val: serde_json::Value = serde_json::from_str(raw).ok()?;
    parse_seen_value(&val)
}

fn parse_seen_value(val: &serde_json::Value) -> Option<SeenState> {
    let obj = val.as_object()?;
    let since = obj.get("since")?.as_str()?;
    parse_iso_ms(since)?;
    let mut cards = BTreeMap::new();
    if let Some(cards_obj) = obj.get("cards").and_then(|v| v.as_object()) {
        for (k, v) in cards_obj {
            if let Some(s) = v.as_str() {
                cards.insert(k.clone(), s.to_string());
            }
        }
    }
    Some(SeenState {
        since: since.to_string(),
        cards,
    })
}

/// Whether `card_id` has an unread change relative to `state`.
///
/// Returns `false` when `last_change` is absent or not a valid ISO-8601 timestamp.
pub fn is_changed(state: &SeenState, card_id: &str, last_change: Option<&str>) -> bool {
    let Some(last_ts) = last_change else {
        return false;
    };
    let Some(last_ms) = parse_iso_ms(last_ts) else {
        return false;
    };
    let watermark_ms = state
        .cards
        .get(card_id)
        .and_then(|s| parse_iso_ms(s))
        .or_else(|| parse_iso_ms(&state.since));
    match watermark_ms {
        Some(wm) => last_ms > wm,
        None => false,
    }
}

/// Return a new [`SeenState`] with `card_id` marked seen at `max(now_iso, last_change)`.
///
/// If `keep_ids` is `Some`, card entries not in `keep_ids` are pruned (except `card_id` itself).
pub fn mark_seen(
    state: &SeenState,
    card_id: &str,
    now_iso: &str,
    last_change: Option<&str>,
    keep_ids: Option<&BTreeSet<String>>,
) -> SeenState {
    let ts = match (last_change, parse_iso_ms(now_iso)) {
        (Some(last), Some(now_ms)) => match parse_iso_ms(last) {
            Some(last_ms) if last_ms > now_ms => last.to_string(),
            _ => now_iso.to_string(),
        },
        _ => now_iso.to_string(),
    };
    let mut cards = BTreeMap::new();
    for (id, seen_ts) in &state.cards {
        if keep_ids.is_none_or(|keep| keep.contains(id)) {
            cards.insert(id.clone(), seen_ts.clone());
        }
    }
    cards.insert(card_id.to_string(), ts);
    SeenState {
        since: state.since.clone(),
        cards,
    }
}

/// Minimal event shape needed by [`last_change_by_others`].
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct CardEvent {
    pub ts: String,
    pub device: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub batch: Option<String>,
}

const AUTO_CAPTURE_KINDS: &[&str] = &[
    "record.create",
    "record.update",
    "record.delete",
    "file.create",
    "file.update",
    "file.delete",
];

/// Extract the card ID from a `tickets/<id>/<rest>` or `archive/<id>/<rest>` path.
pub fn card_id_from_path(path: &str) -> Option<&str> {
    let rest = path
        .strip_prefix("tickets/")
        .or_else(|| path.strip_prefix("archive/"))?;
    let (id, tail) = rest.split_once('/')?;
    if id.is_empty() || tail.is_empty() {
        return None;
    }
    Some(id)
}

/// Compute the newest event timestamp per card from devices other than `my_device`.
///
/// Supports both legacy card events (`id` set) and auto-captured events (`record.*`/`file.*`
/// with `path` under `tickets/<id>/*` or `archive/<id>/*`).
///
/// Skips events authored by `my_device`, `mesh.*` events, non-card events, bulk column-rename
/// batches (`board.md` `file.update` paired with `tickets/*/row.toml` `record.update` in the same
/// `(device, batch)`), and events with unparseable timestamps. When two events have the exact same
/// millisecond timestamp, the first one seen is kept.
pub fn last_change_by_others<'a, I>(events: I, my_device: &str) -> BTreeMap<String, String>
where
    I: IntoIterator<Item = &'a CardEvent>,
{
    last_change_by_card_filtered(events, Some(my_device))
}

/// Compute the newest event timestamp per card across all devices (including this device).
///
/// Supports both legacy card events (`id` set) and auto-captured events (`record.*`/`file.*`
/// with `path` under `tickets/<id>/*` or `archive/<id>/*`), skipping `mesh.*` events, non-card
/// events, and bulk column-rename batches.
pub fn last_change_by_card<'a, I>(events: I) -> BTreeMap<String, String>
where
    I: IntoIterator<Item = &'a CardEvent>,
{
    last_change_by_card_filtered(events, None)
}

fn last_change_by_card_filtered<'a, I>(
    events: I,
    skip_device: Option<&str>,
) -> BTreeMap<String, String>
where
    I: IntoIterator<Item = &'a CardEvent>,
{
    let items: Vec<&'a CardEvent> = events.into_iter().collect();

    // Identify bulk column-rename batches: any `(device, batch)` containing a `file.update` on `board.md`.
    let mut board_md_batches: BTreeSet<(&str, &str)> = BTreeSet::new();
    for ev in &items {
        if ev.kind == "file.update" && ev.path.as_deref() == Some("board.md") {
            if let Some(batch) = ev.batch.as_deref().filter(|b| !b.is_empty()) {
                board_md_batches.insert((ev.device.as_str(), batch));
            }
        }
    }

    let mut best: BTreeMap<String, (i64, String)> = BTreeMap::new();
    for ev in items {
        if skip_device.is_some_and(|d| ev.device == d) {
            continue;
        }
        if ev.kind.starts_with("mesh.") {
            continue;
        }
        let id = if let Some(id) = ev.id.as_deref().filter(|s| !s.is_empty()) {
            id
        } else if AUTO_CAPTURE_KINDS.contains(&ev.kind.as_str()) {
            let Some(path) = ev.path.as_deref() else {
                continue;
            };
            let Some(card_id) = card_id_from_path(path) else {
                continue;
            };
            if ev.kind == "record.update"
                && path.starts_with("tickets/")
                && path.ends_with("/row.toml")
            {
                if let Some(batch) = ev.batch.as_deref().filter(|b| !b.is_empty()) {
                    if board_md_batches.contains(&(ev.device.as_str(), batch)) {
                        continue;
                    }
                }
            }
            card_id
        } else {
            continue;
        };
        let Some(ms) = parse_iso_ms(&ev.ts) else {
            continue;
        };
        match best.get(id) {
            Some((prev_ms, _)) if ms <= *prev_ms => {}
            _ => {
                best.insert(id.to_string(), (ms, ev.ts.clone()));
            }
        }
    }
    best.into_iter().map(|(k, (_, ts))| (k, ts)).collect()
}

/// Parse an ISO-8601 / RFC-3339 timestamp string into UTC milliseconds since Unix epoch.
///
/// Supports `YYYY-MM-DDTHH:MM:SS`, optional fractional seconds (`.s` .. `.sssssssss`, truncated to
/// ms), and `Z`/`z` or `±HH:MM` timezone offset. Pure, zero external dependencies, wasm32-safe.
pub fn parse_iso_ms(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    // Minimum: "YYYY-MM-DDTHH:MM:SSZ" (20 bytes)
    if b.len() < 20 {
        return None;
    }
    let year = parse_u32(&b[0..4])? as i64;
    if b[4] != b'-' {
        return None;
    }
    let month = parse_u32(&b[5..7])?;
    if b[7] != b'-' {
        return None;
    }
    let day = parse_u32(&b[8..10])?;
    if b[10] != b'T' && b[10] != b't' && b[10] != b' ' {
        return None;
    }
    let hour = parse_u32(&b[11..13])?;
    if b[13] != b':' {
        return None;
    }
    let minute = parse_u32(&b[14..16])?;
    if b[16] != b':' {
        return None;
    }
    let second = parse_u32(&b[17..19])?;

    if !(1..=12).contains(&month)
        || day < 1
        || day > days_in_month(year, month)
        || hour > 23
        || minute > 59
        || second > 60
    {
        return None;
    }

    let mut idx = 19;
    let mut millis: i64 = 0;
    if idx < b.len() && b[idx] == b'.' {
        idx += 1;
        let frac_start = idx;
        while idx < b.len() && b[idx].is_ascii_digit() {
            idx += 1;
        }
        let frac_len = idx - frac_start;
        if frac_len == 0 {
            return None;
        }
        let mut scale = 100i64;
        for &ch in &b[frac_start..idx.min(frac_start + 3)] {
            millis += ((ch - b'0') as i64) * scale;
            scale /= 10;
        }
    }

    let tz_offset_secs: i64 = if idx < b.len() && (b[idx] == b'Z' || b[idx] == b'z') {
        idx += 1;
        0
    } else if idx + 6 <= b.len() && (b[idx] == b'+' || b[idx] == b'-') {
        let sign = if b[idx] == b'+' { 1i64 } else { -1i64 };
        let tz_h = parse_u32(&b[idx + 1..idx + 3])? as i64;
        if b[idx + 3] != b':' {
            return None;
        }
        let tz_m = parse_u32(&b[idx + 4..idx + 6])? as i64;
        if tz_h > 23 || tz_m > 59 {
            return None;
        }
        idx += 6;
        sign * (tz_h * 3600 + tz_m * 60)
    } else {
        return None;
    };

    if idx != b.len() {
        return None;
    }

    let days = days_from_civil(year, month as i64, day as i64);
    let secs = days * 86_400
        + (hour as i64) * 3_600
        + (minute as i64) * 60
        + (second as i64)
        - tz_offset_secs;
    Some(secs * 1000 + millis)
}

fn parse_u32(bytes: &[u8]) -> Option<u32> {
    let mut val = 0u32;
    for &c in bytes {
        if !c.is_ascii_digit() {
            return None;
        }
        val = val * 10 + (c - b'0') as u32;
    }
    Some(val)
}

fn is_leap_year(y: i64) -> bool {
    (y % 4 == 0 && y % 100 != 0) || (y % 400 == 0)
}

fn days_in_month(y: i64, m: u32) -> u32 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if is_leap_year(y) {
                29
            } else {
                28
            }
        }
        _ => 0,
    }
}

/// Howard Hinnant's civil-from-epoch algorithm (days since 1970-01-01).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_iso_ms_handles_z_millis_and_offsets() {
        assert_eq!(parse_iso_ms("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_iso_ms("1970-01-01T00:00:00.000Z"), Some(0));
        assert_eq!(parse_iso_ms("1970-01-01T00:00:01.25Z"), Some(1250));
        assert_eq!(
            parse_iso_ms("2026-12-01T10:00:00+02:00"),
            parse_iso_ms("2026-12-01T08:00:00.000Z")
        );
        assert_eq!(parse_iso_ms("nope"), None);
        assert_eq!(parse_iso_ms("2026-02-29T00:00:00Z"), None);
        assert!(parse_iso_ms("2024-02-29T00:00:00Z").is_some());
    }

    #[test]
    fn parse_seen_drops_invalid_and_non_string_cards() {
        assert_eq!(parse_seen("x"), None);
        assert_eq!(parse_seen("{}"), None);
        assert_eq!(parse_seen(r#"{"since":"nope","cards":{}}"#), None);
        let parsed = parse_seen(
            r#"{"since":"2026-12-01T00:00:00.000Z","cards":{"a":"2026-12-02T00:00:00.000Z","b":5}}"#,
        )
        .unwrap();
        assert_eq!(parsed.since, "2026-12-01T00:00:00.000Z");
        assert_eq!(parsed.cards.len(), 1);
        assert_eq!(
            parsed.cards.get("a").map(String::as_str),
            Some("2026-12-02T00:00:00.000Z")
        );
    }

    #[test]
    fn is_changed_compares_against_card_or_since() {
        let mut cards = BTreeMap::new();
        cards.insert("a".into(), "2026-12-01T12:00:00.000Z".into());
        let s = SeenState {
            since: "2026-12-01T10:00:00.000Z".into(),
            cards,
        };
        assert!(!is_changed(&s, "b", Some("2026-12-01T09:00:00.000Z")));
        assert!(is_changed(&s, "b", Some("2026-12-01T11:00:00.000Z")));
        assert!(!is_changed(&s, "a", Some("2026-12-01T11:00:00.000Z")));
        assert!(is_changed(&s, "a", Some("2026-12-01T13:00:00.000Z")));
        assert!(!is_changed(&s, "a", None));
        assert!(!is_changed(&s, "a", Some("junk")));
    }

    #[test]
    fn mark_seen_picks_later_and_prunes_unkept() {
        let s = SeenState {
            since: "2026-12-01T09:00:00.000Z".into(),
            cards: BTreeMap::from([
                ("a".into(), "2026-12-01T08:00:00.000Z".into()),
                ("gone".into(), "2026-12-01T08:00:00.000Z".into()),
            ]),
        };
        let keep = BTreeSet::from(["a".to_string()]);
        let earlier = mark_seen(
            &s,
            "b",
            "2026-12-01T12:00:00.000Z",
            Some("2026-12-01T11:00:00.000Z"),
            Some(&keep),
        );
        assert_eq!(
            earlier.cards,
            BTreeMap::from([
                ("a".into(), "2026-12-01T08:00:00.000Z".into()),
                ("b".into(), "2026-12-01T12:00:00.000Z".into()),
            ])
        );

        let later = mark_seen(
            &s,
            "b",
            "2026-12-01T12:00:00.000Z",
            Some("2026-12-01T13:00:00.000Z"),
            Some(&keep),
        );
        assert_eq!(
            later.cards.get("b").map(String::as_str),
            Some("2026-12-01T13:00:00.000Z")
        );
    }

    #[test]
    fn last_change_by_others_skips_self_and_non_card_events() {
        let evs = vec![
            CardEvent {
                ts: "2026-12-01T10:00:00.000Z".into(),
                device: "me".into(),
                kind: "card.edit".into(),
                id: Some("a".into()),
                path: None,
                batch: None,
            },
            CardEvent {
                ts: "2026-12-01T09:00:00.000Z".into(),
                device: "peer".into(),
                kind: "card.create".into(),
                id: Some("a".into()),
                path: None,
                batch: None,
            },
            CardEvent {
                ts: "2026-12-01T09:00:00Z".into(),
                device: "peer".into(),
                kind: "card.edit".into(),
                id: Some("a".into()),
                path: None,
                batch: None,
            },
            CardEvent {
                ts: "2026-12-01T11:00:00.000Z".into(),
                device: "peer".into(),
                kind: "comment.add".into(),
                id: Some("b".into()),
                path: None,
                batch: None,
            },
            CardEvent {
                ts: "2026-12-01T12:00:00.000Z".into(),
                device: "peer".into(),
                kind: "board.rename".into(),
                id: None,
                path: None,
                batch: None,
            },
            CardEvent {
                ts: "junk".into(),
                device: "peer".into(),
                kind: "card.edit".into(),
                id: Some("c".into()),
                path: None,
                batch: None,
            },
        ];
        assert_eq!(
            last_change_by_others(&evs, "me"),
            BTreeMap::from([
                ("a".into(), "2026-12-01T09:00:00.000Z".into()),
                ("b".into(), "2026-12-01T11:00:00.000Z".into()),
            ])
        );
    }

    #[test]
    fn card_id_from_path_extracts_tickets_and_archive_only() {
        assert_eq!(card_id_from_path("tickets/tk_1/row.toml"), Some("tk_1"));
        assert_eq!(card_id_from_path("tickets/tk_1/comments/c1.md"), Some("tk_1"));
        assert_eq!(card_id_from_path("archive/tk_2/card.md"), Some("tk_2"));
        assert_eq!(card_id_from_path("board.md"), None);
        assert_eq!(card_id_from_path("tickets//row.toml"), None);
        assert_eq!(card_id_from_path("tickets/tk_1/"), None);
        assert_eq!(card_id_from_path("tickets/tk_1"), None);
    }

    #[test]
    fn last_change_by_others_handles_auto_capture_mixed_mesh_and_column_rename() {
        let evs = vec![
            // Legacy event on card a
            CardEvent {
                ts: "2026-12-01T09:00:00.000Z".into(),
                device: "peer".into(),
                kind: "card.create".into(),
                id: Some("a".into()),
                path: None,
                batch: None,
            },
            // Newer auto-captured event on card a
            CardEvent {
                ts: "2026-12-01T10:00:00.000Z".into(),
                device: "peer".into(),
                kind: "record.update".into(),
                id: None,
                path: Some("tickets/a/row.toml".into()),
                batch: None,
            },
            // Auto-captured archive event on card b
            CardEvent {
                ts: "2026-12-01T11:00:00.000Z".into(),
                device: "peer".into(),
                kind: "file.create".into(),
                id: None,
                path: Some("archive/b/card.md".into()),
                batch: Some("b_arch".into()),
            },
            // Self auto-captured event on card c (must be skipped)
            CardEvent {
                ts: "2026-12-01T12:00:00.000Z".into(),
                device: "me".into(),
                kind: "file.update".into(),
                id: None,
                path: Some("tickets/c/card.md".into()),
                batch: None,
            },
            // mesh.merge pointing at tickets/d/row.toml (must be skipped)
            CardEvent {
                ts: "2026-12-01T12:30:00.000Z".into(),
                device: "peer".into(),
                kind: "mesh.merge".into(),
                id: None,
                path: Some("tickets/d/row.toml".into()),
                batch: None,
            },
            // Bulk column rename batch: board.md + tickets/e/row.toml (must be skipped)
            CardEvent {
                ts: "2026-12-01T13:00:00.000Z".into(),
                device: "peer".into(),
                kind: "file.update".into(),
                id: None,
                path: Some("board.md".into()),
                batch: Some("b_col".into()),
            },
            CardEvent {
                ts: "2026-12-01T13:00:00.000Z".into(),
                device: "peer".into(),
                kind: "record.update".into(),
                id: None,
                path: Some("tickets/e/row.toml".into()),
                batch: Some("b_col".into()),
            },
            // Different batch on card e (must NOT be skipped)
            CardEvent {
                ts: "2026-12-01T14:00:00.000Z".into(),
                device: "peer".into(),
                kind: "record.update".into(),
                id: None,
                path: Some("tickets/f/row.toml".into()),
                batch: Some("b_other".into()),
            },
        ];
        assert_eq!(
            last_change_by_others(&evs, "me"),
            BTreeMap::from([
                ("a".into(), "2026-12-01T10:00:00.000Z".into()),
                ("b".into(), "2026-12-01T11:00:00.000Z".into()),
                ("f".into(), "2026-12-01T14:00:00.000Z".into()),
            ])
        );
        assert_eq!(
            last_change_by_card(&evs),
            BTreeMap::from([
                ("a".into(), "2026-12-01T10:00:00.000Z".into()),
                ("b".into(), "2026-12-01T11:00:00.000Z".into()),
                ("c".into(), "2026-12-01T12:00:00.000Z".into()),
                ("f".into(), "2026-12-01T14:00:00.000Z".into()),
            ])
        );
    }

    #[test]
    fn seen_store_roundtrip_keyed_by_fingerprint() {
        let mut store = SeenStore::default();
        store.mark_seen(
            "fp_abc123",
            "tk_01",
            "2026-12-20T10:00:00.000Z",
            None,
            None,
        );
        let json = store.to_json_string().unwrap();
        let parsed = SeenStore::from_json_str(&json);
        assert_eq!(parsed, store);
        assert_eq!(SeenStore::from_json_str("not json"), SeenStore::default());
    }
}
