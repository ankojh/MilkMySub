//! Live Schedule tab: subscription schedule list, quick actions (create/edit,
//! skip/restore, switch off), unplanned reasons, and preview rendering.
use crate::{
    engine::{EngineCommand, LiveData},
    format::{format_moment_with_zone, provider_name},
    live::{
        schedule_form::{EditorAction, ScheduleEditor},
        text::{Theme, sanitize, wrap_line},
    },
    schedule_format::{
        format_obstacles, format_reminder, format_weekdays, join_list, no_next_request_reason,
        saved_status, shares_provider, short_allowance_id, subscription_name, unique_locked,
    },
};
use crossterm::event::{KeyCode, KeyEvent};
use mms_dispatch::Subscription;
use mms_domain::Field;
use ratatui::{Frame, layout::Rect, text::Line};

#[derive(Default)]
pub struct ScheduleState {
    review: Option<crate::schedule::Approval>,
    pub selected: usize,
    pub show_message: bool,
    pub editor: Option<ScheduleEditor>,
    pub scroll_to_selection: bool,
}

impl ScheduleState {
    pub fn is_editing(&self) -> bool {
        self.review.is_some() || self.editor.is_some()
    }

    pub fn paste(&mut self, raw: &str) -> bool {
        self.editor.as_mut().is_some_and(|ed| ed.paste(raw))
    }

    pub fn poll_preview(&mut self) -> Option<EngineCommand> {
        self.editor
            .as_mut()
            .and_then(|ed| ed.poll_debounced_preview())
    }

    pub fn handle_key(
        &mut self,
        key: KeyEvent,
        data: &LiveData,
        handled: &mut bool,
        note_out: &mut Option<String>,
    ) -> Option<EngineCommand> {
        if self.review.is_some() {
            *handled = true;
            match key.code {
                KeyCode::Esc | KeyCode::Char('n') => self.review = None,
                KeyCode::Char('y') => {
                    let review = self.review.take()?;
                    return Some(EngineCommand::EnableSchedule {
                        pool: review.pool,
                        base_revision: review.revision,
                        first: review.first,
                    });
                }
                KeyCode::PageUp | KeyCode::PageDown | KeyCode::Down | KeyCode::Up => {
                    *handled = false
                }
                _ => {}
            }
            return None;
        }
        if let Some(editor) = &mut self.editor {
            *handled = true;
            let latest_sub = data
                .schedule_view
                .subscriptions
                .iter()
                .find(|s| s.pool == editor.pool);
            return match editor.handle_key(key, latest_sub) {
                EditorAction::None => None,
                EditorAction::Send(cmd) => Some(cmd),
                EditorAction::Close { note } => {
                    self.editor = None;
                    self.scroll_to_selection = true;
                    *note_out = note;
                    None
                }
            };
        }

        let subs = &data.schedule_view.subscriptions;
        if !subs.is_empty() && self.selected >= subs.len() {
            self.selected = subs.len() - 1;
        }

        match key.code {
            KeyCode::Up | KeyCode::Char('k') if subs.len() > 1 => {
                *handled = true;
                self.selected = self.selected.saturating_sub(1);
                self.scroll_to_selection = true;
                None
            }
            KeyCode::Down | KeyCode::Char('j') if subs.len() > 1 => {
                *handled = true;
                if self.selected + 1 < subs.len() {
                    self.selected += 1;
                }
                self.scroll_to_selection = true;
                None
            }
            KeyCode::Enter | KeyCode::Char('e') | KeyCode::Char('n') => {
                let sub = subs.get(self.selected)?;
                *handled = true;
                let mut ed = ScheduleEditor::from_subscription(sub);
                let id = crate::live::next_id();
                let cmd = ed.build_preview_command(id);
                self.editor = Some(ed);
                Some(cmd)
            }
            KeyCode::Char('s') => {
                let sub = subs.get(self.selected)?;
                let Some(saved) = &sub.saved else {
                    *handled = true;
                    *note_out = Some("Create and save a schedule first.".to_owned());
                    return None;
                };
                *handled = true;
                if saved.skipped.is_some() {
                    Some(EngineCommand::UndoSkipSchedule {
                        pool: sub.pool,
                        base_revision: saved.revision,
                    })
                } else if let Some(next) = &saved.next {
                    Some(EngineCommand::SkipSchedule {
                        pool: sub.pool,
                        base_revision: saved.revision,
                        work_date: next.work_date.clone(),
                    })
                } else {
                    *note_out = Some("No upcoming request to skip.".to_owned());
                    None
                }
            }
            KeyCode::Char('a') => {
                *handled = true;
                match crate::schedule::approval(subs.get(self.selected)?) {
                    Ok(review) => {
                        self.review = Some(review);
                        self.scroll_to_selection = true;
                    }
                    Err(why) => *note_out = Some(why),
                }
                None
            }
            KeyCode::Char('o') => {
                let sub = subs.get(self.selected)?;
                *handled = true;
                Some(EngineCommand::DisableSchedule {
                    pool: Some(sub.pool),
                })
            }
            KeyCode::Char('O') => {
                *handled = true;
                Some(EngineCommand::DisableSchedule { pool: None })
            }
            KeyCode::Char('m') if !subs.is_empty() => {
                *handled = true;
                self.show_message = !self.show_message;
                None
            }
            _ => None,
        }
    }

