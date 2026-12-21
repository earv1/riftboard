//! Markdown rendering for `riftboard-tui` via `tui-markdown` with `unicode-width`-aware
//! styled line wrapping.
//!
//! Converts `tui_markdown::from_str` output into owned `Vec<Line<'static>>`, normalizes styles
//! for high contrast on dark terminal backgrounds, and wraps styled spans at word boundaries
//! (with UTF-8 char-boundary fallback for long tokens/URLs) while guaranteeing every emitted
//! line has display width `<= max_width`.

use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

const CODE_BG_DARK: Color = Color::Rgb(34, 40, 54);
const CODE_FG_DARK: Color = Color::Rgb(245, 208, 128);
const LINK_FG_DARK: Color = Color::Cyan;
const QUOTE_FG_DARK: Color = Color::Rgb(148, 163, 184);

/// Render a block of markdown into owned, high-contrast styled lines wrapped to `width` columns.
pub fn render_markdown_wrapped(md: &str, width: usize) -> Vec<Line<'static>> {
    render_markdown_wrapped_with_base(md, width, Style::default().fg(Color::White))
}

/// Render a block of markdown using `base_style` as the default style for unstyled text,
/// wrapped to `width` display columns.
pub fn render_markdown_wrapped_with_base(
    md: &str,
    width: usize,
    base_style: Style,
) -> Vec<Line<'static>> {
    let max_w = width.max(1);
    let owned = markdown_to_owned_lines(md, base_style, false);
    if owned.is_empty() {
        return Vec::new();
    }
    wrap_styled_lines(&owned, max_w, max_w)
}

/// Render inline markdown (e.g. option card text) patched onto `base_style`, wrapping line 0
/// to `first_w` columns and continuation lines to `rest_w` columns.
///
/// Preserves inline bold, italic, code, strikethrough, and link styling while keeping
/// `base_style`'s background color (such as `BG_CARD_ACTIVE`) uniform across every cell.
pub fn render_inline_markdown_wrapped(
    md: &str,
    first_w: usize,
    rest_w: usize,
    base_style: Style,
) -> Vec<Line<'static>> {
    let first = first_w.max(1);
    let rest = rest_w.max(1);
    let owned = markdown_to_owned_lines(md, base_style, true);
    if owned.is_empty() {
        return vec![Line::from(Span::styled(String::new(), base_style))];
    }
    let wrapped = wrap_styled_lines(&owned, first, rest);
    if wrapped.is_empty() {
        vec![Line::from(Span::styled(String::new(), base_style))]
    } else {
        wrapped
    }
}

/// Convert `tui_markdown::from_str` output into owned `Vec<Line<'static>>` with dark-terminal
/// high-contrast style normalization.
fn markdown_to_owned_lines(md: &str, base_style: Style, inline_mode: bool) -> Vec<Line<'static>> {
    let text = tui_markdown::from_str(md);
    let mut lines: Vec<Line<'static>> = Vec::with_capacity(text.lines.len());

    for raw_line in text.lines {
        let line_style = raw_line.style;
        let mut spans: Vec<Span<'static>> = Vec::with_capacity(raw_line.spans.len());

        for span in raw_line.spans {
            let content = span.content.into_owned();
            if content.is_empty() {
                continue;
            }
            let raw_style = line_style.patch(span.style);
            let style = normalize_style_for_dark_bg(base_style, raw_style, inline_mode);
            push_coalesced_span(&mut spans, &content, style);
        }

        let mut owned_line = Line::from(spans);
        if let Some(align) = raw_line.alignment {
            owned_line = owned_line.alignment(align);
        }
        lines.push(owned_line);
    }

    // Trim trailing empty lines produced by markdown block termination.
    while lines
        .last()
        .is_some_and(|l| l.spans.iter().all(|s| s.content.is_empty()))
    {
        lines.pop();
    }

    lines
}

