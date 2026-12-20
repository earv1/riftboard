//! GitHub-style task-list subtasks (`- [ ] item` / `- [x] item`) in a card's markdown description
//! (parity with `src/cardDetail/subtasks.ts`).
//!
//! Pure, sans-I/O, wasm32-safe. Preserves original line endings (`\r\n`, `\r`, `\n`), ignores
//! fenced and indented code blocks, and supports blockquotes, bullets (`-`, `*`, `+`), ordered
//! lists (`1.`, `1)`), and nested items.

use serde::{Deserialize, Serialize};

/// One task item: its 0-based line in the description, its state, and its first line of text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Subtask {
    pub line: usize,
    pub done: bool,
    pub text: String,
}

/// Progress summary for a card's subtasks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct SubtaskProgress {
    pub done: usize,
    pub total: usize,
}

/// Text split into lines plus the exact line-break sequence after each line (`\r\n`, `\r`, or `\n`),
/// so edits preserve the original separators.
struct Lines {
    lines: Vec<String>,
    breaks: Vec<String>,
}

impl Lines {
    fn parse(text: &str) -> Self {
        let mut lines = Vec::new();
        let mut breaks = Vec::new();
        let bytes = text.as_bytes();
        let mut start = 0;
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == b'\r' {
                lines.push(text[start..i].to_string());
                if i + 1 < bytes.len() && bytes[i + 1] == b'\n' {
                    breaks.push("\r\n".to_string());
                    i += 2;
                } else {
                    breaks.push("\r".to_string());
                    i += 1;
                }
                start = i;
            } else if bytes[i] == b'\n' {
                lines.push(text[start..i].to_string());
                breaks.push("\n".to_string());
                i += 1;
                start = i;
            } else {
                i += 1;
            }
        }
        lines.push(text[start..].to_string());
        Self { lines, breaks }
    }

    fn eol(&self) -> &str {
        self.breaks.first().map(String::as_str).unwrap_or("\n")
    }

    fn insert(&mut self, at: usize, added: &[String]) {
        let eol = self.eol().to_string();
        for (offset, line) in added.iter().enumerate() {
            let pos = at + offset;
            self.lines.insert(pos, line.clone());
            let brk_pos = pos.min(self.breaks.len());
            self.breaks.insert(brk_pos, eol.clone());
        }
    }

    fn join(&self) -> String {
        let mut out = String::new();
        for (i, line) in self.lines.iter().enumerate() {
            out.push_str(line);
            if let Some(brk) = self.breaks.get(i) {
                out.push_str(brk);
            }
        }
        out
    }
}

/// Parsed parts of a task line: `lead` (everything before `[`), box char (`' '`/`'x'`/`'X'`),
/// and trimmed text after the box.
struct TaskMatch<'a> {
    lead: &'a str,
    done: bool,
    text: &'a str,
    indent: usize,
}

/// Strip leading blockquote markers `(?:[ \t]*>)*` and return `(rest, byte_offset, depth)`.
fn strip_blockquotes(line: &str) -> (&str, usize, usize) {
    let mut rest = line;
    let mut offset = 0;
    let mut depth = 0;
    loop {
        let trimmed = rest.trim_start_matches([' ', '\t']);
        if let Some(after_gt) = trimmed.strip_prefix('>') {
            let consumed = rest.len() - after_gt.len();
            offset += consumed;
            rest = after_gt;
            depth += 1;
        } else {
            break;
        }
    }
    (rest, offset, depth)
}

/// Count leading spaces/tabs (tab = 4 columns for CommonMark indented-code checks).
fn leading_columns(s: &str) -> usize {
    let mut cols = 0;
    for b in s.bytes() {
        match b {
            b' ' => cols += 1,
            b'\t' => cols += 4 - (cols % 4),
            _ => break,
        }
    }
    cols
}

