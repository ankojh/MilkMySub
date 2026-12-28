//! Keep the choices that were shown, even if a provider refreshes while typing.
use super::account_label;
use crate::{
    activity::task_text,
    engine::QueueOp,
    live::{
        dialogs::draw_centered_popup,
        text::{Theme, sanitize, truncate_width, wrap_line},
        widgets::TextInput,
    },
};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use mms_dispatch::{Account, LimitsForm, QueueView, Queued, TaskForm};
use mms_storage::TaskKind;
use ratatui::{
    Frame,
    layout::Rect,
    text::{Line, Span},
    widgets::{Block, Borders, Paragraph},
};

const KINDS: [TaskKind; 3] = [
    TaskKind::ReviewDiff,
    TaskKind::SummarizeReport,
    TaskKind::DraftTestPlan,
];
const LIMITS: [(&str, &str); 5] = [
    ("reset_minutes", "Minutes until short reset, less than"),
    ("short_left", "Short limit left (%), more than"),
    ("idle_minutes", "Minutes away from computer, at least"),
    (
        "long_left",
        "Each weekly or longer limit left (%), more than",
    ),
    ("result_days", "Delete results after this many days"),
];

struct Task {
    id: Option<i64>,
    accounts: Vec<Account>,
    account: Option<usize>,
    kind: usize,
    minutes: TextInput,
    most_minutes: u16,
    margin: u64,
    kb: usize,
}

enum Draft {
    Limits([TextInput; 5]),
    Task(Task),
}

pub struct Form {
    draft: Draft,
    focus: usize,
    pub dirty: bool,
    error: Option<String>,
}

pub enum Submit {
    Save(QueueOp),
    Pick(TaskForm),
}

impl Form {
    pub fn task(view: &QueueView, task: Option<&Queued>) -> Self {
        let accounts = view.accounts.clone();
        let account = match task {
            Some(t) => accounts
                .iter()
                .position(|a| a.pool == t.pool && a.provider == t.provider),
            None => (accounts.len() == 1).then_some(0),
        };
        Self {
            draft: Draft::Task(Task {
                id: task.map(|t| t.id),
                accounts,
                account,
                kind: task
                    .and_then(|t| KINDS.iter().position(|k| *k == t.kind))
                    .unwrap_or(0),
                minutes: TextInput::new(task.map_or(10, |t| t.minutes).to_string()),
                most_minutes: view.most_minutes,
                margin: view.margin_minutes,
                kb: view.most_bytes / 1024,
            }),
            focus: 0,
            dirty: false,
            error: None,
        }
    }

    pub fn limits(form: &LimitsForm) -> Self {
        let fields = [
            &form.reset_minutes,
            &form.short_left,
            &form.idle_minutes,
            &form.long_left,
            &form.result_days,
        ];
        Self {
            draft: Draft::Limits(fields.map(TextInput::new)),
            focus: 0,
            dirty: false,
            error: None,
        }
    }

    fn input(&mut self) -> Option<&mut TextInput> {
        match &mut self.draft {
            Draft::Task(t) if self.focus == 2 => Some(&mut t.minutes),
            Draft::Task(_) => None,
            Draft::Limits(fields) => fields.get_mut(self.focus),
        }
    }

    pub fn paste(&mut self, raw: &str) -> bool {
        let changed = self.input().is_some_and(|i| i.paste(raw));
        if changed {
            self.dirty = true;
            self.error = None;
        }
        changed
    }

    pub fn refused(&mut self, field: &str, message: String) {
        let target = match self.draft {
            Draft::Task(_) => match field {
                "minutes" => Some(2),
                "pool" => Some(1),
                _ => None,
            },
            Draft::Limits(_) => LIMITS.iter().position(|(key, _)| *key == field),
        };
        if let Some(index) = target {
            self.focus = index;
        }
        self.error = Some(message);
    }

    fn submit(&mut self) -> Option<Submit> {
        match &self.draft {
            Draft::Limits([reset, short, idle, long, days]) => {
                Some(Submit::Save(QueueOp::Limits(LimitsForm {
                    reset_minutes: reset.value().into(),
                    short_left: short.value().into(),
                    idle_minutes: idle.value().into(),
                    long_left: long.value().into(),
                    result_days: days.value().into(),
                })))
            }
            Draft::Task(t) => {
                let Some(account) = t.account.and_then(|i| t.accounts.get(i)) else {
                    self.refused(
                        "pool",
                        "Choose a subscription with the left or right arrow.".into(),
                    );
                    return None;
                };
                let form = TaskForm {
                    kind: KINDS[t.kind],
                    provider: account.provider,
                    pool: account.pool,
                    minutes: t.minutes.value().into(),
                };
                Some(match t.id {
                    Some(id) => Submit::Save(QueueOp::Edit(id, form)),
                    None => Submit::Pick(form),
                })
            }
        }
    }

