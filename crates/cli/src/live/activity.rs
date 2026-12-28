//! Live Activity tab with inline filters (provider, outcome, workday range)
//! and incremental "show more" loading.
use super::dialogs::ConfirmDialog;
use crate::{
    activity::{self, ALL_OUTCOMES},
    engine::{ACTIVITY_PAGE_STEP, DEFAULT_ACTIVITY_LIMIT, EngineCommand, LiveData},
    format::{ALL_PROVIDERS, provider_name},
    live::{
        text::{Theme, sanitize, sanitize_lines, wrap_line},
        widgets::TextInput,
    },
};
use crossterm::event::{KeyCode, KeyEvent};
use mms_domain::ProviderId;
use mms_storage::{Filter, Outcome};
use ratatui::{
    style::Style,
    text::{Line, Span},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FilterField {
    Provider,
    Outcome,
    From,
    Until,
    Apply,
    Clear,
}

impl FilterField {
    const ALL: [Self; 6] = [
        Self::Provider,
        Self::Outcome,
        Self::From,
        Self::Until,
        Self::Apply,
        Self::Clear,
    ];

    fn next(self) -> Self {
        let idx = Self::ALL.iter().position(|&f| f == self).unwrap_or(0);
        Self::ALL[(idx + 1) % Self::ALL.len()]
    }

    fn prev(self) -> Self {
        let idx = Self::ALL.iter().position(|&f| f == self).unwrap_or(0);
        Self::ALL[(idx + Self::ALL.len() - 1) % Self::ALL.len()]
    }
}

#[derive(Debug)]
pub struct ActivityState {
    pub editing_filter: bool,
    original: Filter,
    pub discard: Option<ConfirmDialog>,
    focus: FilterField,
    provider: Option<ProviderId>,
    outcome: Option<Outcome>,
    from: TextInput,
    until: TextInput,
    error: Option<String>,
}

impl Default for ActivityState {
    fn default() -> Self {
        Self {
            editing_filter: false,
            original: Filter::default(),
            discard: None,
            focus: FilterField::Provider,
            provider: None,
            outcome: None,
            from: TextInput::default(),
            until: TextInput::default(),
            error: None,
        }
    }
}

impl ActivityState {
    pub fn open_filter(&mut self, current: &Filter) {
        self.editing_filter = true;
        self.original = current.clone();
        self.focus = FilterField::Provider;
        self.provider = current.provider;
        self.outcome = current.outcome;
        self.from.set(current.from.as_deref().unwrap_or(""));
        self.until.set(current.until.as_deref().unwrap_or(""));
        self.error = None;
    }

    pub fn paste(&mut self, raw: &str) -> bool {
        if !self.editing_filter || self.discard.is_some() {
            return false;
        }
        match self.focus {
            FilterField::From => {
                self.error = None;
                self.from.paste(raw)
            }
            FilterField::Until => {
                self.error = None;
                self.until.paste(raw)
            }
            _ => false,
        }
    }

    /// Handles a key while the Activity tab is active. Returns `Some(cmd)` to
    /// dispatch to the engine, or `None`. Sets `handled = true` when the key
    /// was consumed by the tab.
    pub fn handle_key(
        &mut self,
        key: KeyEvent,
        data: &LiveData,
        handled: &mut bool,
    ) -> Option<EngineCommand> {
        if self.editing_filter {
            *handled = true;
            return self.handle_filter_key(key);
        }

        match key.code {
            KeyCode::Char('f') => {
                *handled = true;
                self.open_filter(&data.activity_filter);
                None
            }
            KeyCode::Char('c') if activity::is_filtered(&data.activity_filter) => {
                *handled = true;
                Some(EngineCommand::SetActivityQuery {
                    filter: Filter::default(),
                    limit: DEFAULT_ACTIVITY_LIMIT,
                })
            }
            KeyCode::Char('m') if data.activity.as_ref().is_some_and(|r| r.more) => {
                *handled = true;
                Some(EngineCommand::SetActivityQuery {
                    filter: data.activity_filter.clone(),
                    limit: data.activity_limit.saturating_add(ACTIVITY_PAGE_STEP),
                })
            }
            _ => None,
        }
    }

    fn handle_filter_key(&mut self, key: KeyEvent) -> Option<EngineCommand> {
        if let Some(dialog) = &mut self.discard {
            if let Some(yes) = dialog.handle_key(key) {
                self.discard = None;
                self.editing_filter = !yes;
            }
            return None;
        }
        match key.code {
            KeyCode::Esc => {
                if self.original.provider != self.provider
                    || self.original.outcome != self.outcome
                    || self.original.from.as_deref().unwrap_or_default() != self.from.value()
                    || self.original.until.as_deref().unwrap_or_default() != self.until.value()
                {
                    self.discard = Some(ConfirmDialog::discard("the activity filter"));
                    return None;
                }
                self.editing_filter = false;
                self.error = None;
                return None;
            }
            KeyCode::Tab | KeyCode::Down => {
                self.focus = self.focus.next();
                return None;
            }
            KeyCode::BackTab | KeyCode::Up => {
                self.focus = self.focus.prev();
                return None;
            }
            _ => {}
        }

        match self.focus {
            FilterField::Provider => match key.code {
                KeyCode::Left => {
                    self.provider = cycle_opt(&ALL_PROVIDERS, self.provider, false);
                    None
                }
                KeyCode::Right | KeyCode::Char(' ') => {
                    self.provider = cycle_opt(&ALL_PROVIDERS, self.provider, true);
                    None
                }
                KeyCode::Enter => self.try_apply(),
                _ => None,
            },
            FilterField::Outcome => match key.code {
                KeyCode::Left => {
                    self.outcome = cycle_opt(&ALL_OUTCOMES, self.outcome, false);
                    None
                }
                KeyCode::Right | KeyCode::Char(' ') => {
                    self.outcome = cycle_opt(&ALL_OUTCOMES, self.outcome, true);
                    None
                }
                KeyCode::Enter => self.try_apply(),
                _ => None,
            },
            FilterField::From => match key.code {
                KeyCode::Enter => self.try_apply(),
                _ => {
                    if self.from.handle_key(key) {
                        self.error = None;
                    }
                    None
                }
            },
            FilterField::Until => match key.code {
                KeyCode::Enter => self.try_apply(),
                _ => {
                    if self.until.handle_key(key) {
                        self.error = None;
                    }
                    None
                }
            },
            FilterField::Apply => match key.code {
                KeyCode::Enter | KeyCode::Char(' ') => self.try_apply(),
                _ => None,
            },
            FilterField::Clear => match key.code {
                KeyCode::Enter | KeyCode::Char(' ') => {
                    self.provider = None;
                    self.outcome = None;
                    self.from.set("");
                    self.until.set("");
                    self.error = None;
                    self.editing_filter = false;
                    Some(EngineCommand::SetActivityQuery {
                        filter: Filter::default(),
                        limit: DEFAULT_ACTIVITY_LIMIT,
                    })
                }
                _ => None,
            },
        }
    }

    fn try_apply(&mut self) -> Option<EngineCommand> {
        let from = non_empty_trimmed(self.from.value());
        let until = non_empty_trimmed(self.until.value());
        if let Err(err) = activity::validate_date("From", from.as_deref())
            .and_then(|()| activity::validate_date("Until", until.as_deref()))
        {
            self.error = Some(err);
            return None;
        }
        self.error = None;
        self.editing_filter = false;
        Some(EngineCommand::SetActivityQuery {
            filter: Filter {
                provider: self.provider,
                from,
                until,
                outcome: self.outcome,
            },
            limit: DEFAULT_ACTIVITY_LIMIT,
        })
    }

    pub fn footer_hints(&self, data: &LiveData) -> Vec<(&'static str, &'static str)> {
        if self.editing_filter {
            if self.discard.is_some() {
                return ConfirmDialog::hints();
            }
            return match self.focus {
                FilterField::Provider | FilterField::Outcome => vec![
                    ("Up/Down", "field"),
                    ("Left/Right", "change"),
                    ("Enter", "apply"),
                    ("Esc", "cancel"),
                ],
                FilterField::From | FilterField::Until => {
                    vec![("Up/Down", "field"), ("Enter", "apply"), ("Esc", "cancel")]
                }
                FilterField::Apply | FilterField::Clear => {
                    vec![("Up/Down", "field"), ("Enter", "select"), ("Esc", "cancel")]
                }
            };
        }
        let mut hints = vec![("f", "filter")];
        if activity::is_filtered(&data.activity_filter) {
            hints.push(("c", "clear filter"));
        }
        if data.activity.as_ref().is_some_and(|r| r.more) {
            hints.push(("m", "show more"));
        }
        hints
    }

    /// Renders Activity tab lines and returns the focused line range (if editing filter).
    pub fn build_lines(
        &self,
        data: &LiveData,
        width: usize,
        theme: Theme,
    ) -> (Vec<Line<'static>>, Option<(usize, usize)>) {
        let mut lines: Vec<Line<'static>> = Vec::new();
        let mut focus_range: Option<(usize, usize)> = None;

        if self.editing_filter {
            lines.push(Line::styled("Filter activity", theme.heading()));
            let provider_val = self.provider.map(provider_name).unwrap_or("All providers");
            let outcome_val = self
                .outcome
                .map(activity::outcome_text)
                .unwrap_or("All outcomes");

            let r_prov = lines.len();
            lines.push(cycle_line(
                "Provider: ",
                provider_val,
                self.focus == FilterField::Provider,
                theme,
            ));
            if self.focus == FilterField::Provider {
                focus_range = Some((r_prov, r_prov + 1));
            }

            let r_out = lines.len();
            lines.push(cycle_line(
                "Outcome:  ",
                outcome_val,
                self.focus == FilterField::Outcome,
                theme,
            ));
            if self.focus == FilterField::Outcome {
                focus_range = Some((r_out, r_out + 1));
            }

            let r_from = lines.len();
            let mut from_spans = vec![Span::styled(
                "From:     ",
                if self.focus == FilterField::From {
                    theme.focus_label()
                } else {
                    theme.muted()
                },
            )];
            from_spans.extend(self.from.render_spans(
                14,
                self.focus == FilterField::From,
                "YYYY-MM-DD",
                theme,
            ));
            lines.push(Line::from(from_spans));
            if self.focus == FilterField::From {
                focus_range = Some((r_from, r_from + 1));
            }

            let r_until = lines.len();
            let mut until_spans = vec![Span::styled(
                "Until:    ",
                if self.focus == FilterField::Until {
                    theme.focus_label()
                } else {
                    theme.muted()
                },
            )];
            until_spans.extend(self.until.render_spans(
                14,
                self.focus == FilterField::Until,
                "YYYY-MM-DD",
                theme,
            ));
            lines.push(Line::from(until_spans));
            if self.focus == FilterField::Until {
                focus_range = Some((r_until, r_until + 1));
            }

            if let Some(err) = &self.error {
                for wrapped in wrap_line(&sanitize(err), width) {
                    lines.push(Line::styled(wrapped, theme.alert()));
                }
            }

            let r_btn = lines.len();
            let apply_style = if self.focus == FilterField::Apply {
                theme.button_focused()
            } else {
                theme.button_idle()
            };
            let clear_style = if self.focus == FilterField::Clear {
                theme.button_focused()
            } else {
                theme.button_idle()
            };
            lines.push(Line::from(vec![
                Span::styled("[ Apply filter ]", apply_style),
                Span::raw("  "),
                Span::styled("[ Clear filter ]", clear_style),
            ]));
            if matches!(self.focus, FilterField::Apply | FilterField::Clear) {
                focus_range = Some((r_btn, r_btn + 1));
            }
            lines.push(Line::styled("─".repeat(width), theme.border()));
        } else {
            let summary = format_filter_summary(&data.activity_filter);
            for wrapped in wrap_line(&summary, width) {
                lines.push(Line::styled(wrapped, theme.muted()));
            }
            lines.push(Line::raw(""));
        }

        let Some(rows) = &data.activity else {
            for wrapped in wrap_line("Activity couldn't be read. Check local storage.", width) {
                lines.push(Line::styled(wrapped, theme.alert()));
            }
            return (lines, focus_range);
        };

        let formatted = activity::format_rows(
            rows,
            activity::is_filtered(&data.activity_filter),
            "Press m to show more.",
        );
        for raw in sanitize_lines(&formatted) {
            if raw.is_empty() {
                lines.push(Line::raw(""));
            } else {
                for wrapped in wrap_line(&raw, width) {
                    lines.push(Line::styled(wrapped, Style::default()));
                }
            }
        }
        (lines, focus_range)
    }
}

fn cycle_line(label: &str, value: &str, focused: bool, theme: Theme) -> Line<'static> {
    let label_style = if focused {
        theme.focus_label()
    } else {
        theme.muted()
    };
    let val_style = if focused {
        theme.selected_row()
    } else {
        Style::default()
    };
    Line::from(vec![
        Span::styled(label.to_owned(), label_style),
        Span::styled(format!("< {value} >"), val_style),
    ])
}

