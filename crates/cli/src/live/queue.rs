//! The task list follows a task id, not a position in the latest snapshot.
mod form;
mod review;
mod view;

use super::{
    dialogs::{ConfirmDialog, PathDialog, TextViewerDialog},
    next_id,
    text::{Theme, sanitize},
};
use crate::{
    activity::task_text,
    engine::{EngineCommand, LiveData, QueueOp, QueueReply, refused_summary},
    format::{format_local_time, provider_name},
};
use crossterm::event::{KeyCode, KeyEvent};
use form::{Form, Submit};
use mms_dispatch::{Account, QueueView, Queued, Refused, TaskForm};
use mms_domain::Field;
use mms_storage::TaskChange;
use ratatui::{Frame, layout::Rect};
use review::Review;

const CONSENT: &str = "Tasks use your allowance, including weekly or monthly limits, even when the short limit resets soon.

At most one task per usage period, only while you are away. Returning stops it. A stop cannot restore allowance already used.

You choose one file per task. mms keeps a local copy. You read and approve each task separately. This does not change your schedules.

No provider can run tasks in this version.";

enum Pick {
    Add(TaskForm),
    Replace(i64),
}

enum Confirm {
    Apply(QueueOp),
    DiscardForm,
    DiscardPath,
}

#[derive(Default)]
pub struct QueueState {
    selected: Option<i64>,
    reveal: bool,
    form: Option<Form>,
    path: Option<(PathDialog, Pick)>,
    confirm: Option<(ConfirmDialog, Confirm)>,
    review: Option<Review>,
    result: Option<TextViewerDialog>,
    pending: Option<u64>,
    reading: bool,
}

impl QueueState {
    pub fn busy(&self) -> bool {
        self.form.is_some()
            || self.path.is_some()
            || self.confirm.is_some()
            || self.review.is_some()
            || self.result.is_some()
            || self.pending.is_some()
    }

    pub fn paste(&mut self, raw: &str) -> bool {
        if self.confirm.is_some() || self.pending.is_some() {
            return false;
        }
        if let Some((path, _)) = &mut self.path {
            path.paste(raw);
            return true;
        }
        self.form.as_mut().is_some_and(|form| form.paste(raw))
    }

    fn send(&mut self, op: QueueOp) -> EngineCommand {
        let request_id = next_id();
        self.pending = Some(request_id);
        self.reading = op.is_read();
        EngineCommand::Queue { request_id, op }
    }

    pub fn done(
        &mut self,
        id: u64,
        result: Result<QueueReply, Refused>,
        data: &LiveData,
    ) -> Option<String> {
        if self.pending != Some(id) {
            return None;
        }
        self.pending = None;
        match result {
            Ok(QueueReply::Review {
                task,
                package,
                changed,
            }) => {
                self.review = Some(Review::new(task, package, changed));
                None
            }
            Ok(QueueReply::Result(result)) => {
                let at = format_local_time(result.at, data.zone.as_deref());
                let cut = if result.cut {
                    "The result was too long. The end was not saved.\n"
                } else {
                    ""
                };
                self.result = Some(TextViewerDialog::new(
                    format!("Result from {at}"),
                    format!(
                        "A model wrote this text. Check it before using it.\n{cut}\n{}",
                        result.text
                    ),
                    None,
                ));
                None
            }
            Ok(saved) => {
                self.form = None;
                self.path = None;
                self.review = None;
                self.reveal = true;
                if let QueueReply::Saved(note) = saved {
                    Some(note.into())
                } else {
                    self.selected = data.queue.as_ref()?.tasks.last().map(|t| t.id);
                    Some("Task added. Press Enter to review the saved copy.".into())
                }
            }
            Err(err) => {
                let field = match &err {
                    Refused::Problems(problems) => problems.first().map(|p| p.field.clone()),
                    _ => None,
                };
                let note = match err {
                    Refused::Outdated | Refused::Moved => {
                        "Task or result changed or disappeared. Reopen it to try again.".into()
                    }
                    other => refused_summary(other),
                };
                if let Some((path, _)) = &mut self.path
                    && (field.as_deref() == Some("input") || self.form.is_none())
                {
                    path.busy = false;
                    path.error = Some(note);
                    return None;
                }
                self.path = None;
                if let Some(form) = &mut self.form {
                    form.refused(field.as_deref().unwrap_or(""), note);
                    return None;
                }
                self.review = None;
                Some(note)
            }
        }
    }