    pub fn key(&mut self, key: KeyEvent) -> Option<Submit> {
        let count = self.button_index() + 1;
        let previous = key.code == KeyCode::Left;
        let cycle = |index, n| {
            if previous {
                (index + n - 1) % n
            } else {
                (index + 1) % n
            }
        };
        match key.code {
            KeyCode::BackTab | KeyCode::Up => self.focus = (self.focus + count - 1) % count,
            KeyCode::Tab | KeyCode::Down => self.focus = (self.focus + 1) % count,
            KeyCode::Enter => return self.submit(),
            KeyCode::Char('s') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                return self.submit();
            }
            KeyCode::Char(' ') if self.focus == count - 1 => return self.submit(),
            KeyCode::Left | KeyCode::Right | KeyCode::Char(' ')
                if matches!(self.draft, Draft::Task(_)) && self.focus < 2 =>
            {
                if let Draft::Task(t) = &mut self.draft {
                    if self.focus == 0 {
                        t.kind = cycle(t.kind, KINDS.len());
                    } else if !t.accounts.is_empty() {
                        let n = t.accounts.len();
                        t.account = Some(
                            t.account
                                .map_or(if previous { n - 1 } else { 0 }, |i| cycle(i, n)),
                        );
                    }
                    self.dirty = true;
                    self.error = None;
                }
            }
            _ => {
                if self.input().is_some_and(|i| i.handle_key(key)) {
                    self.dirty = true;
                    self.error = None;
                }
            }
        }
        None
    }

    pub fn hints(&self) -> Vec<(&'static str, &'static str)> {
        let mut hints = vec![("↑↓/Tab", "field")];
        if matches!(self.draft, Draft::Task(_)) && self.focus < 2 {
            hints.push(("←→", "change"));
        } else if self.focus < self.button_index() {
            hints.push(("Ctrl+U", "clear"));
        }
        hints.extend([("Enter", self.action()), ("Esc", "back")]);
        hints
    }

    fn button_index(&self) -> usize {
        match self.draft {
            Draft::Task(_) => 3,
            Draft::Limits(_) => LIMITS.len(),
        }
    }

    fn action(&self) -> &'static str {
        match &self.draft {
            Draft::Task(t) if t.id.is_none() => "Choose file",
            Draft::Task(_) => "Save task",
            Draft::Limits(_) => "Save limits",
        }
    }

    pub fn draw(&self, frame: &mut Frame<'_>, area: Rect, theme: Theme) {
        let rect = draw_centered_popup(frame, area, 76, 18);
        let width = usize::from(rect.width.saturating_sub(4));
        let mut lines = vec![];
        let label = |i, text: &str, pad| {
            let active = self.focus == i;
            let marker = if active { ">" } else { " " };
            Span::styled(
                format!("{marker} {text:<pad$}"),
                if active {
                    theme.focus_label()
                } else {
                    theme.muted()
                },
            )
        };
        let mut notes = vec![];
        let title = match &self.draft {
            Draft::Limits(fields) => {
                for (i, (field, (_, name))) in fields.iter().zip(LIMITS).enumerate() {
                    let mut row = vec![label(i, name, 49)];
                    row.extend(field.render_spans(7, self.focus == i, "", theme));
                    lines.push(Line::from(row));
                }
                notes.push("Minutes 1–1440 · Percentages 0–99 · Days 1–90".to_owned());
                notes.push("Saving deletes older results immediately.".to_owned());
                " Queue limits "
            }
            Draft::Task(t) => {
                let name = t
                    .account
                    .and_then(|i| t.accounts.get(i))
                    .map(account_label)
                    .unwrap_or_else(|| "Choose a subscription".into());
                for (i, name, value) in [
                    (0, "Task", task_text(KINDS[t.kind])),
                    (1, "Subscription", name.as_str()),
                ] {
                    lines.push(Line::from(vec![
                        label(i, name, 15),
                        Span::raw(format!(
                            "< {} >",
                            truncate_width(value, width.saturating_sub(21))
                        )),
                    ]));
                }
                let mut row = vec![label(2, "Time limit", 15)];
                row.extend(t.minutes.render_spans(6, self.focus == 2, "", theme));
                row.push(Span::raw(format!(" minutes (1–{})", t.most_minutes)));
                lines.push(Line::from(row));
                notes.push(format!(
                    "Tasks must finish {} minutes before the short limit resets.",
                    t.margin
                ));
                if t.id.is_some() {
                    notes.push("Saving ends approval. Read the task again to approve it.".into());
                    " Edit task "
                } else {
                    notes.push(format!(
                        "Next, enter a path to one UTF-8 text file, up to {} KB.",
                        t.kb
                    ));
                    notes.push("mms keeps a copy. Later changes to the original are ignored. Use f Replace file to update the copy.".into());
                    " Add a task "
                }
            }
        };
        lines.push(Line::raw(""));
        for note in notes {
            lines.extend(
                wrap_line(&note, width)
                    .into_iter()
                    .map(|s| Line::styled(format!(" {s}"), theme.muted())),
            );
        }
        lines.push(Line::raw(""));
        let style = if self.focus == self.button_index() {
            theme.button_focused()
        } else {
            theme.button_idle()
        };
        lines.push(Line::styled(format!(" [ {} ]", self.action()), style));
        if let Some(error) = &self.error {
            lines.extend(
                wrap_line(&sanitize(error), width)
                    .into_iter()
                    .map(|s| Line::styled(format!(" {s}"), theme.alert())),
            );
        }
        let block = Block::default()
            .title(title)
            .borders(Borders::ALL)
            .border_style(theme.focus_label());
        frame.render_widget(Paragraph::new(lines).block(block), rect);
    }
}