/// Match `^((?:[ \t]*>)*[ \t]*(?:[-*+]|\d{1,9}[.)])[ \t]+)\[([ xX])\][ \t]+(\S.*)$`.
fn parse_task_line(line: &str) -> Option<TaskMatch<'_>> {
    let (after_bq, bq_off, _bq_depth) = strip_blockquotes(line);
    let indent_bytes = after_bq.len() - after_bq.trim_start_matches([' ', '\t']).len();
    let after_indent = &after_bq[indent_bytes..];

    // Match bullet (-, *, +) or ordered (1-9 digits followed by '.' or ')')
    let first = *after_indent.as_bytes().first()?;
    let marker_len = if matches!(first, b'-' | b'*' | b'+') {
        1
    } else if first.is_ascii_digit() {
        let digits = after_indent
            .bytes()
            .take_while(|b| b.is_ascii_digit())
            .count();
        if (1..=9).contains(&digits)
            && matches!(after_indent.as_bytes().get(digits), Some(b'.' | b')'))
        {
            digits + 1
        } else {
            return None;
        }
    } else {
        return None;
    };

    let after_marker = &after_indent[marker_len..];
    let ws_after_marker = after_marker.len() - after_marker.trim_start_matches([' ', '\t']).len();
    if ws_after_marker == 0 {
        return None;
    }

    let box_start = bq_off + indent_bytes + marker_len + ws_after_marker;
    let at_box = &line[box_start..];
    let bytes = at_box.as_bytes();
    if bytes.len() < 4 || bytes[0] != b'[' || bytes[2] != b']' {
        return None;
    }
    let done = match bytes[1] {
        b' ' => false,
        b'x' | b'X' => true,
        _ => return None,
    };
    if !matches!(bytes[3], b' ' | b'\t') {
        return None;
    }
    let text = at_box[3..].trim();
    if text.is_empty() {
        return None;
    }

    let lead = &line[..box_start];
    let indent = lead.len() - lead.trim_start().len();
    Some(TaskMatch {
        lead,
        done,
        text,
        indent,
    })
}

/// Detect an opening or closing fenced code block delimiter (3+ `` ` `` or `~`, up to 3 leading spaces).
fn detect_fence(line: &str) -> Option<(u8, usize, bool)> {
    let (after_bq, _, _) = strip_blockquotes(line);
    if leading_columns(after_bq) >= 4 {
        return None;
    }
    let trimmed = after_bq.trim_start_matches(' ');
    let first = *trimmed.as_bytes().first()?;
    if first != b'`' && first != b'~' {
        return None;
    }
    let count = trimmed.bytes().take_while(|&b| b == first).count();
    if count < 3 {
        return None;
    }
    let rest = &trimmed[count..];
    // Backtick info strings cannot contain backticks in CommonMark.
    if first == b'`' && rest.contains('`') {
        return None;
    }
    let is_closing_only = rest.trim().is_empty();
    Some((first, count, is_closing_only))
}

/// Detect an ATX heading (`#{1,6}[ \t]+...`), returning `(level, trimmed_title)`.
fn parse_atx_heading(line: &str) -> Option<(usize, String)> {
    if leading_columns(line) >= 4 {
        return None;
    }
    let trimmed = line.trim_start_matches(' ');
    let level = trimmed.bytes().take_while(|&b| b == b'#').count();
    if !(1..=6).contains(&level) {
        return None;
    }
    let after = &trimmed[level..];
    if !after.is_empty() && !after.starts_with([' ', '\t']) {
        return None;
    }
    let mut content = after.trim();
    // Strip optional closing sequence of `#` preceded by whitespace.
    let stripped = content.trim_end_matches('#');
    if stripped.len() < content.len() && (stripped.is_empty() || stripped.ends_with([' ', '\t'])) {
        content = stripped.trim_end();
    }
    Some((level, content.to_string()))
}

struct ScannedTask {
    subtask: Subtask,
    /// Exclusive end line of this list item's block (including continuation lines / nested items).
    block_end: usize,
    lead: String,
    indent: usize,
}

