//! The draft and preview have separate viewports. Paging never hides the cursor.
use super::{
    FormField::{self, *},
    MAX_BREAKS, MAX_DAYS_OFF, ScheduleEditor, TextInput,
};
use crate::{
    format::{format_local_time, format_moment, provider_name},
    live::{
        text::{Theme, sanitize, truncate_width, wrap_line},
        widgets::adjust_scroll,
    },
    schedule_format::{format_check, format_day, format_learning},
};
use ratatui::{
    Frame,
    layout::Rect,
    text::{Line, Span},
    widgets::Paragraph,
};
use std::fmt::Write;

impl ScheduleEditor {
    pub fn draw_popups(&mut self, frame: &mut Frame<'_>, area: Rect, theme: Theme) {
        if let Some(picker) = &mut self.zone_picker {
            picker.draw(frame, area, theme);
        }
        if let Some(dialog) = &mut self.discard_confirm {
            dialog.draw(frame, area, theme);
        }
    }

    pub fn draw(&mut self, frame: &mut Frame<'_>, area: Rect, theme: Theme) -> (u16, usize, usize) {
        let width = usize::from(area.width);
        let height = usize::from(area.height);
        let (rows, focus) = self.rows(width, theme);
        let mut lines = vec![];
        let action = if self.base_revision == 0 {
            "New"
        } else {
            "Edit"
        };
        let status = if self.saving {
            " · Saving..."
        } else if self.is_dirty() {
            " · Unsaved"
        } else {
            ""
        };
        lines.push(Line::styled(
            truncate_width(
                &format!("{action} schedule · {}{status}", sanitize(&self.title)),
                width,
            ),
            theme.title(),
        ));
        if let Some(err) = &self.save_error {
            lines.push(Line::styled(
                truncate_width(&sanitize(err), width),
                theme.alert(),
            ));
        }
        let available = height.saturating_sub(lines.len());
        let shown = rows
            .len()
            .min(available.saturating_sub((available / 3).clamp(2, 6)).max(1));
        let total = rows.len();
        adjust_scroll(&mut self.scroll, focus.0, focus.1, shown, total);
        lines.extend(rows.into_iter().skip(usize::from(self.scroll)).take(shown));
        let remaining = height.saturating_sub(lines.len() + 1);
        let preview = self.preview_rows(width, theme);
        self.preview_step = remaining.saturating_sub(1).max(1);
        self.preview_scroll = self
            .preview_scroll
            .min(preview.len().saturating_sub(remaining));
        let pos = if preview.len() > remaining {
            format!(
                " · {}–{} of {}",
                self.preview_scroll + 1,
                self.preview_scroll + remaining,
                preview.len()
            )
        } else {
            String::new()
        };
        let zone = if self.preview.is_some() {
            format!(" · {}", sanitize(self.zone.value()))
        } else {
            String::new()
        };
        lines.push(Line::styled(
            format!("── Live preview{zone}{pos}"),
            theme.title(),
        ));
        lines.extend(
            preview
                .into_iter()
                .skip(self.preview_scroll)
                .take(remaining),
        );
        frame.render_widget(Paragraph::new(lines), area);
        (self.scroll, total, shown)
    }

