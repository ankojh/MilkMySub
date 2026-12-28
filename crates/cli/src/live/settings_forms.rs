//! Settings drafts are copied once, when opened. A refresh never edits them.
use super::{
    dialogs::{ConfirmDialog, draw_centered_popup},
    next_id,
    settings_modals::{ConfirmKind, ModalResult, SettingsModals},
    text::Theme,
    widgets::TextInput,
};
use crate::{engine::EngineCommand, retention};
use crossterm::event::{KeyCode, KeyEvent};
use mms_dispatch::{Choices, Chosen};
use ratatui::{
    Frame,
    layout::Rect,
    text::{Line, Span},
    widgets::{Block, Borders, Paragraph},
};

#[derive(Clone, Copy, PartialEq)]
enum Field {
    Quiet,
    From,
    Until,
    Details,
    Days,
    Save,
}

pub struct SettingsForm {
    focus: Field,
    original: Choices,
    quiet: bool,
    from: TextInput,
    until: TextInput,
    details: bool,
    days: Option<TextInput>,
    error: Option<String>,
}

impl SettingsForm {
    pub fn open(choices: &Choices, history: bool) -> Self {
        let (from, until) = choices
            .quiet
            .clone()
            .unwrap_or_else(|| ("22:00".into(), "07:00".into()));
        Self {
            focus: if history { Field::Days } else { Field::Quiet },
            original: choices.clone(),
            quiet: choices.quiet.is_some(),
            from: TextInput::new(from),
            until: TextInput::new(until),
            details: choices.details,
            days: history.then(|| TextInput::new(choices.retention_days.to_string())),
            error: None,
        }
    }

    fn input(&mut self) -> Option<&mut TextInput> {
        match self.focus {
            Field::From => Some(&mut self.from),
            Field::Until => Some(&mut self.until),
            Field::Days => self.days.as_mut(),
            _ => None,
        }
    }

    pub fn paste(&mut self, raw: &str) -> bool {
        let changed = self.input().is_some_and(|i| i.paste(raw));
        if changed {
            self.error = None;
        }
        changed
    }

    fn changed(&self) -> bool {
        if let Some(days) = &self.days {
            return days.value() != self.original.retention_days.to_string();
        }
        let (from, until) = self
            .original
            .quiet
            .as_ref()
            .map(|(a, b)| (a.as_str(), b.as_str()))
            .unwrap_or(("22:00", "07:00"));
        self.quiet != self.original.quiet.is_some()
            || self.details != self.original.details
            || self.from.value() != from
            || self.until.value() != until
    }

    pub fn handle_key(
        &mut self,
        key: KeyEvent,
        modals: &mut SettingsModals,
        current: Option<&Choices>,
    ) -> ModalResult {
        use Field::*;
        let order: &[_] = if self.days.is_some() {
            &[Days, Save]
        } else if self.quiet {
            &[Quiet, From, Until, Details, Save]
        } else {
            &[Quiet, Details, Save]
        };
        let index = order.iter().position(|f| *f == self.focus).unwrap_or(0);
        match key.code {
            KeyCode::Esc => {
                if !self.changed() {
                    return ModalResult::CloseForm;
                }
                modals.open_confirm(
                    ConfirmDialog::discard("settings"),
                    ConfirmKind::DiscardSettings,
                );
            }
            KeyCode::Up | KeyCode::BackTab => {
                self.focus = order[(index + order.len() - 1) % order.len()]
            }
            KeyCode::Down | KeyCode::Tab => self.focus = order[(index + 1) % order.len()],
            KeyCode::Char(' ') | KeyCode::Enter if self.focus == Quiet => self.quiet = !self.quiet,
            KeyCode::Char(' ') | KeyCode::Enter if self.focus == Details => {
                self.details = !self.details
            }
            KeyCode::Enter => return self.submit(modals, current),
            _ => {
                if let Some(input) = self.input() {
                    input.handle_key(key);
                }
            }
        }
        self.error = None;
        ModalResult::None
    }