    pub fn footer_hints(&self, data: &LiveData) -> Vec<(&'static str, &'static str)> {
        if self.review.is_some() {
            return vec![("y", "enable"), ("Esc", "cancel")];
        }
        if let Some(editor) = &self.editor {
            return editor.footer_hints();
        }
        let subs = &data.schedule_view.subscriptions;
        let Some(sub) = subs.get(self.selected) else {
            return vec![("4", "settings"), ("O", "off all")];
        };
        let mut hints = Vec::new();
        if subs.len() > 1 {
            hints.push(("↑↓", "select"));
        }
        if let Some(saved) = &sub.saved {
            hints.push(("Enter", "edit"));
            let skip_label = if saved.skipped.is_some() {
                "restore"
            } else {
                "skip next"
            };
            if saved.skipped.is_some() || saved.next.is_some() {
                hints.push(("s", skip_label));
            }
            if saved.enabled {
                hints.push(("o", "off"));
            } else if saved.next.is_some() && saved.obstacles.is_empty() {
                hints.push(("a", "enable"));
            }
            if subs.len() > 1 {
                hints.push(("O", "off all"));
            }
            hints.push(("m", "message"));
        } else {
            hints.push(("Enter/n", "create schedule"));
        }
        hints
    }

    pub fn draw_popups(&mut self, frame: &mut Frame<'_>, area: Rect, theme: Theme) {
        if let Some(editor) = &mut self.editor {
            editor.draw_popups(frame, area, theme);
        }
    }