/// Scan lines respecting fenced code blocks, indented code blocks, and list continuation blocks.
fn scan_tasks(lines: &[String]) -> Vec<ScannedTask> {
    let mut out: Vec<ScannedTask> = Vec::new();
    let mut fence: Option<(u8, usize)> = None;
    // Track whether the previous non-blank line was part of a list (so indented nested items aren't
    // misclassified as indented code blocks, while a 4-space-indented line after a blank line with
    // no parent list IS an indented code block).
    let mut in_list_indent: Option<usize> = None;
    let mut prev_blank = true;

    for (idx, line) in lines.iter().enumerate() {
        if let Some((fchar, flen)) = fence {
            if let Some((c, len, closing_only)) = detect_fence(line) {
                if c == fchar && len >= flen && closing_only {
                    fence = None;
                }
            }
            prev_blank = false;
            continue;
        }

        if line.trim().is_empty() {
            prev_blank = true;
            continue;
        }

        let (after_bq, _, bq_depth) = strip_blockquotes(line);
        let cols = leading_columns(after_bq);

        // Indented code block: >= 4 cols indentation when not continuing an active list item.
        let is_indented_code = cols >= 4
            && bq_depth == 0
            && match in_list_indent {
                Some(parent_cols) => prev_blank && cols >= parent_cols + 4,
                None => prev_blank || cols >= 4,
            };
        if is_indented_code {
            prev_blank = false;
            continue;
        }

        if let Some((fchar, flen, _)) = detect_fence(line) {
            fence = Some((fchar, flen));
            in_list_indent = None;
            prev_blank = false;
            continue;
        }

        if let Some(m) = parse_task_line(line) {
            in_list_indent = Some(cols);
            out.push(ScannedTask {
                subtask: Subtask {
                    line: idx,
                    done: m.done,
                    text: m.text.to_string(),
                },
                block_end: idx + 1,
                lead: m.lead.to_string(),
                indent: m.indent,
            });
            prev_blank = false;
            continue;
        }

        // Check if this line is a continuation line of the last scanned task item.
        if let Some(last) = out.last_mut() {
            if !prev_blank && cols > 0 && parse_atx_heading(line).is_none() {
                last.block_end = idx + 1;
                prev_blank = false;
                continue;
            }
        }

        // Plain list item or other block resets list tracking if not a bullet/ordered item.
        let trimmed_after_bq = after_bq.trim_start_matches([' ', '\t']);
        let is_plain_list = trimmed_after_bq.starts_with("- ")
            || trimmed_after_bq.starts_with("* ")
            || trimmed_after_bq.starts_with("+ ");
        if is_plain_list {
            in_list_indent = Some(cols);
        } else if prev_blank || parse_atx_heading(line).is_some() {
            in_list_indent = None;
        }
        prev_blank = false;
    }

    out
}

/// Every task item in `description`, in order.
pub fn parse_subtasks(description: &str) -> Vec<Subtask> {
    if !description.contains("[ ]")
        && !description.contains("[x]")
        && !description.contains("[X]")
    {
        return Vec::new();
    }
    let src = Lines::parse(description);
    scan_tasks(&src.lines)
        .into_iter()
        .map(|t| t.subtask)
        .collect()
}

/// How many of `description`'s task items are done, of how many.
pub fn subtask_progress(description: &str) -> SubtaskProgress {
    let items = parse_subtasks(description);
    let done = items.iter().filter(|s| s.done).count();
    SubtaskProgress {
        done,
        total: items.len(),
    }
}

/// `"3 of 7 subtasks done"` / `"1 of 1 subtask done"`.
pub fn progress_label(p: SubtaskProgress) -> String {
    let noun = if p.total == 1 { "subtask" } else { "subtasks" };
    format!("{} of {} {noun} done", p.done, p.total)
}

