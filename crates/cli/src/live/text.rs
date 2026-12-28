//! Terminal-safe text sanitization, grapheme/width cursor math, wrapping, and
//! theme colors that respect `NO_COLOR`.
use ratatui::{
    style::{Color, Modifier, Style},
    text::Span,
};

/// Removes terminal escape sequences, control characters and Unicode bidi
/// overrides so untrusted text from providers or the store cannot spoof or
/// corrupt the terminal screen. Replaces tabs and newlines with spaces.
pub fn sanitize(input: &str) -> String {
    clean(input, false)
}

/// Single-line inputs must not retain pasted line breaks.
pub fn sanitize_paste(input: &str) -> String {
    clean(input, true)
}

fn clean(input: &str, paste: bool) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\x1b' {
            skip_escape(&mut chars);
            continue;
        }
        if !paste && matches!(ch, '\n' | '\r' | '\t') {
            out.push(' ');
        } else if !unsafe_char(ch) {
            out.push(ch);
        }
    }
    out
}

fn unsafe_char(ch: char) -> bool {
    matches!(ch, '\u{2028}' | '\u{2029}') || ch.is_control() || is_bidi_control(ch)
}

/// Some terminals give invisible format characters and fillers a cell.
/// Spell them out even when the width calculation says they are visible.
/// Combining marks stay: they are visible, and many scripts need them.
pub fn hidden_in_review(ch: char) -> bool {
    unsafe_char(ch)
        || matches!(ch,
            '\u{00ad}' | '\u{034f}' | '\u{115f}' | '\u{1160}'
            | '\u{17b4}'..='\u{17b5}' | '\u{180b}'..='\u{180f}'
            | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}' | '\u{3164}' | '\u{fe00}'..='\u{fe0f}'
            | '\u{feff}' | '\u{ffa0}' | '\u{fff0}'..='\u{fffb}'
            | '\u{1d173}'..='\u{1d17a}' | '\u{e0000}'..='\u{e0fff}'
        )
}

/// In a review even an escape's payload matters. Keep it visible and
/// distinguish literal backslashes from escaped characters.
pub fn escape_hidden(line: &str) -> String {
    let mut out = String::new();
    for ch in line.chars() {
        if hidden_in_review(ch) || ch == '\\' {
            out.extend(ch.escape_default());
        } else {
            out.push(ch);
        }
    }
    out
}

/// Preserve every space and never split a grapheme in prepared text.
pub fn verbatim_rows(line: &str, width: usize) -> Vec<String> {
    let mut rows = vec![];
    let mut row = String::new();
    let mut used = 0;
    for word in line.split_inclusive(' ') {
        if used > 0 && used + display_width(word) > width {
            rows.push(std::mem::take(&mut row));
            used = 0;
        }
        for g in Span::raw(word).styled_graphemes(Style::default()) {
            let columns = display_width(g.symbol);
            if used > 0 && used + columns > width {
                rows.push(std::mem::take(&mut row));
                used = 0;
            }
            row.push_str(g.symbol);
            used += columns;
        }
    }
    rows.push(row);
    rows
}

/// Sanitizes multi-line text line by line while preserving line breaks.
pub fn sanitize_lines(input: &str) -> Vec<String> {
    input.lines().map(sanitize).collect()
}

fn skip_escape(chars: &mut std::iter::Peekable<std::str::Chars<'_>>) {
    let Some(&next) = chars.peek() else {
        return;
    };
    chars.next();
    match next {
        // CSI: ESC [ params intermediates final_byte
        '[' => {
            for ch in chars.by_ref() {
                if ('@'..='~').contains(&ch) {
                    break;
                }
            }
        }
        // OSC: ESC ] ... BEL or ST (ESC \)
        ']' => {
            while let Some(ch) = chars.next() {
                if ch == '\x07' {
                    break;
                }
                if ch == '\x1b' && chars.peek() == Some(&'\\') {
                    chars.next();
                    break;
                }
            }
        }
        // DCS / SOS / PM / APC: terminated by ST (ESC \)
        'P' | 'X' | '^' | '_' => {
            while let Some(ch) = chars.next() {
                if ch == '\x1b' && chars.peek() == Some(&'\\') {
                    chars.next();
                    break;
                }
            }
        }
        // Two-byte escape sequence already consumed.
        _ => {}
    }
}