/// Patch `md_style` onto `base_style` and ensure legibility on dark terminal backgrounds.
fn normalize_style_for_dark_bg(base_style: Style, md_style: Style, inline_mode: bool) -> Style {
    let mut style = base_style.patch(md_style);

    let md_has_bg = md_style.bg.is_some_and(|c| c != Color::Reset);
    let base_has_bg = base_style.bg.is_some_and(|c| c != Color::Reset);

    // Detect inline/fenced code spans (tui-markdown styles code with a background or specific fg).
    let is_code_like = md_has_bg && !md_style.add_modifier.contains(Modifier::REVERSED);

    if inline_mode {
        // Keep card highlight background (e.g. BG_CARD_ACTIVE) uniform across every cell.
        if base_has_bg {
            style.bg = base_style.bg;
            if is_code_like {
                style.fg = Some(CODE_FG_DARK);
            }
        } else if is_code_like {
            style.bg = Some(CODE_BG_DARK);
            style.fg = Some(CODE_FG_DARK);
        }
    } else if is_code_like {
        style.bg = Some(CODE_BG_DARK);
        if matches!(style.fg, None | Some(Color::Reset) | Some(Color::White) | Some(Color::Black)) {
            style.fg = Some(CODE_FG_DARK);
        }
    }

    // Improve low-contrast colors on dark backgrounds.
    match style.fg {
        Some(Color::Black) if !matches!(style.bg, Some(Color::White | Color::Cyan | Color::Yellow | Color::Green)) => {
            style.fg = base_style.fg.or(Some(Color::White));
        }
        Some(Color::Blue) => {
            style.fg = Some(LINK_FG_DARK);
        }
        Some(Color::DarkGray) if !md_style.add_modifier.contains(Modifier::DIM) => {
            style.fg = Some(QUOTE_FG_DARK);
        }
        None | Some(Color::Reset) => {
            style.fg = base_style.fg.or(Some(Color::White));
        }
        _ => {}
    }

    style
}

/// Wrap a slice of styled lines using `first_width` for the very first output line and
/// `rest_width` for all subsequent output lines.
pub fn wrap_styled_lines(
    lines: &[Line<'static>],
    first_width: usize,
    rest_width: usize,
) -> Vec<Line<'static>> {
    let first_w = first_width.max(1);
    let rest_w = rest_width.max(1);
    let mut out: Vec<Line<'static>> = Vec::new();

    for line in lines {
        let limit_first = if out.is_empty() { first_w } else { rest_w };
        wrap_single_styled_line(line, limit_first, rest_w, &mut out);
    }

    out
}

/// Detect a pure horizontal-rule line (e.g. `────...` or `---`) so it can be clamped cleanly
/// to `limit` instead of wrapping onto multiple rows.
fn horizontal_rule_style(line: &Line<'static>) -> Option<Style> {
    let mut count = 0usize;
    let mut first_style = Style::default();
    for span in &line.spans {
        for ch in span.content.chars() {
            if ch.is_whitespace() {
                continue;
            }
            if matches!(ch, '─' | '━' | '═' | '-') {
                if count == 0 {
                    first_style = span.style;
                }
                count += 1;
            } else {
                return None;
            }
        }
    }
    if count >= 3 {
        Some(first_style)
    } else {
        None
    }
}

enum StyledToken {
    Whitespace {
        pieces: Vec<(String, Style)>,
        width: usize,
    },
    Word {
        pieces: Vec<(String, Style)>,
        width: usize,
    },
}

/// Tokenize a styled `Line` into alternating whitespace runs and styled words, keeping
/// adjacent non-whitespace characters across span boundaries together as a single word
/// (e.g. `` `code`. `` stays attached).
fn tokenize_styled_line(line: &Line<'static>) -> Vec<StyledToken> {
    let mut tokens: Vec<StyledToken> = Vec::new();

    let mut in_word: Option<bool> = None;
    let mut cur_pieces: Vec<(String, Style)> = Vec::new();
    let mut cur_w = 0usize;

    let flush = |tokens: &mut Vec<StyledToken>,
                 in_word: &mut Option<bool>,
                 cur_pieces: &mut Vec<(String, Style)>,
                 cur_w: &mut usize| {
        if let Some(is_word) = in_word.take() {
            if !cur_pieces.is_empty() {
                let pieces = std::mem::take(cur_pieces);
                let width = *cur_w;
                *cur_w = 0;
                if is_word {
                    tokens.push(StyledToken::Word { pieces, width });
                } else {
                    tokens.push(StyledToken::Whitespace { pieces, width });
                }
            }
        }
    };

    for span in &line.spans {
        let style = line.style.patch(span.style);
        for ch in span.content.chars() {
            if ch == '\r' {
                continue;
            }
            if ch == '\t' {
                let is_word = false;
                if in_word != Some(is_word) {
                    flush(&mut tokens, &mut in_word, &mut cur_pieces, &mut cur_w);
                    in_word = Some(is_word);
                }
                push_piece(&mut cur_pieces, "  ", style);
                cur_w += 2;
                continue;
            }
            let is_word = !ch.is_whitespace();
            if in_word != Some(is_word) {
                flush(&mut tokens, &mut in_word, &mut cur_pieces, &mut cur_w);
                in_word = Some(is_word);
            }
            let mut buf = [0u8; 4];
            let s = ch.encode_utf8(&mut buf);
            push_piece(&mut cur_pieces, s, style);
            cur_w += UnicodeWidthChar::width(ch).unwrap_or(0);
        }
    }
    flush(&mut tokens, &mut in_word, &mut cur_pieces, &mut cur_w);

    tokens
}

fn push_piece(pieces: &mut Vec<(String, Style)>, text: &str, style: Style) {
    if text.is_empty() {
        return;
    }
    if let Some((last_text, last_style)) = pieces.last_mut() {
        if *last_style == style {
            last_text.push_str(text);
            return;
        }
    }
    pieces.push((text.to_string(), style));
}