    pub fn build_lines(
        &mut self,
        data: &LiveData,
        width: usize,
        theme: Theme,
    ) -> (Vec<Line<'static>>, Option<(usize, usize)>) {
        let mut lines: Vec<Line<'static>> = Vec::new();
        let mut focus_range: Option<(usize, usize)> = None;
        if let Some(review) = &self.review {
            for line in review.text.lines() {
                for wrapped in super::text::verbatim_rows(&sanitize(line), width) {
                    lines.push(Line::raw(wrapped));
                }
            }
            if self.scroll_to_selection {
                focus_range = Some((0, 1));
            }
            self.scroll_to_selection = false;
            return (lines, focus_range);
        }

        for wrapped in wrap_line(
            "Save a schedule, then press a to review and enable automatic sending.",
            width,
        ) {
            lines.push(Line::styled(wrapped, theme.warn()));
        }
        if data.schedule_view.unsaved {
            for wrapped in wrap_line(
                "Warning: Switching off couldn't be saved. Automatic sending is off now, but may be on again next time.",
                width,
            ) {
                lines.push(Line::styled(wrapped, theme.alert()));
            }
        }
        lines.push(Line::raw(""));

        if !data.schedule_view.readable {
            for wrapped in wrap_line(
                "The saved schedules can't be read. Nothing is sent as long as they can't be read.",
                width,
            ) {
                lines.push(Line::styled(wrapped, theme.alert()));
            }
            return (lines, None);
        }

        let subs = &data.schedule_view.subscriptions;
        if subs.is_empty() && data.schedule_view.unplanned.is_empty() {
            lines.push(Line::styled(
                "No subscriptions available for a schedule yet.",
                theme.heading(),
            ));
            for wrapped in wrap_line(
                "Press 4 to open Settings and connect a provider first.",
                width,
            ) {
                lines.push(Line::styled(wrapped, theme.muted()));
            }
            return (lines, None);
        }

        self.selected = self.selected.min(subs.len().saturating_sub(1));
        let all_refs: Vec<&Subscription> = subs.iter().collect();
        for (idx, sub) in subs.iter().enumerate() {
            if idx > 0 {
                lines.push(Line::raw(""));
            }
            let start_row = lines.len();
            let selected = idx == self.selected;
            push_subscription_card(
                &mut lines,
                sub,
                &all_refs,
                selected,
                data.zone.as_deref(),
                self.show_message,
                width,
                theme,
            );
            let end_row = lines.len();
            if selected && self.scroll_to_selection {
                focus_range = Some((start_row, end_row));
            }
        }
        self.scroll_to_selection = false;

        if !data.schedule_view.unplanned.is_empty() {
            lines.push(Line::raw(""));
            lines.push(Line::styled(
                "Not available for a schedule:",
                theme.heading(),
            ));
            for item in &data.schedule_view.unplanned {
                let text = format!(
                    "  {}: {} {}",
                    provider_name(item.provider),
                    sanitize(item.why.reason),
                    sanitize(item.why.instead),
                );
                for wrapped in wrap_line(&text, width) {
                    lines.push(Line::styled(wrapped, theme.muted()));
                }
            }
        }

        (lines, focus_range)
    }
}