    fn choose_file(&mut self, pick: Pick) {
        let title = match pick {
            Pick::Add(_) => "Add a task",
            Pick::Replace(_) => "Replace file",
        };
        let prompt = match pick {
            Pick::Add(_) => "Enter a path to one text file. Enter saves a local copy for review.",
            Pick::Replace(_) => {
                "Enter a path to one text file. This replaces the saved copy and ends approval."
            }
        };
        self.path = Some((
            PathDialog::new(title, prompt, "", "Path to a text file"),
            pick,
        ));
    }

    fn ask(&mut self, op: QueueOp, title: &str, body: &str, action: &str) {
        self.confirm = Some((
            ConfirmDialog::new(title, body, action, "Cancel"),
            Confirm::Apply(op),
        ));
    }

    fn modal_key(&mut self, key: KeyEvent, data: &LiveData) -> Option<EngineCommand> {
        if self.pending.is_some() {
            if self.reading && key.code == KeyCode::Esc {
                self.pending = None;
            }
        } else if let Some((dialog, _)) = &mut self.confirm {
            let yes = dialog.handle_key(key)?;
            let (_, what) = self.confirm.take()?;
            if yes {
                match what {
                    Confirm::DiscardForm => self.form = None,
                    Confirm::DiscardPath => self.path = None,
                    Confirm::Apply(op) => return Some(self.send(op)),
                }
            }
        } else if let Some((path, pick)) = &mut self.path {
            if let Some(raw) = path.handle_key(key)? {
                path.busy = true;
                let op = match pick {
                    Pick::Add(form) => QueueOp::Add(form.clone(), raw.into()),
                    Pick::Replace(id) => QueueOp::Replace(*id, raw.into()),
                };
                return Some(self.send(op));
            } else if path.changed() {
                self.confirm = Some((
                    ConfirmDialog::discard("the file path"),
                    Confirm::DiscardPath,
                ));
            } else {
                self.path = None;
            }
        } else if let Some(form) = &mut self.form {
            if key.code == KeyCode::Esc {
                if form.dirty {
                    self.confirm =
                        Some((ConfirmDialog::discard("this form"), Confirm::DiscardForm));
                } else {
                    self.form = None;
                }
            } else {
                match form.key(key)? {
                    Submit::Save(op) => return Some(self.send(op)),
                    Submit::Pick(form) => self.choose_file(Pick::Add(form)),
                }
            }
        } else if let Some(review) = &mut self.review {
            if key.code == KeyCode::Esc {
                self.review = None;
            } else if key.modifiers.is_empty() {
                let op = review.key(key.code, data)?;
                return Some(self.send(op));
            }
        } else if let Some(result) = &mut self.result {
            if key.code == KeyCode::Esc {
                self.result = None;
            } else {
                result.scroll_key(key.code);
            }
        }
        None
    }

    fn position(&self, q: &QueueView) -> usize {
        q.tasks
            .iter()
            .position(|t| Some(t.id) == self.selected)
            .unwrap_or(0)
    }

    pub fn handle_key(
        &mut self,
        key: KeyEvent,
        data: &LiveData,
        handled: &mut bool,
    ) -> Option<EngineCommand> {
        if self.busy() {
            *handled = true;
            return self.modal_key(key, data);
        }
        let q = data.queue.as_ref()?;
        let index = self.position(q);
        *handled = true;
        match key.code {
            KeyCode::Char('t') if q.on => self.ask(
                QueueOp::Switch(false),
                "Switch off the task queue?",
                "This ends all approvals. Tasks, saved input and results stay.",
                "Switch off",
            ),
            KeyCode::Char('t') => self.ask(
                QueueOp::Switch(true),
                "Switch on the task queue?",
                CONSENT,
                "Switch on",
            ),
            KeyCode::Char('l') if q.on => self.form = Some(Form::limits(&q.limits)),
            KeyCode::Char('n') if q.on && !q.accounts.is_empty() => {
                self.form = Some(Form::task(q, None))
            }
            KeyCode::Up | KeyCode::Char('k') if !q.tasks.is_empty() => {
                self.selected = Some(q.tasks[index.saturating_sub(1)].id);
                self.reveal = true;
            }
            KeyCode::Down | KeyCode::Char('j') if !q.tasks.is_empty() => {
                self.selected = Some(q.tasks[(index + 1).min(q.tasks.len() - 1)].id);
                self.reveal = true;
            }
            _ => {
                return self.task_key(key.code, q, index, handled);
            }
        }
        None
    }