fn push_coalesced_span(spans: &mut Vec<Span<'static>>, text: &str, style: Style) {
    if text.is_empty() {
        return;
    }
    if let Some(last) = spans.last_mut() {
        if last.style == style {
            last.content.to_mut().push_str(text);
            return;
        }
    }
    spans.push(Span::styled(text.to_string(), style));
}

fn wrap_single_styled_line(
    line: &Line<'static>,
    first_w: usize,
    rest_w: usize,
    out: &mut Vec<Line<'static>>,
) {
    let start_len = out.len();
    let mut limit = first_w.max(1);
    let rest_limit = rest_w.max(1);

    if line.spans.is_empty() || line.spans.iter().all(|s| s.content.is_empty()) {
        out.push(Line::default());
        return;
    }

    if let Some(rule_style) = horizontal_rule_style(line) {
        out.push(Line::from(Span::styled("─".repeat(limit), rule_style)));
        return;
    }

    let tokens = tokenize_styled_line(line);
    if tokens.is_empty() {
        out.push(Line::default());
        return;
    }

    let mut cur_spans: Vec<Span<'static>> = Vec::new();
    let mut cur_w = 0usize;
    let mut pending_ws: Vec<(String, Style)> = Vec::new();
    let mut pending_ws_w = 0usize;
    let mut saw_word = false;

    let emit_word_char_split = |pieces: &[(String, Style)],
                                cur_spans: &mut Vec<Span<'static>>,
                                cur_w: &mut usize,
                                limit: &mut usize,
                                out: &mut Vec<Line<'static>>| {
        for (text, style) in pieces {
            for ch in text.chars() {
                let cw = UnicodeWidthChar::width(ch).unwrap_or(0);
                if *cur_w > 0 && *cur_w + cw > *limit {
                    out.push(Line::from(std::mem::take(cur_spans)));
                    *cur_w = 0;
                    *limit = rest_limit;
                }
                let mut buf = [0u8; 4];
                push_coalesced_span(cur_spans, ch.encode_utf8(&mut buf), *style);
                *cur_w += cw;
            }
        }
    };

    for tok in tokens {
        match tok {
            StyledToken::Whitespace { pieces, width } => {
                if !saw_word && cur_w == 0 {
                    // Preserve leading indentation (e.g. list nesting or code blocks) as long as
                    // there is room left on the line for content.
                    let max_indent = limit.saturating_sub(1);
                    if width <= max_indent {
                        for (text, style) in pieces {
                            push_coalesced_span(&mut cur_spans, &text, style);
                        }
                        cur_w += width;
                    }
                } else {
                    for (text, style) in pieces {
                        push_piece(&mut pending_ws, &text, style);
                    }
                    pending_ws_w += width;
                }
            }
            StyledToken::Word { pieces, width } => {
                saw_word = true;
                if cur_w == 0 {
                    pending_ws.clear();
                    pending_ws_w = 0;
                    if width <= limit {
                        for (text, style) in pieces {
                            push_coalesced_span(&mut cur_spans, &text, style);
                        }
                        cur_w += width;
                    } else {
                        emit_word_char_split(
                            &pieces,
                            &mut cur_spans,
                            &mut cur_w,
                            &mut limit,
                            out,
                        );
                    }
                } else if cur_w + pending_ws_w + width <= limit {
                    for (text, style) in pending_ws.drain(..) {
                        push_coalesced_span(&mut cur_spans, &text, style);
                    }
                    cur_w += pending_ws_w;
                    pending_ws_w = 0;
                    for (text, style) in pieces {
                        push_coalesced_span(&mut cur_spans, &text, style);
                    }
                    cur_w += width;
                } else {
                    // Wrap to next line.
                    if !cur_spans.is_empty() {
                        out.push(Line::from(std::mem::take(&mut cur_spans)));
                        cur_w = 0;
                        limit = rest_limit;
                    }
                    pending_ws.clear();
                    pending_ws_w = 0;
                    if width <= limit {
                        for (text, style) in pieces {
                            push_coalesced_span(&mut cur_spans, &text, style);
                        }
                        cur_w += width;
                    } else {
                        emit_word_char_split(
                            &pieces,
                            &mut cur_spans,
                            &mut cur_w,
                            &mut limit,
                            out,
                        );
                    }
                }
            }
        }
    }

    if !cur_spans.is_empty() || out.len() == start_len {
        out.push(Line::from(cur_spans));
    }

    // Preserve explicit line alignment if any.
    if let Some(align) = line.alignment {
        for emitted in &mut out[start_len..] {
            *emitted = std::mem::take(emitted).alignment(align);
        }
    }
}