pub fn is_bidi_control(ch: char) -> bool {
    matches!(
        ch,
        '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
    )
}

/// Display width in terminal columns, matching ratatui cell rendering.
pub fn display_width(text: &str) -> usize {
    Span::raw(text).width()
}

/// Byte offsets of every extended grapheme cluster in `text` (using ratatui's
/// `unicode-segmentation` integration without adding a direct dependency).
pub fn grapheme_starts(text: &str) -> Vec<usize> {
    if text.is_empty() {
        return Vec::new();
    }
    let mut byte = 0;
    let span = Span::raw(text);
    span.styled_graphemes(Style::default())
        .map(|g| {
            let start = byte;
            byte += g.symbol.len();
            start
        })
        .collect()
}

/// Byte offset of the grapheme cluster immediately before `cursor`.
pub fn prev_grapheme(text: &str, cursor: usize) -> usize {
    let clamped = cursor.min(text.len());
    if clamped == 0 {
        return 0;
    }
    grapheme_starts(text)
        .into_iter()
        .take_while(|&start| start < clamped)
        .last()
        .unwrap_or(0)
}

/// Byte offset of the grapheme cluster immediately after `cursor`.
pub fn next_grapheme(text: &str, cursor: usize) -> usize {
    let clamped = cursor.min(text.len());
    if clamped >= text.len() {
        return text.len();
    }
    grapheme_starts(text)
        .into_iter()
        .find(|&start| start > clamped)
        .unwrap_or(text.len())
}

/// Cuts sanitized text to at most `max_width` terminal columns, appending `…`
/// when truncated.
pub fn truncate_width(text: &str, max_width: usize) -> String {
    if max_width == 0 {
        return String::new();
    }
    if display_width(text) <= max_width {
        return text.to_owned();
    }
    if max_width == 1 {
        return "…".to_owned();
    }
    let limit = max_width - 1;
    let mut out = String::new();
    let mut width = 0;
    let starts = grapheme_starts(text);
    for (idx, &start) in starts.iter().enumerate() {
        let end = starts.get(idx + 1).copied().unwrap_or(text.len());
        let grapheme = &text[start..end];
        let g_width = display_width(grapheme);
        if width + g_width > limit {
            break;
        }
        out.push_str(grapheme);
        width += g_width;
    }
    out.push('…');
    out
}

/// Wraps a sanitized single line to fit within `max_width` columns, preserving
/// leading indentation on continuation lines.
pub fn wrap_line(line: &str, max_width: usize) -> Vec<String> {
    if max_width == 0 {
        return vec![String::new()];
    }
    if line.is_empty() || display_width(line) <= max_width {
        return vec![line.to_owned()];
    }

    let indent_bytes = line.len() - line.trim_start_matches(' ').len();
    let raw_indent = &line[..indent_bytes];
    // Cap continuation indent so very narrow screens still have room for words.
    let cont_indent = if display_width(raw_indent) + 8 <= max_width {
        raw_indent.to_owned()
    } else {
        String::new()
    };
    let cont_width = display_width(&cont_indent);

    let mut result = Vec::new();
    let mut current = raw_indent.to_owned();
    let mut current_width = display_width(&current);
    let mut first_word_on_line = true;

    for word in line[indent_bytes..].split(' ') {
        let word_width = display_width(word);
        let sep_width = usize::from(!first_word_on_line);

        if current_width + sep_width + word_width <= max_width {
            if !first_word_on_line {
                current.push(' ');
                current_width += 1;
            }
            current.push_str(word);
            current_width += word_width;
            first_word_on_line = false;
            continue;
        }

        if !first_word_on_line {
            result.push(current);
            current = cont_indent.clone();
            current_width = cont_width;
            first_word_on_line = true;
        }

        if current_width + word_width <= max_width {
            current.push_str(word);
            current_width += word_width;
            first_word_on_line = false;
        } else {
            // Hard-split a single token wider than the available line width.
            let starts = grapheme_starts(word);
            for (idx, &start) in starts.iter().enumerate() {
                let end = starts.get(idx + 1).copied().unwrap_or(word.len());
                let g = &word[start..end];
                let gw = display_width(g);
                if current_width + gw > max_width && current_width > cont_width {
                    result.push(current);
                    current = cont_indent.clone();
                    current_width = cont_width;
                }
                current.push_str(g);
                current_width += gw;
                first_word_on_line = false;
            }
        }
    }

    if !current.is_empty() || result.is_empty() {
        result.push(current);
    }
    result
}