    fn task_key(
        &mut self,
        code: KeyCode,
        q: &QueueView,
        index: usize,
        handled: &mut bool,
    ) -> Option<EngineCommand> {
        *handled = false;
        let task = q.tasks.get(index)?;
        let id = task.id;
        let editable = !task.running && task.outcome.is_none();
        let ask = |this: &mut Self, action, title, body, button| {
            let name = format!(
                "{}. {} · {}",
                index + 1,
                task_text(task.kind),
                sanitize(&task.file)
            );
            this.ask(
                QueueOp::Change(id, action),
                title,
                &format!("{name}\n{body}"),
                button,
            );
        };
        *handled = true;
        let op = match code {
            KeyCode::Enter if !task.running => QueueOp::Preview(id),
            KeyCode::Char('v') if task.has_result => QueueOp::Result(id),
            KeyCode::Char('X') if task.has_result => {
                ask(
                    self,
                    TaskChange::DeleteResult,
                    "Delete result?",
                    "Delete only the saved answer. The task and input stay.",
                    "Delete result",
                );
                return None;
            }
            KeyCode::Char('D') => {
                ask(
                    self,
                    TaskChange::Remove,
                    "Remove task and data?",
                    "Delete the task, saved input, approval and any result. The original file stays. This cannot be undone.",
                    "Remove task and data",
                );
                return None;
            }
            KeyCode::Char('x') if !task.cancelled && task.outcome.is_none() => {
                ask(
                    self,
                    TaskChange::Cancel,
                    "Stop task?",
                    "This ends approval. The task and its data stay. Stopping cannot restore used allowance.",
                    "Stop task",
                );
                return None;
            }
            KeyCode::Char('e') if editable => {
                self.form = Some(Form::task(q, Some(task)));
                return None;
            }
            KeyCode::Char('f') if q.on && editable => {
                self.choose_file(Pick::Replace(id));
                return None;
            }
            KeyCode::Char('K') if editable && index > 0 => QueueOp::Change(id, TaskChange::Up),
            KeyCode::Char('J') if editable && index + 1 < q.tasks.len() => {
                QueueOp::Change(id, TaskChange::Down)
            }
            KeyCode::Char(' ') if editable => QueueOp::Change(
                id,
                if task.paused {
                    TaskChange::Resume
                } else {
                    TaskChange::Pause
                },
            ),
            _ => {
                *handled = false;
                return None;
            }
        };
        Some(self.send(op))
    }

    pub fn reset_review(&mut self) {
        if let Some(review) = &mut self.review {
            review.reset();
        }
    }

    pub fn draw_review(
        &mut self,
        frame: &mut Frame<'_>,
        area: Rect,
        data: &LiveData,
        theme: Theme,
    ) -> bool {
        if let Some(review) = &mut self.review {
            review.draw(frame, area, data, theme);
            return true;
        }
        false
    }

    pub fn draw_popups(&mut self, frame: &mut Frame<'_>, area: Rect, theme: Theme) {
        if let Some(form) = &self.form {
            form.draw(frame, area, theme);
        }
        if let Some((path, _)) = &self.path {
            path.draw(frame, area, theme);
        }
        if let Some(result) = &mut self.result {
            result.draw(frame, area, theme);
        }
        if let Some((confirm, _)) = &mut self.confirm {
            confirm.draw(frame, area, theme);
        }
    }
}

fn account_label(account: &Account) -> String {
    let id = account.pool.allowance.0.to_string();
    let label = match &account.label {
        Field::Known(v) => sanitize(v),
        _ => "account name not reported".into(),
    };
    let plan = match &account.plan {
        Field::Known(v) => sanitize(v),
        _ => "plan not reported".into(),
    };
    let models = if account.model_groups.is_empty() {
        String::new()
    } else {
        format!(" ({})", sanitize(&account.model_groups.join(", ")))
    };
    format!(
        "{} {:.8} · {label}, {plan}{models}",
        provider_name(account.provider),
        id
    )
}

fn account_name(task: &Queued) -> String {
    task.account.as_ref().map(account_label).unwrap_or_else(|| {
        format!(
            "{} does not show this account now",
            provider_name(task.provider)
        )
    })
}