/// `description` with task item `index` (0-based) ticked or unticked: only that line's box
/// character changes. Unchanged when `index` is out of bounds.
pub fn set_subtask_done(description: &str, index: usize, done: bool) -> String {
    let src_lines = Lines::parse(description);
    let tasks = scan_tasks(&src_lines.lines);
    let Some(task) = tasks.get(index) else {
        return description.to_string();
    };
    let mut src = src_lines;
    let line = &src.lines[task.subtask.line];
    let lead_len = task.lead.len();
    let box_char = if done { 'x' } else { ' ' };
    let mut updated = String::with_capacity(line.len());
    updated.push_str(&line[..lead_len]);
    updated.push('[');
    updated.push(box_char);
    updated.push(']');
    updated.push_str(&line[lead_len + 3..]);
    src.lines[task.subtask.line] = updated;
    src.join()
}

/// Toggle task item `index` (0-based) between done and undone. Unchanged if out of bounds.
pub fn toggle_subtask_at(description: &str, index: usize) -> String {
    let items = parse_subtasks(description);
    let Some(item) = items.get(index) else {
        return description.to_string();
    };
    set_subtask_done(description, index, !item.done)
}

/// `description` with the task item ticked or unticked that was item `index` of `seen`
/// (an older snapshot): preserves concurrent edits to other lines (parity with
/// `setSubtaskDoneMatching`).
pub fn set_subtask_done_matching(
    description: &str,
    seen: &str,
    index: usize,
    done: bool,
) -> String {
    let before = parse_subtasks(seen);
    let Some(item) = before.get(index) else {
        return description.to_string();
    };
    let items = parse_subtasks(description);
    if items.get(index).is_some_and(|s| s.text == item.text) {
        return set_subtask_done(description, index, done);
    }
    let occurrence = before[..index]
        .iter()
        .filter(|s| s.text == item.text)
        .count();
    let hits: Vec<usize> = items
        .iter()
        .enumerate()
        .filter_map(|(i, s)| (s.text == item.text).then_some(i))
        .collect();
    if hits.is_empty() {
        return description.to_string();
    }
    let target = hits[occurrence.min(hits.len() - 1)];
    set_subtask_done(description, target, done)
}

/// Find the `## Subtasks` heading (any level, any case) outside code blocks:
/// `(heading_line, section_end_line)`.
fn subtasks_section(lines: &[String]) -> Option<(usize, usize)> {
    let mut fence: Option<(u8, usize)> = None;
    let mut found: Option<(usize, usize)> = None; // (heading_line, level)

    for (idx, line) in lines.iter().enumerate() {
        if let Some((fchar, flen)) = fence {
            if let Some((c, len, closing_only)) = detect_fence(line) {
                if c == fchar && len >= flen && closing_only {
                    fence = None;
                }
            }
            continue;
        }
        if let Some((fchar, flen, _)) = detect_fence(line) {
            fence = Some((fchar, flen));
            continue;
        }
        if let Some((level, title)) = parse_atx_heading(line) {
            if let Some((heading_line, heading_level)) = found {
                if level <= heading_level {
                    return Some((heading_line, idx));
                }
            } else if title.eq_ignore_ascii_case("subtasks") {
                found = Some((idx, level));
            }
        }
    }

    found.map(|(heading_line, _)| (heading_line, lines.len()))
}

/// Increment an ordered list marker (`"2. "` -> `"3. "`), else keep `lead` as-is.
fn next_list_marker(lead: &str) -> String {
    let trimmed_end = lead.trim_end_matches([' ', '\t']);
    let trailing_ws = &lead[trimmed_end.len()..];
    if let Some(last_byte) = trimmed_end.as_bytes().last().copied() {
        if last_byte == b'.' || last_byte == b')' {
            let before_delim = &trimmed_end[..trimmed_end.len() - 1];
            let digit_start = before_delim
                .bytes()
                .rposition(|b| !b.is_ascii_digit())
                .map(|p| p + 1)
                .unwrap_or(0);
            let digits = &before_delim[digit_start..];
            if !digits.is_empty() {
                if let Ok(n) = digits.parse::<u64>() {
                    let prefix = &before_delim[..digit_start];
                    return format!("{prefix}{}{}{trailing_ws}", n + 1, last_byte as char);
                }
            }
        }
    }
    lead.to_string()
}