/// Measure total display width of a `Line` using `unicode-width`.
pub fn line_display_width(line: &Line<'_>) -> usize {
    line.spans
        .iter()
        .map(|s| UnicodeWidthStr::width(s.content.as_ref()))
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain_text(lines: &[Line<'_>]) -> String {
        lines
            .iter()
            .map(|l| {
                l.spans
                    .iter()
                    .map(|s| s.content.as_ref())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn renders_headings_bold_italic_code_lists_and_task_lists() {
        let md = "\
## Why
We need **bold**, *italic*, and `inline_code` support.

- Bullet one
- [ ] Unchecked subtask
- [x] Checked subtask

```rust
let x = 42;
```
";
        for width in [20, 40, 80] {
            let lines = render_markdown_wrapped(md, width);
            assert!(!lines.is_empty());
            for line in &lines {
                let w = line_display_width(line);
                assert!(
                    w <= width,
                    "width={width}: line exceeded max width ({w} > {width}): {:?}",
                    line
                );
            }
            let flat = plain_text(&lines);
            assert!(flat.contains("Why"), "missing heading at width={width}:\n{flat}");
            assert!(flat.contains("bold"), "missing bold text at width={width}:\n{flat}");
            assert!(flat.contains("italic"), "missing italic text at width={width}:\n{flat}");
            assert!(flat.contains("inline_code"), "missing inline code at width={width}:\n{flat}");
            assert!(flat.contains("Unchecked"), "missing unchecked task at width={width}:\n{flat}");
            assert!(flat.contains("Checked"), "missing checked task at width={width}:\n{flat}");
            assert!(flat.contains("let x = 42;"), "missing code block at width={width}:\n{flat}");
            // Raw markdown syntax delimiters should not appear verbatim for bold/italic/code.
            assert!(!flat.contains("**bold**"), "raw ** leaked:\n{flat}");
            assert!(!flat.contains("*italic*"), "raw * leaked:\n{flat}");
            assert!(!flat.contains("`inline_code`"), "raw ` leaked:\n{flat}");
        }

        // Verify styling modifiers are actually present at 80 cols.
        let lines = render_markdown_wrapped(md, 80);
        let has_bold = lines.iter().any(|l| {
            l.spans
                .iter()
                .any(|s| s.content.contains("bold") && s.style.add_modifier.contains(Modifier::BOLD))
        });
        let has_italic = lines.iter().any(|l| {
            l.spans.iter().any(|s| {
                s.content.contains("italic") && s.style.add_modifier.contains(Modifier::ITALIC)
            })
        });
        assert!(has_bold, "expected BOLD modifier on **bold** span");
        assert!(has_italic, "expected ITALIC modifier on *italic* span");
    }

    #[test]
    fn handles_multibyte_utf8_and_long_urls_without_exceeding_width() {
        let md = "Use **UTF-8** arrows — → 🚀 and 日本語テスト with https://example.com/very/long/path/that/must/wrap/cleanly/without/panicking.";
        for width in [20, 40, 80] {
            let lines = render_markdown_wrapped(md, width);
            assert!(!lines.is_empty());
            for line in &lines {
                let w = line_display_width(line);
                assert!(
                    w <= width,
                    "width={width}: line exceeded max width ({w} > {width}): {:?}",
                    line
                );
            }
            let flat = plain_text(&lines);
            assert!(flat.contains("UTF-8"));
            assert!(flat.contains('—'));
            assert!(flat.contains('→'));
            assert!(flat.contains('🚀'));
            assert!(flat.contains("日本語"));
        }
    }

    #[test]
    fn inline_markdown_preserves_card_background_and_first_vs_rest_widths() {
        let bg = Color::Rgb(24, 38, 52);
        let base = Style::default().fg(Color::White).bg(bg);
        let md = "Keep **bold**, *italic*, and `tui-markdown` aligned inside narrow option cards — with → UTF-8.";
        let lines = render_inline_markdown_wrapped(md, 24, 36, base);
        assert!(lines.len() >= 2, "expected wrapping into multiple lines: {lines:?}");

        assert!(
            line_display_width(&lines[0]) <= 24,
            "first line exceeded first_w=24: {:?}",
            lines[0]
        );
        for cont in &lines[1..] {
            assert!(
                line_display_width(cont) <= 36,
                "continuation line exceeded rest_w=36: {:?}",
                cont
            );
        }

        // Every non-empty span must carry the highlight background color.
        for line in &lines {
            for span in &line.spans {
                assert_eq!(
                    span.style.bg,
                    Some(bg),
                    "span lost highlight bg: {:?}",
                    span
                );
            }
        }

        let flat = plain_text(&lines);
        assert!(!flat.contains("**bold**"));
        assert!(!flat.contains("`tui-markdown`"));
        assert!(flat.contains("bold"));
        assert!(flat.contains("tui-markdown"));
    }
}