fn cycle_opt<T: Copy + PartialEq>(all: &[T], current: Option<T>, forward: bool) -> Option<T> {
    match current {
        None => {
            if forward {
                all.first().copied()
            } else {
                all.last().copied()
            }
        }
        Some(cur) => {
            let idx = all.iter().position(|&x| x == cur).unwrap_or(0);
            if forward {
                all.get(idx + 1).copied()
            } else if idx == 0 {
                None
            } else {
                all.get(idx - 1).copied()
            }
        }
    }
}

fn non_empty_trimmed(raw: &str) -> Option<String> {
    let t = raw.trim();
    if t.is_empty() {
        None
    } else {
        Some(t.to_owned())
    }
}

fn format_filter_summary(filter: &Filter) -> String {
    if !activity::is_filtered(filter) {
        return "Filter: none (press f to filter by provider, outcome, or dates)".to_owned();
    }
    let mut parts = Vec::new();
    if let Some(p) = filter.provider {
        parts.push(format!("provider={}", provider_name(p)));
    }
    if let Some(o) = filter.outcome {
        parts.push(format!("outcome={}", activity::outcome_text(o)));
    }
    if let Some(f) = &filter.from {
        parts.push(format!("from={f}"));
    }
    if let Some(u) = &filter.until {
        parts.push(format!("until={u}"));
    }
    format!("Filter: {} (f edit · c clear)", parts.join(", "))
}
