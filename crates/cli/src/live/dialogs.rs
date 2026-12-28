//! Dialogs shared by the live forms.
use super::{
    text::{Theme, sanitize, sanitize_lines, truncate_width, wrap_line},
    widgets::{TextInput, adjust_scroll},
};
use crossterm::event::{KeyCode, KeyEvent};
use ratatui::{
    Frame,
    layout::Rect,
    style::Style,
    text::{Line, Span},
    widgets::{Block, Borders, Clear, Paragraph},
};
/// Computes a centered rectangle inside `area` and clears its cells.
pub fn draw_centered_popup(frame: &mut Frame<'_>, area: Rect, max_w: u16, max_h: u16) -> Rect {
    let w = area
        .width
        .saturating_sub(4)
        .clamp(32.min(area.width), max_w);
    let h = area
        .height
        .saturating_sub(2)
        .clamp(8.min(area.height), max_h);
    let x = area.x + area.width.saturating_sub(w) / 2;
    let y = area.y + area.height.saturating_sub(h) / 2;
    let rect = Rect::new(x, y, w, h);
    frame.render_widget(Clear, rect);
    rect
}

fn dialog_lines(body: &str, inner_w: usize) -> Vec<Line<'static>> {
    let mut lines: Vec<Line<'static>> = Vec::new();
    for raw in sanitize_lines(body) {
        if raw.is_empty() {
            lines.push(Line::raw(""));
        } else {
            for wrapped in wrap_line(&raw, inner_w) {
                lines.push(Line::raw(format!(" {wrapped}")));
            }
        }
    }
    lines
}

/// Confirmation always starts on the safe cancel button.
#[derive(Clone, Debug)]
pub struct ConfirmDialog {
    pub title: String,
    pub body: String,
    pub confirm_label: String,
    pub cancel_label: String,
    pub focus_confirm: bool,
    pub scroll: u16,
}

impl ConfirmDialog {
    pub fn hints() -> Vec<(&'static str, &'static str)> {
        vec![
            ("←→", "choose"),
            ("Enter", "select"),
            ("↑↓", "scroll"),
            ("Esc", "back"),
        ]
    }
    pub fn discard(what: &str) -> Self {
        Self::new(
            "Discard changes?",
            format!("Leave without saving your changes to {what}?"),
            "Discard",
            "Keep editing",
        )
    }
    pub fn new(
        title: impl Into<String>,
        body: impl Into<String>,
        confirm_label: impl Into<String>,
        cancel_label: impl Into<String>,
    ) -> Self {
        Self {
            title: title.into(),
            body: body.into(),
            confirm_label: confirm_label.into(),
            cancel_label: cancel_label.into(),
            focus_confirm: false,
            scroll: 0,
        }
    }

    /// Returns `Some(true)` on confirm, `Some(false)` on cancel, `None` while open.
    pub fn handle_key(&mut self, key: KeyEvent) -> Option<bool> {
        match key.code {
            KeyCode::Esc => Some(false),
            KeyCode::Left | KeyCode::Right | KeyCode::Tab | KeyCode::BackTab => {
                self.focus_confirm = !self.focus_confirm;
                None
            }
            KeyCode::Up | KeyCode::Char('k') => {
                self.scroll = self.scroll.saturating_sub(1);
                None
            }
            KeyCode::Down | KeyCode::Char('j') => {
                self.scroll = self.scroll.saturating_add(1);
                None
            }
            KeyCode::Enter | KeyCode::Char(' ') => Some(self.focus_confirm),
            KeyCode::Char('y' | 'Y') => Some(true),
            KeyCode::Char('n' | 'N') => Some(false),
            _ => None,
        }
    }