/// Append a new unticked subtask `text` (collapsed to one line) to the `## Subtasks` section,
/// or create one at the end if absent (parity with `src/cardDetail/subtasks.ts` `addSubtask`).
pub fn add_subtask(description: &str, text: &str) -> Result<String, String> {
    let clean = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if clean.is_empty() {
        return Err("a subtask needs some text".to_string());
    }
    let mut src = Lines::parse(description);
    let eol = src.eol().to_string();
    let Some((heading, section_end)) = subtasks_section(&src.lines) else {
        let base = description.trim_end();
        return if base.is_empty() {
            Ok(format!("## Subtasks{eol}{eol}- [ ] {clean}"))
        } else {
            Ok(format!("{base}{eol}{eol}## Subtasks{eol}{eol}- [ ] {clean}"))
        };
    };

    let tasks = scan_tasks(&src.lines);
    let section_items: Vec<&ScannedTask> = tasks
        .iter()
        .filter(|t| t.subtask.line > heading && t.subtask.line < section_end)
        .collect();

    if !section_items.is_empty() {
        let last = section_items.last().unwrap();
        let max_end = section_items
            .iter()
            .map(|t| t.block_end)
            .max()
            .unwrap_or(last.subtask.line + 1);
        let mut at = max_end.min(section_end);
        while at > last.subtask.line + 1 && src.lines[at - 1].trim().is_empty() {
            at -= 1;
        }
        let min_indent = section_items.iter().map(|t| t.indent).min().unwrap_or(0);
        let lead = section_items
            .iter()
            .rev()
            .find(|t| t.indent == min_indent)
            .map(|t| t.lead.as_str())
            .unwrap_or("- ");
        let marker = next_list_marker(lead);
        src.insert(at, &[format!("{marker}[ ] {clean}")]);
        return Ok(src.join());
    }

    let mut at = section_end;
    while at > heading + 1 && src.lines[at - 1].trim().is_empty() {
        at -= 1;
    }
    let mut to_insert = vec![String::new(), format!("- [ ] {clean}")];
    if at < src.lines.len() && !src.lines[at].trim().is_empty() {
        to_insert.push(String::new());
    }
    src.insert(at, &to_insert);
    Ok(src.join().trim_end().to_string())
}

/// Resolve a subtask reference: a 1-based number, exact case-insensitive match, or unique
/// case-insensitive substring match. Returns the 0-based index.
pub fn find_subtask(items: &[Subtask], r#ref: &str) -> Result<usize, String> {
    let r = r#ref.trim();
    if !r.is_empty() && r.bytes().all(|b| b.is_ascii_digit()) {
        let n = r.parse::<usize>().unwrap_or(0);
        if n < 1 || n > items.len() {
            let count_phrase = if items.len() == 1 {
                "is 1".to_string()
            } else {
                format!("are {}", items.len())
            };
            return Err(format!("no subtask {n} (there {count_phrase})"));
        }
        return Ok(n - 1);
    }
    let lower = r.to_lowercase();
    if let Some(exact) = items.iter().position(|s| s.text.to_lowercase() == lower) {
        return Ok(exact);
    }
    let hits: Vec<usize> = items
        .iter()
        .enumerate()
        .filter_map(|(i, s)| s.text.to_lowercase().contains(&lower).then_some(i))
        .collect();
    match hits.len() {
        1 => Ok(hits[0]),
        0 => Err(format!("no subtask matches \u{201c}{r}\u{201d}")),
        _ => {
            let nums: Vec<String> = hits.iter().map(|i| (i + 1).to_string()).collect();
            Err(format!(
                "\u{201c}{r}\u{201d} matches subtasks {}: give its number",
                nums.join(", ")
            ))
        }
    }
}
