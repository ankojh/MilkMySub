use super::{QueueState, account_name};
use crate::{
    activity::task_text,
    engine::LiveData,
    format::format_clock,
    live::{
        dialogs::ConfirmDialog,
        text::{Theme, sanitize, truncate_width, wrap_line},
    },
};
use mms_dispatch::Queued;
use mms_storage::TaskOutcome;
use ratatui::text::Line;

impl QueueState {
    pub fn hints(&self, data: &LiveData) -> Vec<(&'static str, &'static str)> {
        if self.pending.is_some() {
            return if self.reading {
                vec![("Reading...", ""), ("Esc", "cancel")]
            } else {
                vec![("Saving...", "")]
            };
        }
        if self.confirm.is_some() {
            return ConfirmDialog::hints();
        }
        if self.path.is_some() {
            return vec![
                ("Ctrl+U", "clear"),
                ("Enter", "save file copy"),
                ("Esc", "back"),
            ];
        }
        if let Some(form) = &self.form {
            return form.hints();
        }
        if let Some(review) = &self.review {
            return review.hints(data);
        }
        if self.result.is_some() {
            return vec![("↑↓/PgUp/Dn", "scroll"), ("Esc", "back")];
        }
        let Some(q) = &data.queue else {
            return vec![("r", "refresh")];
        };
        let mut hints = vec![("t", if q.on { "off" } else { "switch on" })];
        if q.on {
            hints.push(("l", "limits"));
            if !q.accounts.is_empty() {
                hints.push(("n", "add"));
            }
        }
        if let Some(t) = q.tasks.get(self.position(q)) {
            if q.tasks.len() > 1 {
                hints.push(("↑↓", "task"));
            }
            if !t.running {
                hints.push(("Enter", "review"));
            }
            if t.has_result {
                hints.push(("v", "result"));
            } else {
                hints.push(("PgDn", "more"));
            }
        }
        hints
    }