/// Calm, terminal-friendly styles. Honors `NO_COLOR` by emitting no colors at
/// all while preserving hierarchy with bold/dim/reverse modifiers.
#[derive(Clone, Copy, Debug)]
pub struct Theme {
    pub no_color: bool,
}

impl Theme {
    pub fn from_env() -> Self {
        let no_color = std::env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty());
        Self { no_color }
    }

    pub fn title(self) -> Style {
        if self.no_color {
            Style::default().add_modifier(Modifier::BOLD)
        } else {
            Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::BOLD)
        }
    }

    pub fn heading(self) -> Style {
        Style::default().add_modifier(Modifier::BOLD)
    }

    pub fn muted(self) -> Style {
        if self.no_color {
            Style::default().add_modifier(Modifier::DIM)
        } else {
            Style::default().fg(Color::DarkGray)
        }
    }

    pub fn active_tab(self) -> Style {
        if self.no_color {
            Style::default().add_modifier(Modifier::BOLD | Modifier::REVERSED)
        } else {
            Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
        }
    }

    pub fn inactive_tab(self) -> Style {
        self.muted()
    }

    pub fn focus_label(self) -> Style {
        if self.no_color {
            Style::default().add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
        } else {
            Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::BOLD)
        }
    }

    pub fn input_focused(self) -> Style {
        if self.no_color {
            Style::default().add_modifier(Modifier::UNDERLINED)
        } else {
            Style::default()
                .fg(Color::White)
                .add_modifier(Modifier::UNDERLINED)
        }
    }

    pub fn cursor(self) -> Style {
        Style::default().add_modifier(Modifier::REVERSED | Modifier::BOLD)
    }

    pub fn button_focused(self) -> Style {
        if self.no_color {
            Style::default().add_modifier(Modifier::REVERSED | Modifier::BOLD)
        } else {
            Style::default()
                .fg(Color::Black)
                .bg(Color::Cyan)
                .add_modifier(Modifier::BOLD)
        }
    }

    pub fn button_idle(self) -> Style {
        Style::default().add_modifier(Modifier::BOLD)
    }

    pub fn selected_row(self) -> Style {
        if self.no_color {
            Style::default().add_modifier(Modifier::REVERSED)
        } else {
            Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::BOLD)
        }
    }

    pub fn ok(self) -> Style {
        if self.no_color {
            Style::default()
        } else {
            Style::default().fg(Color::Green)
        }
    }

    pub fn warn(self) -> Style {
        if self.no_color {
            Style::default().add_modifier(Modifier::BOLD)
        } else {
            Style::default()
                .fg(Color::Yellow)
                .add_modifier(Modifier::BOLD)
        }
    }

    pub fn alert(self) -> Style {
        if self.no_color {
            Style::default().add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
        } else {
            Style::default().fg(Color::Red).add_modifier(Modifier::BOLD)
        }
    }

    pub fn notice(self) -> Style {
        if self.no_color {
            Style::default().add_modifier(Modifier::BOLD)
        } else {
            Style::default()
                .fg(Color::Yellow)
                .add_modifier(Modifier::BOLD)
        }
    }

    pub fn bar_fill(self, percent: f64, stale: bool) -> Style {
        if self.no_color {
            return if stale {
                Style::default().add_modifier(Modifier::DIM)
            } else {
                Style::default()
            };
        }
        if stale {
            Style::default().fg(Color::DarkGray)
        } else if percent >= 100.0 {
            Style::default().fg(Color::Red)
        } else if percent >= 85.0 {
            Style::default().fg(Color::Yellow)
        } else {
            Style::default().fg(Color::Green)
        }
    }

    pub fn key_hint(self) -> Style {
        Style::default().add_modifier(Modifier::BOLD)
    }

    pub fn border(self) -> Style {
        self.muted()
    }
}