    pub fn draw(&mut self, frame: &mut Frame<'_>, area: Rect, theme: Theme) {
        let rect = draw_centered_popup(frame, area, 72, 16);
        let inner_w = usize::from(rect.width.saturating_sub(4)).max(1);
        let mut lines = dialog_lines(&self.body, inner_w);
        lines.push(Line::raw(""));
        let confirm_style = if self.focus_confirm {
            theme.button_focused()
        } else {
            theme.button_idle()
        };
        let cancel_style = if !self.focus_confirm {
            theme.button_focused()
        } else {
            theme.button_idle()
        };
        let buttons = Line::from(vec![
            Span::raw(" "),
            Span::styled(format!("[ {} ]", self.confirm_label), confirm_style),
            Span::raw("   "),
            Span::styled(format!("[ {} ]", self.cancel_label), cancel_style),
        ]);

        // The decision stays visible even for a long resolved path.
        let inner_h = usize::from(rect.height.saturating_sub(3)).max(1);
        let max_scroll = lines.len().saturating_sub(inner_h).min(u16::MAX as usize) as u16;
        self.scroll = self.scroll.min(max_scroll);

        let block = Block::default()
            .title(format!(" {} ", sanitize(&self.title)))
            .borders(Borders::ALL)
            .border_style(theme.warn());
        let inner = block.inner(rect);
        frame.render_widget(block, rect);
        let body = Rect::new(inner.x, inner.y, inner.width, inner_h as u16);
        frame.render_widget(Paragraph::new(lines).scroll((self.scroll, 0)), body);
        frame.render_widget(buttons, Rect::new(inner.x, body.bottom(), inner.width, 1));
    }
}

/// Modal single-line path input dialog (used for CLI path and Save Report).
#[derive(Clone, Debug)]
pub struct PathDialog {
    pub title: String,
    pub prompt: String,
    pub placeholder: String,
    pub input: TextInput,
    pub error: Option<String>,
    pub busy: bool,
}

impl PathDialog {
    pub fn new(
        title: impl Into<String>,
        prompt: impl Into<String>,
        initial: impl Into<String>,
        placeholder: impl Into<String>,
    ) -> Self {
        Self {
            title: title.into(),
            prompt: prompt.into(),
            placeholder: placeholder.into(),
            input: TextInput::new(initial),
            error: None,
            busy: false,
        }
    }

    pub fn changed(&self) -> bool {
        !self.input.value().is_empty()
    }

    /// Returns `Some(Some(path))` on submit, `Some(None)` on cancel, `None` while editing.
    pub fn handle_key(&mut self, key: KeyEvent) -> Option<Option<String>> {
        if self.busy {
            return None;
        }
        match key.code {
            KeyCode::Esc => Some(None),
            KeyCode::Enter => {
                let trimmed = self.input.value().trim().to_owned();
                if trimmed.is_empty() {
                    self.error = Some("Enter a file path.".to_owned());
                    None
                } else {
                    self.error = None;
                    Some(Some(trimmed))
                }
            }
            _ => {
                if self.input.handle_key(key) {
                    self.error = None;
                }
                None
            }
        }
    }

    pub fn paste(&mut self, raw: &str) {
        if !self.busy && self.input.paste(raw) {
            self.error = None;
        }
    }

    pub fn draw(&self, frame: &mut Frame<'_>, area: Rect, theme: Theme) {
        let rect = draw_centered_popup(frame, area, 72, 11);
        let inner_w = usize::from(rect.width.saturating_sub(4)).max(10);
        let mut lines: Vec<Line<'static>> = Vec::new();
        for wrapped in wrap_line(&sanitize(&self.prompt), inner_w) {
            lines.push(Line::raw(format!(" {wrapped}")));
        }
        lines.push(Line::raw(""));
        let mut row = vec![Span::raw(" ")];
        row.extend(self.input.render_spans(
            inner_w.saturating_sub(2),
            !self.busy,
            &self.placeholder,
            theme,
        ));
        lines.push(Line::from(row));
        lines.push(Line::raw(""));
        if self.busy {
            lines.push(Line::styled(" Checking path...", theme.warn()));
        } else if let Some(err) = &self.error {
            for wrapped in wrap_line(&sanitize(err), inner_w) {
                lines.push(Line::styled(format!(" {wrapped}"), theme.alert()));
            }
        } else {
            lines.push(Line::styled(
                " Enter to continue · Esc to cancel",
                theme.muted(),
            ));
        }

        let block = Block::default()
            .title(format!(" {} ", sanitize(&self.title)))
            .borders(Borders::ALL)
            .border_style(theme.focus_label());
        frame.render_widget(Paragraph::new(lines).block(block), rect);
    }
}