    fn submit(&mut self, modals: &mut SettingsModals, current: Option<&Choices>) -> ModalResult {
        let Some(current) = current else {
            self.error = Some("Can't read settings. Check local storage.".into());
            return ModalResult::None;
        };
        let request_id = next_id();
        if let Some(input) = &self.days {
            let Ok(days) = input.value().trim().parse::<u16>() else {
                self.error = Some("Enter a whole number from 0 to 65535.".into());
                return ModalResult::None;
            };
            if days < current.retention_days {
                modals.open_confirm(
                    ConfirmDialog::new(
                        "Keep less history?",
                        retention::retention_delete_warning(current.retention_days, days),
                        "Delete older history",
                        "Cancel",
                    ),
                    ConfirmKind::ShortenRetention { days },
                );
                return ModalResult::None;
            }
            return ModalResult::Send(EngineCommand::SetRetention {
                days,
                request_id,
                confirmed: false,
            });
        }
        let quiet = if self.quiet {
            let from = self.from.value();
            let until = self.until.value();
            let valid = |s: &str| {
                time::Time::parse(s, time::macros::format_description!("[hour]:[minute]")).is_ok()
            };
            if !valid(from) || !valid(until) || from == until {
                self.error =
                    Some("Enter two different times as HH:MM, from 00:00 to 23:59.".into());
                return ModalResult::None;
            }
            Some((from.to_owned(), until.to_owned()))
        } else {
            None
        };
        ModalResult::Send(EngineCommand::SaveReminders {
            chosen: Chosen {
                quiet,
                details: self.details,
            },
            request_id,
        })
    }

    pub fn show_error(&mut self, message: String) {
        self.error = Some(message);
    }

    pub fn hints(&self) -> Vec<(&'static str, &'static str)> {
        let mut hints = vec![("Up/Down", "field")];
        if matches!(self.focus, Field::Quiet | Field::Details) {
            hints.push(("Space", "toggle"));
        } else {
            hints.push(("Enter", "save"));
        }
        if matches!(self.focus, Field::From | Field::Until | Field::Days) {
            hints.push(("Ctrl+U", "clear"));
        }
        hints.push(("Esc", "back"));
        hints
    }

    pub fn draw(&self, frame: &mut Frame<'_>, area: Rect, theme: Theme) {
        use Field::*;
        let rect = draw_centered_popup(frame, area, 70, 14);
        let mut lines = vec![];
        let label = |field| {
            if self.focus == field {
                theme.button_focused()
            } else {
                theme.button_idle()
            }
        };
        let check = |on| if on { "[x]" } else { "[ ]" };
        let field = |name: &'static str, input: &TextInput, field| {
            let mut spans = vec![Span::raw(name)];
            spans.extend(input.render_spans(8, self.focus == field, "", theme));
            Line::from(spans)
        };
        let title = if let Some(days) = &self.days {
            lines.push(field(" Keep usage history for (days) ", days, Days));
            lines.push(Line::raw(""));
            lines.push(Line::raw(" Enter 0 to delete history and stop recording."));
            lines.push(Line::raw(
                " Shortening this period deletes older readings immediately.",
            ));
            " History "
        } else {
            lines.push(Line::styled(
                format!(" {} Quiet hours", check(self.quiet)),
                label(Quiet),
            ));
            if self.quiet {
                lines.push(field(" From  ", &self.from, From));
                lines.push(field(" Until ", &self.until, Until));
            }
            lines.push(Line::raw(
                " Uses each schedule's time zone. Can cross midnight.",
            ));
            lines.push(Line::raw(" Late reminders appear only if they still help."));
            lines.push(Line::raw(""));
            lines.push(Line::styled(
                format!(
                    " {} Name the CLI and time in desktop notifications",
                    check(self.details)
                ),
                label(Details),
            ));
            lines.push(Line::raw(
                " The terminal always shows both and rings the bell.",
            ));
            " Reminders "
        };
        lines.push(Line::raw(""));
        lines.push(Line::styled(" [ Save ]", label(Save)));
        if let Some(error) = &self.error {
            lines.push(Line::styled(format!(" {error}"), theme.alert()));
        }
        frame.render_widget(
            Paragraph::new(lines).block(
                Block::default()
                    .title(title)
                    .borders(Borders::ALL)
                    .border_style(theme.focus_label()),
            ),
            rect,
        );
    }
}