#[allow(clippy::too_many_arguments)]
fn push_subscription_card(
    lines: &mut Vec<Line<'static>>,
    sub: &Subscription,
    all_subs: &[&Subscription],
    selected: bool,
    system_zone: Option<&str>,
    show_message: bool,
    width: usize,
    theme: Theme,
) {
    let marker = if selected { "> " } else { "  " };
    let title = format!("{marker}{}", sanitize(&subscription_name(sub)));
    lines.push(Line::styled(
        title,
        if selected {
            theme.selected_row()
        } else {
            theme.heading()
        },
    ));

    if shares_provider(sub, all_subs) {
        lines.push(Line::styled(
            format!(
                "  Allowance: {}",
                short_allowance_id(sub.pool.allowance, all_subs)
            ),
            theme.muted(),
        ));
    }

    let status = match &sub.saved {
        Some(saved) => saved_status(saved),
        None => "No schedule (press Enter to create one)",
    };
    lines.push(Line::raw(format!("  Status: {status}")));

    for u in &sub.uses {
        let label = match &u.label {
            Field::Known(v) => sanitize(v),
            Field::Missing(_) => "account name not reported".to_owned(),
        };
        let plan = match &u.plan {
            Field::Known(v) => sanitize(v),
            Field::Missing(_) => "plan not reported".to_owned(),
        };
        lines.push(Line::styled(
            format!("  {}: {label}, {plan}", provider_name(u.provider)),
            theme.muted(),
        ));
    }
    if sub.uses.len() > 1 {
        for wrapped in wrap_line(
            "  Note: These CLIs share one allowance, so they have one schedule.",
            width,
        ) {
            lines.push(Line::styled(wrapped, theme.muted()));
        }
    }
    let unseen: Vec<&str> = sub
        .uses
        .iter()
        .filter(|u| !u.seen)
        .map(|u| provider_name(u.provider))
        .collect();
    if !sub.uses.is_empty() && unseen.len() == sub.uses.len() {
        let verb = if unseen.len() > 1 { "don't" } else { "doesn't" };
        let msg = format!(
            "  Note: {} {verb} show this subscription right now. Its schedule is kept.",
            join_list(&unseen)
        );
        for wrapped in wrap_line(&msg, width) {
            lines.push(Line::styled(wrapped, theme.muted()));
        }
    }

    let Some(saved) = &sub.saved else {
        let locked = unique_locked(sub);
        for why in locked {
            let line = format!("  Note: {} {}", why.reason, why.instead);
            for wrapped in wrap_line(&line, width) {
                lines.push(Line::styled(wrapped, theme.muted()));
            }
        }
        return;
    };

    let form = &sub.form;
    let zone_note = match system_zone {
        Some(sys) if !form.zone.is_empty() && sys != form.zone => {
            format!(" [computer is {sys}]")
        }
        _ => String::new(),
    };
    let hours = format!(
        "  Hours: {}-{} ({}){zone_note} · {}",
        form.start,
        form.end,
        sanitize(&form.zone),
        format_weekdays(form.weekdays)
    );
    for wrapped in wrap_line(&hours, width) {
        lines.push(Line::raw(wrapped));
    }

    if !form.breaks.is_empty() {
        let list: Vec<String> = form
            .breaks
            .iter()
            .map(|b| format!("{}-{}", b.start, b.end))
            .collect();
        for wrapped in wrap_line(&format!("  Breaks: {}", list.join(", ")), width) {
            lines.push(Line::styled(wrapped, theme.muted()));
        }
    }
    if !form.days_off.is_empty() {
        for wrapped in wrap_line(&format!("  Days off: {}", form.days_off.join(", ")), width) {
            lines.push(Line::styled(wrapped, theme.muted()));
        }
    }
    let req_mode = form.request.as_deref().unwrap_or("automatic");
    let est = if form.active_minutes.trim().is_empty() {
        "none".to_owned()
    } else {
        format!("{} min", form.active_minutes.trim())
    };
    lines.push(Line::styled(
        format!(
            "  Request: {req_mode} · Estimate: {est} · Reserve: {}%",
            form.reserve
        ),
        theme.muted(),
    ));
    if show_message {
        for wrapped in wrap_line(&format!("  Message: {}", sanitize(&form.message)), width) {
            lines.push(Line::raw(wrapped));
        }
    }
    let reminder_line = if let Some(next) = saved
        .reminder
        .as_ref()
        .filter(|r| r.on)
        .and_then(|r| r.next.as_ref())
    {
        format!(
            "  Reminder: on, next {}",
            format_moment_with_zone(next, &form.zone, system_zone)
        )
    } else {
        format!("  Reminder: {}", format_reminder(saved, form.reminder))
    };
    for wrapped in wrap_line(&reminder_line, width) {
        lines.push(Line::raw(wrapped));
    }

    let next_label = if saved.enabled {
        "Next request"
    } else {
        "Next possible request"
    };
    match &saved.next {
        Some(next) => {
            let when = sanitize(&format_moment_with_zone(
                &next.request,
                &form.zone,
                system_zone,
            ));
            let line = format!("  {next_label}: {when}");
            for wrapped in wrap_line(&line, width) {
                lines.push(Line::raw(wrapped));
            }
        }
        None => {
            let reason = sanitize(&no_next_request_reason(saved));
            for wrapped in wrap_line(
                &format!("  {next_label}: none in the next workdays ({reason})"),
                width,
            ) {
                lines.push(Line::styled(wrapped, theme.muted()));
            }
        }
    }
    if let Some(skipped) = &saved.skipped {
        lines.push(Line::styled(
            format!("  Skipped: {skipped} (press s to restore)"),
            theme.warn(),
        ));
    }
    let mut obstacles = String::new();
    format_obstacles(&mut obstacles, saved);
    for text in obstacles.lines() {
        lines.extend(
            wrap_line(&sanitize(text), width)
                .into_iter()
                .map(|s| Line::styled(s, theme.muted())),
        );
    }
}