/// Scrollable, sanitized text.
#[derive(Clone, Debug)]
pub struct TextViewerDialog {
    pub title: String,
    pub text: String,
    pub scroll: usize,
    pub max_scroll: usize,
    pub page_height: usize,
    pub action_hint: Option<String>,
}

impl TextViewerDialog {
    pub fn new(
        title: impl Into<String>,
        text: impl Into<String>,
        action_hint: Option<String>,
    ) -> Self {
        Self {
            title: title.into(),
            text: text.into(),
            scroll: 0,
            max_scroll: 0,
            page_height: 12,
            action_hint,
        }
    }

    pub fn scroll_key(&mut self, code: KeyCode) {
        match code {
            KeyCode::Up | KeyCode::Char('k') => self.scroll_by(-1),
            KeyCode::Down | KeyCode::Char('j') => self.scroll_by(1),
            KeyCode::PageUp => self.scroll_by(-((self.page_height / 2).max(1) as isize)),
            KeyCode::PageDown => self.scroll_by((self.page_height / 2).max(1) as isize),
            KeyCode::Home => self.scroll = 0,
            KeyCode::End => self.scroll = self.max_scroll,
            _ => {}
        }
    }

    fn scroll_by(&mut self, delta: isize) {
        self.scroll = self
            .scroll
            .saturating_add_signed(delta)
            .min(self.max_scroll);
    }

    pub fn draw(&mut self, frame: &mut Frame<'_>, area: Rect, theme: Theme) {
        let rect = draw_centered_popup(frame, area, 76, area.height.saturating_sub(2).max(12));
        let inner_w = usize::from(rect.width.saturating_sub(4)).max(10);
        let inner_h = usize::from(rect.height.saturating_sub(3)).max(3);

        let lines = dialog_lines(&self.text, inner_w);
        let total = lines.len();
        self.max_scroll = total.saturating_sub(inner_h);
        self.page_height = inner_h;
        self.scroll = self.scroll.min(self.max_scroll);

        let pos = if total > inner_h {
            let start = self.scroll + 1;
            let end = (self.scroll + inner_h).min(total);
            format!(" ({start}-{end}/{total})")
        } else {
            String::new()
        };
        let block = Block::default()
            .title(format!(" {}{pos} ", sanitize(&self.title)))
            .borders(Borders::ALL)
            .border_style(theme.focus_label());
        let inner = block.inner(rect);
        frame.render_widget(block, rect);

        let body_area = Rect::new(
            inner.x,
            inner.y,
            inner.width,
            inner.height.saturating_sub(1),
        );
        let hint_area = Rect::new(
            inner.x,
            inner.y + inner.height.saturating_sub(1),
            inner.width,
            1,
        );
        frame.render_widget(
            Paragraph::new(
                lines
                    .into_iter()
                    .skip(self.scroll)
                    .take(inner_h)
                    .collect::<Vec<_>>(),
            ),
            body_area,
        );

        let hint = self
            .action_hint
            .as_deref()
            .unwrap_or("Up/Down scroll · Esc close");
        frame.render_widget(
            Paragraph::new(Line::styled(
                truncate_width(&format!(" {hint}"), usize::from(hint_area.width)),
                theme.muted(),
            )),
            hint_area,
        );
    }
}

/// Searchable IANA time zone picker over `mms_scheduler::zones()`.
#[derive(Clone, Debug)]
pub struct ZonePickerDialog {
    pub filter: TextInput,
    all: Vec<String>,
    filtered: Vec<String>,
    pub selected: usize,
    pub scroll: u16,
}

