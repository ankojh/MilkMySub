//! A review owns its package until it closes. A new snapshot may disable
//! approval, but never supplies text, a label or a digest to this screen.
use super::account_name;
use crate::{
    activity::task_text,
    engine::{LiveData, QueueOp},
    live::text::{Theme, escape_hidden, hidden_in_review, sanitize, verbatim_rows, wrap_line},
};
use crossterm::event::KeyCode;
use mms_dispatch::{Package, Queued};
use ratatui::{Frame, layout::Rect, text::Line, widgets::Paragraph};

pub struct Review {
    task: Box<Queued>,
    package: Package,
    changed: bool,
    size: Option<Rect>,
    lines: Vec<Line<'static>>,
    top: usize,
    height: usize,
    drawn_to: usize,
    ready: bool,
    escaped: bool,
}

impl Review {
    pub fn new(task: Box<Queued>, package: Package, changed: bool) -> Self {
        let escaped = task.file.chars().any(hidden_in_review)
            || package
                .text
                .split('\n')
                .any(|line| line.chars().any(hidden_in_review));
        Self {
            task,
            package,
            changed,
            size: None,
            lines: vec![],
            top: 0,
            height: 0,
            drawn_to: 0,
            ready: false,
            escaped,
        }
    }

    pub fn reset(&mut self) {
        self.size = None;
        self.drawn_to = 0;
        self.ready = false;
        self.top = 0;
    }

    fn can_approve(&self, data: &LiveData) -> bool {
        data.queue.as_ref().is_some_and(|q| q.on)
            && !self.task.running
            && self.task.outcome.is_none()
            && !self.task.approved
    }

    pub fn key(&mut self, code: KeyCode, data: &LiveData) -> Option<QueueOp> {
        let page = self.height.saturating_sub(1).max(1);
        match code {
            KeyCode::Up | KeyCode::Char('k') => self.top = self.top.saturating_sub(1),
            KeyCode::Down | KeyCode::Char('j') => self.top += 1,
            KeyCode::PageUp => self.top = self.top.saturating_sub(page),
            KeyCode::PageDown => self.top += page,
            KeyCode::Home => self.top = 0,
            KeyCode::Char('a') if self.ready && self.can_approve(data) => {
                return Some(QueueOp::Approve(self.task.id, self.package.digest.clone()));
            }
            _ => {}
        }
        // Never advance beyond the last page drawn, even on queued keypresses.
        self.top = self
            .top
            .min(self.drawn_to)
            .min(self.lines.len().saturating_sub(self.height));
        self.ready = false;
        None
    }

    pub fn hints(&self, data: &LiveData) -> Vec<(&'static str, &'static str)> {
        let mut hints = vec![("↑↓/PgUp/Dn", "scroll")];
        if self.can_approve(data) {
            hints.push(if self.ready {
                ("a", "Approve this task")
            } else {
                ("PgDn", "read to the end")
            });
        }
        hints.push(("Esc", "back"));
        hints
    }

    fn layout(&mut self, width: usize, theme: Theme) {
        let task = &self.task;
        let file = if self.escaped {
            escape_hidden(&task.file)
        } else {
            task.file.clone()
        };
        let mut lines = vec![];
        let mut add = |text: &str, style| {
            lines.extend(
                wrap_line(&sanitize(text), width)
                    .into_iter()
                    .map(|s| Line::styled(s, style)),
            );
        };
        add(
            &format!("{} · {} · {} min", task_text(task.kind), file, task.minutes),
            theme.heading(),
        );
        add(&account_name(task), theme.heading());
        add(
            &format!(
                "{} bytes · Private paths replaced: {}. Check for secrets we may have missed.",
                self.package.bytes, self.package.replaced
            ),
            theme.warn(),
        );
        add(
            "mms keeps a copy. Changes to the original are ignored. Use f Replace file.",
            theme.muted(),
        );
        add(
            "Approval covers this task and copy. The CLI may add instructions.",
            theme.muted(),
        );
        add("── Prepared text", theme.title());
        for raw in self.package.text.split('\n') {
            let visible = if self.escaped {
                escape_hidden(raw)
            } else {
                raw.to_owned()
            };
            let style = if visible == raw {
                Default::default()
            } else {
                theme.warn()
            };
            lines.extend(
                verbatim_rows(&visible, width)
                    .into_iter()
                    .map(|s| Line::styled(s, style)),
            );
        }
        lines.push(Line::styled("── End of prepared text", theme.title()));
        self.lines = lines;
    }

    pub fn draw(&mut self, frame: &mut Frame<'_>, area: Rect, data: &LiveData, theme: Theme) {
        if self.size != Some(frame.area()) {
            self.reset();
            self.size = Some(frame.area());
            self.layout(usize::from(area.width), theme);
        }
        self.ready = false;
        let mut header = vec![];
        if self.changed {
            header.push(Line::styled(
                "Approval refused. Task or file changed. Review the new copy from the start.",
                theme.alert(),
            ));
        }
        let digest = format!("Digest  {}", sanitize(&self.package.digest));
        header.extend(
            wrap_line(&digest, usize::from(area.width))
                .into_iter()
                .map(|s| Line::styled(s, theme.heading())),
        );
        if self.escaped {
            header.push(Line::styled(
                "Hidden characters and backslashes shown as escapes. Saved text unchanged.",
                theme.warn(),
            ));
        }
        let height = usize::from(area.height).saturating_sub(header.len() + 1);
        if height == 0 || area.width < 76 {
            frame.render_widget(
                Paragraph::new("Enlarge the terminal to 80×24 to read this task. Esc goes back."),
                area,
            );
            return;
        }
        self.height = height;
        let total = self.lines.len();
        self.top = self.top.min(total.saturating_sub(height));
        let end = (self.top + height).min(total);
        self.drawn_to = end;
        self.ready = end == total;
        let state = if self.task.approved {
            "Approved"
        } else if self.task.outcome.is_some() || self.task.running {
            "Read only"
        } else if !self.can_approve(data) {
            "Queue off or unavailable"
        } else {
            "Review task"
        };
        header.push(Line::styled(
            format!("{state} · Lines {}–{end} of {total}", self.top + 1),
            theme.title(),
        ));
        header.extend_from_slice(&self.lines[self.top..end]);
        frame.render_widget(Paragraph::new(header), area);
    }
}