    pub fn build_lines(
        &mut self,
        data: &LiveData,
        width: usize,
        theme: Theme,
    ) -> (Vec<Line<'static>>, Option<(usize, usize)>) {
        let Some(q) = &data.queue else {
            return (
                vec![Line::styled(
                    "Cannot read the task queue. No task can run. Check local storage.",
                    theme.alert(),
                )],
                None,
            );
        };
        let checked = format_clock(q.checked_at, data.zone.as_deref());
        let state = if q.on { "on" } else { "off" };
        let mut lines = vec![
            Line::styled(
                format!("Task queue · {state}     Checked {checked}"),
                theme.title(),
            ),
            Line::styled(
                "No provider can run tasks in this version. Nothing is sent.",
                theme.warn(),
            ),
        ];
        if !q.on {
            lines.push(Line::raw(""));
            for text in [
                "Short, read-only tasks would use spare allowance before a reset.",
                "You choose a file and review the exact data for each task.",
                "The queue is separate from schedules. Switching it off ends approvals.",
                "Press t to read the terms and switch on the queue.",
            ] {
                lines.extend(wrap_line(text, width).into_iter().map(Line::raw));
            }
        } else {
            let l = &q.limits;
            let days = if l.result_days == "1" { "day" } else { "days" };
            lines.push(Line::styled(
                format!(
                    "Reset in < {} min · Idle ≥ {} min · Delete results after {} {days}",
                    l.reset_minutes, l.idle_minutes, l.result_days
                ),
                theme.muted(),
            ));
            lines.push(Line::styled(
                format!(
                    "Left · short > {}% · weekly and other long limits > {}%",
                    l.short_left, l.long_left
                ),
                theme.muted(),
            ));
            if q.accounts.is_empty() {
                lines.push(Line::styled(
                    "Connect a subscription in Settings (4) to add a task.",
                    theme.warn(),
                ));
            }
        }
        lines.push(Line::raw(""));
        let Some(task) = q.tasks.get(self.position(q)) else {
            lines.push(Line::styled(
                if q.on && !q.accounts.is_empty() {
                    "No tasks yet. Press n to add a task."
                } else {
                    "No tasks yet."
                },
                theme.heading(),
            ));
            return (lines, None);
        };
        self.selected = Some(task.id);
        lines.push(Line::styled(
            "First unblocked task goes next · At most one per usage period",
            theme.heading(),
        ));
        let mut focus = None;
        for (idx, item) in q.tasks.iter().enumerate() {
            let selected = item.id == task.id;
            let marker = if selected { ">" } else { " " };
            let status = if q.first == Some(item.id) {
                "Next"
            } else {
                status(item)
            };
            let line = format!(
                "{marker} {}. {status} · {} · {}",
                idx + 1,
                task_text(item.kind),
                sanitize(&item.file)
            );
            if selected && self.reveal {
                focus = Some((lines.len(), lines.len() + 1));
            }
            let style = if selected {
                theme.selected_row()
            } else {
                theme.muted()
            };
            lines.push(Line::styled(truncate_width(&line, width), style));
        }
        self.reveal = false;
        lines.push(Line::raw(""));
        let detail = format!(
            "{} · {} min · {}",
            account_name(task),
            task.minutes,
            sanitize(&task.file)
        );
        lines.extend(wrap_line(&detail, width).into_iter().map(Line::raw));
        let mut actions = vec![];
        if !task.running && task.outcome.is_none() {
            actions.push("e Edit");
            if q.on {
                actions.push("f Replace file");
            }
            if q.tasks.len() > 1 {
                actions.push("K/J Move up/down");
            }
            actions.push(if task.paused {
                "Space Resume"
            } else {
                "Space Pause"
            });
        }
        if task.has_result {
            actions.extend(["v Show result", "X Delete result"]);
        }
        if !task.cancelled && task.outcome.is_none() {
            actions.push("x Stop");
        }
        actions.push("D Remove task and data");
        lines.extend(
            wrap_line(&actions.join(" · "), width)
                .into_iter()
                .map(|s| Line::styled(s, theme.key_hint())),
        );
        match task.outcome {
            Some(TaskOutcome::Uncertain) => lines.push(Line::styled(
                "The task may have used allowance. Stopping cannot restore it.",
                theme.warn(),
            )),
            Some(TaskOutcome::Accepted) => lines.push(Line::raw("The provider answered.")),
            Some(TaskOutcome::Failed) => {
                lines.push(Line::raw("The task was not sent. Add it again if needed."))
            }
            None if task.running => lines.push(Line::raw(
                "Returning stops the task. It may already have used allowance.",
            )),
            None => {}
        }
        if !task.blocked.is_empty() {
            lines.push(Line::styled("Why it cannot run now", theme.heading()));
            let mut steps = Vec::new();
            for why in &task.blocked {
                lines.extend(
                    wrap_line(&format!("  • {}", why.reason), width)
                        .into_iter()
                        .map(Line::raw),
                );
                if steps.contains(&why.instead) {
                    continue;
                }
                steps.push(why.instead);
            }
            for instead in steps {
                let step = instead
                    .replace("the limits of the queue in Settings", "queue limits with l")
                    .replace(
                        "Switch it on in Settings.",
                        "Press t to switch on the queue.",
                    )
                    .replace("Resume it in Settings.", "Press p to resume scheduling.");
                lines.extend(
                    wrap_line(&step, width)
                        .into_iter()
                        .map(|s| Line::styled(s, theme.muted())),
                );
            }
        }
        (lines, focus)
    }
}

fn status(task: &Queued) -> &'static str {
    if task.running {
        return "Running";
    }
    match task.outcome {
        Some(TaskOutcome::Accepted) => "Done",
        Some(TaskOutcome::Failed) => "Not sent",
        Some(TaskOutcome::Uncertain) => "Uncertain, may have been sent",
        None if task.cancelled => "Stopped",
        None if task.paused && task.approved => "Approved, paused",
        None if task.paused => "Not approved, paused",
        None if task.approved => "Approved",
        None => "Not approved",
    }
}