impl ZonePickerDialog {
    pub fn open(current: &str) -> Self {
        let all = mms_scheduler::zones();
        let mut picker = Self {
            filter: TextInput::new(""),
            filtered: all.clone(),
            all,
            selected: 0,
            scroll: 0,
        };
        if let Some(pos) = picker
            .filtered
            .iter()
            .position(|z| z.eq_ignore_ascii_case(current.trim()))
        {
            picker.selected = pos;
        }
        picker
    }

    fn refilter(&mut self) {
        let needle = self.filter.value().trim().to_ascii_lowercase();
        self.filtered = if needle.is_empty() {
            self.all.clone()
        } else {
            self.all
                .iter()
                .filter(|z| z.to_ascii_lowercase().contains(&needle))
                .cloned()
                .collect()
        };
        self.selected = 0;
        self.scroll = 0;
    }

    /// Returns `Some(Some(zone))` when chosen, `Some(None)` on cancel, `None` while open.
    pub fn handle_key(&mut self, key: KeyEvent) -> Option<Option<String>> {
        match key.code {
            KeyCode::Esc => Some(None),
            KeyCode::Enter => self.filtered.get(self.selected).cloned().map(Some),
            KeyCode::Up => {
                self.selected = self.selected.saturating_sub(1);
                None
            }
            KeyCode::Down => {
                if self.selected + 1 < self.filtered.len() {
                    self.selected += 1;
                }
                None
            }
            KeyCode::PageUp => {
                self.selected = self.selected.saturating_sub(8);
                None
            }
            KeyCode::PageDown => {
                if !self.filtered.is_empty() {
                    self.selected = (self.selected + 8).min(self.filtered.len() - 1);
                }
                None
            }
            _ => {
                if self.filter.handle_key(key) {
                    self.refilter();
                }
                None
            }
        }
    }

    pub fn paste(&mut self, raw: &str) {
        if self.filter.paste(raw) {
            self.refilter();
        }
    }

    pub fn draw(&mut self, frame: &mut Frame<'_>, area: Rect, theme: Theme) {
        let rect = draw_centered_popup(frame, area, 60, area.height.saturating_sub(2).max(12));
        let block = Block::default()
            .title(" Choose time zone ")
            .borders(Borders::ALL)
            .border_style(theme.focus_label());
        let inner = block.inner(rect);
        frame.render_widget(block, rect);

        let inner_w = usize::from(inner.width).max(10);
        let list_h = usize::from(inner.height.saturating_sub(3)).max(1);
        adjust_scroll(
            &mut self.scroll,
            self.selected,
            self.selected + 1,
            list_h,
            self.filtered.len(),
        );

        let mut filter_spans = vec![Span::styled(" Search: ", theme.focus_label())];
        filter_spans.extend(self.filter.render_spans(
            inner_w.saturating_sub(11),
            true,
            "type to filter (e.g. Berlin)",
            theme,
        ));
        frame.render_widget(
            Paragraph::new(Line::from(filter_spans)),
            Rect::new(inner.x, inner.y, inner.width, 1),
        );

        let list_area = Rect::new(inner.x, inner.y + 1, inner.width, list_h as u16);
        let mut lines: Vec<Line<'static>> = Vec::new();
        if self.filtered.is_empty() {
            lines.push(Line::styled(" No matching time zones.", theme.muted()));
        } else {
            for (idx, zone) in self.filtered.iter().enumerate() {
                let active = idx == self.selected;
                let marker = if active { "> " } else { "  " };
                let style = if active {
                    theme.selected_row()
                } else {
                    Style::default()
                };
                lines.push(Line::styled(
                    truncate_width(&format!("{marker}{zone}"), inner_w),
                    style,
                ));
            }
        }
        frame.render_widget(Paragraph::new(lines).scroll((self.scroll, 0)), list_area);

        let hint_area = Rect::new(
            inner.x,
            inner.y + inner.height.saturating_sub(1),
            inner.width,
            1,
        );
        frame.render_widget(
            Paragraph::new(Line::styled(
                truncate_width(
                    &format!(
                        " {} matches · Up/Down select · Enter choose · Esc cancel",
                        self.filtered.len()
                    ),
                    inner_w,
                ),
                theme.muted(),
            )),
            hint_area,
        );
    }
}