    fn rows(&self, width: usize, theme: Theme) -> (Vec<Line<'static>>, (usize, usize)) {
        let mut rows = vec![];
        let mut focus = (0, 1);
        let label = |field: FormField, title: &str| {
            let selected = self.focus == field;
            let marker = if selected { ">" } else { " " };
            Span::styled(
                format!("{marker} {title:<16}"),
                if selected {
                    theme.focus_label()
                } else {
                    theme.muted()
                },
            )
        };
        let button = |field: FormField, title: &str| {
            Span::styled(
                format!("[ {title} ]"),
                if self.focus == field {
                    theme.button_focused()
                } else {
                    theme.button_idle()
                },
            )
        };
        let input = |field: FormField, name: &str, value: &TextInput, size, hint: &str| {
            let mut spans = vec![label(field, name)];
            spans.extend(value.render_spans(size, self.focus == field, "", theme));
            spans.push(Span::styled(format!("  {hint}"), theme.muted()));
            Line::from(spans)
        };
        let mut row = |fields: &[FormField], key: &str, line: Line<'static>| {
            let start = rows.len();
            rows.push(line);
            for p in self.problems.iter().filter(|p| p.field == key) {
                for line in wrap_line(&format!("  ! {}", sanitize(&p.text)), width) {
                    rows.push(Line::styled(line, theme.alert()));
                }
            }
            if fields.contains(&self.focus) {
                focus = (start, rows.len());
            }
        };
        if self.uses.len() > 1 || self.problems.iter().any(|p| p.field == "provider") {
            row(
                &[Provider],
                "provider",
                Line::from(vec![
                    label(Provider, "CLI"),
                    Span::raw(format!("< {} >", provider_name(self.provider))),
                ]),
            );
        }
        let mut days = vec![label(Weekdays, "Workdays")];
        for (i, name) in ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"]
            .iter()
            .enumerate()
        {
            let on = self.weekdays[i];
            let selected = self.focus == Weekdays && self.weekday_cursor == i;
            let style = if selected {
                theme.button_focused()
            } else if on {
                theme.ok()
            } else {
                theme.muted()
            };
            let day = if on {
                format!("[{name}]")
            } else {
                format!(" {name} ")
            };
            days.push(Span::styled(day, style));
            days.push(Span::raw(" "));
        }
        row(&[Weekdays], "weekdays", Line::from(days));
        row(
            &[Start],
            "start",
            input(Start, "Work starts", &self.start, 7, "HH:MM"),
        );
        row(
            &[End],
            "end",
            input(
                End,
                "Work ends",
                &self.end,
                7,
                "An earlier end means the next day",
            ),
        );
        row(
            &[Zone],
            "zone",
            input(
                Zone,
                "Time zone",
                &self.zone,
                width.saturating_sub(21).min(34),
                "Enter to choose",
            ),
        );
        for (i, (from, until)) in self.breaks.iter().enumerate() {
            let mut spans = vec![label(BreakStart(i), &format!("Break {}", i + 1))];
            spans.extend(from.render_spans(7, self.focus == BreakStart(i), "HH:MM", theme));
            spans.push(Span::raw(" to "));
            spans.extend(until.render_spans(7, self.focus == BreakEnd(i), "HH:MM", theme));
            spans.extend([Span::raw("  "), button(BreakRemove(i), "Remove")]);
            row(
                &[BreakStart(i), BreakEnd(i), BreakRemove(i)],
                &format!("breaks.{i}"),
                Line::from(spans),
            );
        }
        if self.breaks.len() < MAX_BREAKS {
            row(
                &[AddBreak],
                "",
                Line::from(vec![
                    label(AddBreak, "Breaks"),
                    button(AddBreak, "Add break"),
                ]),
            );
        }
        for (i, date) in self.days_off.iter().enumerate() {
            let mut line = input(DayOff(i), "Day off", date, 12, "YYYY-MM-DD  ");
            line.spans.push(button(DayOffRemove(i), "Remove"));
            row(
                &[DayOff(i), DayOffRemove(i)],
                &format!("days_off.{i}"),
                line,
            );
        }
        if self.days_off.len() < MAX_DAYS_OFF {
            row(
                &[AddDayOff],
                "",
                Line::from(vec![
                    label(AddDayOff, "Days off"),
                    button(AddDayOff, "Add day off"),
                ]),
            );
        }
        let mode = if self.request_manual {
            "< Choose a time >"
        } else {
            "< Automatic · find the time for me >"
        };
        row(
            &[RequestMode],
            "",
            Line::from(vec![label(RequestMode, "Request time"), Span::raw(mode)]),
        );
        if self.request_manual {
            row(
                &[RequestTime],
                "request",
                input(
                    RequestTime,
                    "Request at",
                    &self.request_time,
                    7,
                    "After work starts means the previous day",
                ),
            );
        }
        let hint = if self.request_manual {
            "To reach the short limit (optional)"
        } else {
            "Until the short limit, e.g. 180 for 3 hours"
        };
        row(
            &[ActiveMinutes],
            "active_minutes",
            input(
                ActiveMinutes,
                "Active minutes",
                &self.active_minutes,
                7,
                hint,
            ),
        );
        let check = |v| if v { "[x]" } else { "[ ]" };
        row(
            &[Learn],
            "",
            Line::from(vec![
                label(Learn, "Local history"),
                Span::raw(format!(
                    "{} Compare with past usage for this edit",
                    check(self.learn)
                )),
            ]),
        );
        if let Some(mins) = self.recommended_minutes() {
            row(
                &[ApplyEstimate],
                "",
                Line::from(vec![
                    label(ApplyEstimate, "Estimate"),
                    button(
                        ApplyEstimate,
                        &format!("Use {mins} min and find the time for me"),
                    ),
                ]),
            );
        } else if self.focus == ApplyEstimate {
            row(
                &[ApplyEstimate],
                "",
                Line::from(vec![
                    label(ApplyEstimate, "Estimate"),
                    Span::raw("No estimate available"),
                ]),
            );
        }
        row(
            &[Reserve],
            "reserve",
            input(
                Reserve,
                "Reserve (%)",
                &self.reserve,
                6,
                "Keep this much of each limit",
            ),
        );
        let count = self.message.value().trim().chars().count();
        let hint = format!("{count}/120 · Stored unencrypted");
        row(
            &[Message],
            "message",
            input(
                Message,
                "Message",
                &self.message,
                width.saturating_sub(22 + hint.len()).max(10),
                &hint,
            ),
        );
        row(
            &[Reminder],
            "reminder",
            Line::from(vec![
                label(Reminder, "Reminder"),
                Span::raw(format!(
                    "{} Remind me to send the first message myself",
                    check(self.reminder)
                )),
            ]),
        );
        if self.conflict {
            row(
                &[LoadSaved],
                "",
                Line::from(button(LoadSaved, "Load saved schedule")),
            );
        }
        row(
            &[Save, Cancel],
            "",
            Line::from(vec![
                Span::raw("  "),
                button(Save, "Save schedule"),
                Span::raw("  "),
                button(Cancel, "Cancel"),
            ]),
        );
        (rows, focus)
    }

    fn preview_rows(&self, width: usize, theme: Theme) -> Vec<Line<'static>> {
        if self.preview_dirty_since.is_some() || self.pending_preview_id.is_some() {
            return vec![Line::styled("Checking schedule...", theme.muted())];
        }
        if let Some(err) = &self.preview_error {
            return vec![Line::styled(sanitize(err), theme.alert())];
        }
        if !self.problems.is_empty() {
            return vec![Line::styled(
                "Correct the marked fields to see the preview.",
                theme.warn(),
            )];
        }
        let Some(preview) = &self.preview else {
            return vec![];
        };
        let mut out = String::new();
        if self.learn {
            format_learning(
                &mut out,
                preview.learning.as_ref(),
                self.zone.value(),
                "active minutes",
            );
        }
        if let Some(reason) = &preview.limits {
            let _ = writeln!(out, "{} {}", reason.reason, reason.instead);
        }
        if let Some(at) = preview.read_at {
            let _ = writeln!(
                out,
                "Limits read {}",
                format_local_time(at, Some(self.zone.value()))
            );
        }
        if let Some(reset) = &preview.reset {
            let _ = writeln!(
                out,
                "Current period resets {} (reported)",
                format_moment(reset, None)
            );
        }
        if preview.days.is_empty() {
            out.push_str("No upcoming workdays.\n");
        }
        for day in &preview.days {
            format_day(&mut out, day);
            if day.free.is_none()
                && let Some(est) = &day.estimate
            {
                for (name, timeline) in [("Without", &est.regular), ("With", &est.scheduled)] {
                    if name == "With" && day.request.is_none() {
                        continue;
                    }
                    let _ = writeln!(out, "    {name} request (estimate)");
                    for part in &timeline.stretches {
                        let _ = writeln!(
                            out,
                            "      {}–{} {}",
                            format_moment(&part.from, Some(&day.date)),
                            format_moment(&part.until, Some(&part.from.date)),
                            part.activity
                        );
                    }
                }
            }
        }
        if let Some(check) = &preview.check {
            format_check(&mut out, check);
        }
        out.lines()
            .flat_map(|s| wrap_line(&sanitize(s), width))
            .map(Line::raw)
            .collect()
    }
}
