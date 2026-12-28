//! Single-line fields and scrolling shared by all forms.
use super::text::{
    Theme, display_width, grapheme_starts, next_grapheme, prev_grapheme, sanitize_paste,
    truncate_width,
};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::{style::Style, text::Span};
/// Single-line text input with grapheme-aware cursor motion, display-width
/// horizontal scrolling, and sanitized bracketed paste.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TextInput {
    value: String,
    /// Byte offset into `value`, always on a grapheme cluster boundary.
    cursor: usize,
}

impl TextInput {
    pub fn new(initial: impl Into<String>) -> Self {
        let value = sanitize_paste(&initial.into());
        let cursor = value.len();
        Self { value, cursor }
    }

    pub fn value(&self) -> &str {
        &self.value
    }

    pub fn set(&mut self, value: impl Into<String>) {
        self.value = sanitize_paste(&value.into());
        self.cursor = self.value.len();
    }

    fn boundary(&self, byte: usize) -> usize {
        if byte == 0 {
            0
        } else {
            next_grapheme(&self.value, byte - 1)
        }
    }

    /// Inserts sanitized pasted text at the cursor, dropping line breaks and
    /// control characters. Returns `true` when the text changed.
    pub fn paste(&mut self, raw: &str) -> bool {
        let clean = sanitize_paste(raw);
        if clean.is_empty() {
            return false;
        }
        self.value.insert_str(self.cursor, &clean);
        // Insertion can join clusters on either side (for example with a ZWJ).
        self.cursor = next_grapheme(&self.value, self.cursor + clean.len() - 1);
        true
    }

    /// Handles editing and cursor keys. Returns `true` when the text value
    /// changed (`false` for pure cursor motion or unhandled keys).
    pub fn handle_key(&mut self, key: KeyEvent) -> bool {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let alt = key.modifiers.contains(KeyModifiers::ALT);
        match key.code {
            KeyCode::Left if !ctrl && !alt => {
                self.cursor = prev_grapheme(&self.value, self.cursor);
                false
            }
            KeyCode::Right if !ctrl && !alt => {
                self.cursor = next_grapheme(&self.value, self.cursor);
                false
            }
            KeyCode::Home => {
                self.cursor = 0;
                false
            }
            KeyCode::End => {
                self.cursor = self.value.len();
                false
            }
            KeyCode::Char('a') if ctrl => {
                self.cursor = 0;
                false
            }
            KeyCode::Char('e') if ctrl => {
                self.cursor = self.value.len();
                false
            }
            KeyCode::Char('u') if ctrl => {
                if self.cursor > 0 {
                    self.value.drain(..self.cursor);
                    self.cursor = 0;
                    true
                } else {
                    false
                }
            }
            KeyCode::Backspace => {
                if self.cursor == 0 {
                    return false;
                }
                let prev = prev_grapheme(&self.value, self.cursor);
                self.value.drain(prev..self.cursor);
                self.cursor = self.boundary(prev);
                true
            }
            KeyCode::Delete => {
                if self.cursor >= self.value.len() {
                    return false;
                }
                let next = next_grapheme(&self.value, self.cursor);
                self.value.drain(self.cursor..next);
                self.cursor = self.boundary(self.cursor);
                true
            }
            KeyCode::Char(ch) if !ctrl && !alt => self.paste(ch.encode_utf8(&mut [0; 4])),
            _ => false,
        }
    }

    /// Renders the input inside a fixed-width bracketed box `[ ... ]`, scrolling
    /// horizontally by display width so the cursor stays visible.
    pub fn render_spans(
        &self,
        box_width: usize,
        focused: bool,
        placeholder: &str,
        theme: Theme,
    ) -> Vec<Span<'static>> {
        let inner_w = box_width.max(4);
        let border_style = if focused {
            theme.focus_label()
        } else {
            theme.border()
        };
        let mut spans = vec![Span::styled("[", border_style)];

        if !focused && self.value.is_empty() {
            let text = truncate_width(placeholder, inner_w);
            let pad = inner_w.saturating_sub(display_width(&text));
            spans.push(Span::styled(text, theme.muted()));
            if pad > 0 {
                spans.push(Span::raw(" ".repeat(pad)));
            }
            spans.push(Span::styled("]", border_style));
            return spans;
        }

        let text_style = if focused {
            theme.input_focused()
        } else {
            Style::default()
        };

        // Compute visible slice by display width around `self.cursor`.
        let (before, at_cursor, after) = self.visible_parts(inner_w, focused);
        let used = display_width(&before) + display_width(&at_cursor) + display_width(&after);
        let pad = inner_w.saturating_sub(used);

        if !before.is_empty() {
            spans.push(Span::styled(before, text_style));
        }
        if focused {
            spans.push(Span::styled(at_cursor, theme.cursor()));
        } else if !at_cursor.is_empty() {
            spans.push(Span::styled(at_cursor, text_style));
        }
        if !after.is_empty() {
            spans.push(Span::styled(after, text_style));
        }
        if pad > 0 {
            spans.push(Span::styled(" ".repeat(pad), text_style));
        }
        spans.push(Span::styled("]", border_style));
        spans
    }

    fn visible_parts(&self, inner_w: usize, focused: bool) -> (String, String, String) {
        let starts = grapheme_starts(&self.value);
        let mut clusters: Vec<(usize, &str, usize)> = Vec::with_capacity(starts.len());
        for (idx, &start) in starts.iter().enumerate() {
            let end = starts.get(idx + 1).copied().unwrap_or(self.value.len());
            let g = &self.value[start..end];
            clusters.push((start, g, display_width(g)));
        }

        if !focused {
            let mut out = String::new();
            let mut w = 0;
            for (_, g, gw) in clusters {
                if w + gw > inner_w {
                    break;
                }
                out.push_str(g);
                w += gw;
            }
            return (out, String::new(), String::new());
        }

        // Index of the grapheme under the cursor (or `clusters.len()` at end).
        let cur_idx = clusters
            .iter()
            .position(|(start, _, _)| *start >= self.cursor)
            .unwrap_or(clusters.len());
        let cursor_str = clusters
            .get(cur_idx)
            .map(|(_, g, _)| (*g).to_owned())
            .unwrap_or_else(|| " ".to_owned());
        let cursor_w = clusters.get(cur_idx).map_or(1, |(_, _, w)| (*w).max(1));

        // Walk backward from cursor to choose a window start that keeps cursor inside `inner_w`.
        let mut before_w = 0usize;
        let mut start_idx = cur_idx;
        while start_idx > 0 {
            let gw = clusters[start_idx - 1].2;
            if before_w + gw + cursor_w > inner_w {
                break;
            }
            before_w += gw;
            start_idx -= 1;
        }

        let mut before = String::new();
        for (_, g, _) in &clusters[start_idx..cur_idx] {
            before.push_str(g);
        }

        let mut after = String::new();
        let mut used = before_w + cursor_w;
        if cur_idx < clusters.len() {
            for (_, g, gw) in &clusters[cur_idx + 1..] {
                if used + *gw > inner_w {
                    break;
                }
                after.push_str(g);
                used += *gw;
            }
        }
        (before, cursor_str, after)
    }
}

/// Ensures the focused range `[focus_start, focus_end)` is visible inside a
/// viewport of `visible_rows` rows.
pub fn adjust_scroll(
    scroll: &mut u16,
    focus_start: usize,
    focus_end: usize,
    visible_rows: usize,
    total_rows: usize,
) {
    let max_scroll = total_rows.saturating_sub(visible_rows);
    let mut cur = usize::from(*scroll).min(max_scroll);
    if focus_start < cur || focus_end.saturating_sub(focus_start) > visible_rows {
        cur = focus_start;
    } else if focus_end > cur + visible_rows {
        cur = focus_end.saturating_sub(visible_rows);
    }
    *scroll = cur.min(max_scroll).min(u16::MAX as usize) as u16;
}
