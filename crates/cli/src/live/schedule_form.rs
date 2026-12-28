//! Interactive schedule form matching `src/ScheduleForm.tsx`: every field,
//! debounced live preview, inline field checks, history estimate, and conflict
//! recovery without losing typed edits.
use super::{
    dialogs::{ConfirmDialog, ZonePickerDialog},
    next_id,
    widgets::TextInput,
};
use crate::{
    engine::{EngineCommand, refused_summary},
    schedule_format::subscription_name,
};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use mms_dispatch::{Form, Pause, Preview, Problem, Refused, Subscription};
use mms_domain::{PoolId, ProviderId};
use std::time::{Duration, Instant};

mod view;
const MAX_BREAKS: usize = 10;
const MAX_DAYS_OFF: usize = 366;
pub const PREVIEW_DEBOUNCE: Duration = Duration::from_millis(220);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FormField {
    Provider,
    Weekdays,
    Start,
    End,
    Zone,
    BreakStart(usize),
    BreakEnd(usize),
    BreakRemove(usize),
    AddBreak,
    DayOff(usize),
    DayOffRemove(usize),
    AddDayOff,
    RequestMode,
    RequestTime,
    ActiveMinutes,
    Learn,
    ApplyEstimate,
    Reserve,
    Message,
    Reminder,
    LoadSaved,
    Save,
    Cancel,
}

/// Outcome of handling one key inside [`ScheduleEditor`].
pub enum EditorAction {
    None,
    Send(EngineCommand),
    Close { note: Option<String> },
}

pub struct ScheduleEditor {
    pub pool: PoolId,
    pub title: String,
    pub uses: Vec<ProviderId>,
    pub base_revision: u32,
    initial_form: Form,

    pub provider: ProviderId,
    pub weekdays: [bool; 7],
    weekday_cursor: usize,
    pub start: TextInput,
    pub end: TextInput,
    pub zone: TextInput,
    pub breaks: Vec<(TextInput, TextInput)>,
    pub days_off: Vec<TextInput>,
    pub request_manual: bool,
    pub request_time: TextInput,
    pub active_minutes: TextInput,
    pub learn: bool,
    pub reserve: TextInput,
    pub message: TextInput,
    pub reminder: bool,

    pub focus: FormField,
    pub preview: Option<Preview>,
    pub problems: Vec<Problem>,
    pub preview_error: Option<String>,
    pub save_error: Option<String>,
    pub conflict: bool,
    pub preview_dirty_since: Option<Instant>,
    pub pending_preview_id: Option<u64>,
    pub pending_save_id: Option<u64>,
    pub saving: bool,

    pub zone_picker: Option<ZonePickerDialog>,
    pub discard_confirm: Option<ConfirmDialog>,
    scroll: u16,
    preview_scroll: usize,
    preview_step: usize,
}

impl ScheduleEditor {
    pub fn from_subscription(sub: &Subscription) -> Self {
        let form = sub.form.clone();
        let mut uses: Vec<ProviderId> = sub.uses.iter().map(|u| u.provider).collect();
        if !uses.contains(&form.provider) {
            uses.push(form.provider);
        }
        let request_manual = form.request.is_some();
        let request_time = TextInput::new(form.request.clone().unwrap_or_default());
        let breaks = form
            .breaks
            .iter()
            .map(|p| {
                (
                    TextInput::new(p.start.clone()),
                    TextInput::new(p.end.clone()),
                )
            })
            .collect();
        let days_off = form
            .days_off
            .iter()
            .map(|d| TextInput::new(d.clone()))
            .collect();
        let focus = if uses.len() > 1 {
            FormField::Provider
        } else {
            FormField::Weekdays
        };
        Self {
            pool: sub.pool,
            title: subscription_name(sub),
            uses,
            base_revision: sub.saved.as_ref().map_or(0, |s| s.revision),
            provider: form.provider,
            weekdays: form.weekdays,
            weekday_cursor: 0,
            start: TextInput::new(form.start.clone()),
            end: TextInput::new(form.end.clone()),
            zone: TextInput::new(form.zone.clone()),
            breaks,
            days_off,
            request_manual,
            request_time,
            active_minutes: TextInput::new(form.active_minutes.clone()),
            learn: false,
            reserve: TextInput::new(form.reserve.clone()),
            message: TextInput::new(form.message.clone()),
            reminder: form.reminder,
            initial_form: form,
            focus,
            preview: sub.saved.as_ref().and_then(|s| s.preview.clone()),
            problems: Vec::new(),
            preview_error: None,
            save_error: None,
            conflict: false,
            preview_dirty_since: None,
            pending_preview_id: None,
            pending_save_id: None,
            saving: false,
            zone_picker: None,
            discard_confirm: None,
            scroll: 0,
            preview_scroll: 0,
            preview_step: 1,
        }
    }

    pub fn to_form(&self) -> Form {
        Form {
            provider: self.provider,
            zone: self.zone.value().to_owned(),
            weekdays: self.weekdays,
            start: self.start.value().to_owned(),
            end: self.end.value().to_owned(),
            breaks: self
                .breaks
                .iter()
                .map(|(s, e)| Pause {
                    start: s.value().to_owned(),
                    end: e.value().to_owned(),
                })
                .collect(),
            days_off: self.days_off.iter().map(|d| d.value().to_owned()).collect(),
            request: self
                .request_manual
                .then(|| self.request_time.value().to_owned()),
            active_minutes: self.active_minutes.value().to_owned(),
            reserve: self.reserve.value().to_owned(),
            message: self.message.value().to_owned(),
            reminder: self.reminder,
        }
    }

    pub fn is_dirty(&self) -> bool {
        self.to_form() != self.initial_form
    }

    fn input(&mut self) -> Option<&mut TextInput> {
        use FormField::*;
        Some(match self.focus {
            Start => &mut self.start,
            End => &mut self.end,
            Zone => &mut self.zone,
            BreakStart(i) => &mut self.breaks.get_mut(i)?.0,
            BreakEnd(i) => &mut self.breaks.get_mut(i)?.1,
            DayOff(i) => self.days_off.get_mut(i)?,
            RequestTime => &mut self.request_time,
            ActiveMinutes => &mut self.active_minutes,
            Reserve => &mut self.reserve,
            Message => &mut self.message,
            _ => return None,
        })
    }

    pub fn recommended_minutes(&self) -> Option<u16> {
        if !self.learn || self.pending_preview_id.is_some() || self.preview_dirty_since.is_some() {
            return None;
        }
        self.preview
            .as_ref()?
            .learning
            .as_ref()?
            .recommendation
            .as_ref()
            .map(|r| r.minutes)
    }

    pub fn build_preview_command(&mut self, request_id: u64) -> EngineCommand {
        self.preview_dirty_since = None;
        self.pending_preview_id = Some(request_id);
        EngineCommand::PreviewSchedule {
            pool: self.pool,
            form: Box::new(self.to_form()),
            learn: self.learn,
            request_id,
        }
    }

    /// Fires a debounced preview command when the debounce window has elapsed.
    pub fn poll_debounced_preview(&mut self) -> Option<EngineCommand> {
        let since = self.preview_dirty_since?;
        if since.elapsed() >= PREVIEW_DEBOUNCE {
            let id = crate::live::next_id();
            Some(self.build_preview_command(id))
        } else {
            None
        }
    }

    pub fn apply_preview_result(
        &mut self,
        pool: PoolId,
        request_id: u64,
        result: Result<Box<Preview>, Refused>,
    ) -> bool {
        if pool != self.pool || self.pending_preview_id != Some(request_id) {
            return false;
        }
        self.pending_preview_id = None;
        match result {
            Ok(preview) => {
                self.preview = Some(*preview);
                self.problems.clear();
                self.preview_error = None;
            }
            Err(Refused::Problems(problems)) => {
                self.problems = problems;
                self.preview = None;
                self.preview_error = None;
            }
            Err(other) => {
                self.preview = None;
                self.preview_error = Some(refused_summary(other));
            }
        }
        true
    }

    /// Applies the background save result. Returns `Some(note)` when saved and
    /// the editor should close, or `None` when staying open (errors/conflict).
    pub fn apply_save_result(
        &mut self,
        pool: PoolId,
        request_id: u64,
        result: Result<u32, Refused>,
    ) -> Option<String> {
        if pool != self.pool || self.pending_save_id != Some(request_id) {
            return None;
        }
        self.pending_save_id = None;
        self.saving = false;
        match result {
            Ok(_) => Some(format!("Saved schedule for {}.", self.title)),
            Err(Refused::Outdated) => {
                self.conflict = true;
                self.save_error = Some(
                    "Changed elsewhere. Your edits are here. Loading replaces them.".to_owned(),
                );
                self.focus = FormField::LoadSaved;

                None
            }
            Err(Refused::Problems(problems)) => {
                if let Some(first) = problems.first() {
                    let field = field_for_problem(&first.field, self.focus);
                    if self.fields_order().contains(&field) {
                        self.focus = field;
                    }
                }
                self.problems = problems;
                self.save_error = Some("Fix the highlighted fields, then save again.".to_owned());
                None
            }
            Err(other) => {
                self.save_error = Some(refused_summary(other));
                None
            }
        }
    }

    pub fn paste(&mut self, raw: &str) -> bool {
        if self.saving {
            return false;
        }
        if let Some(picker) = &mut self.zone_picker {
            picker.paste(raw);
            return true;
        }
        if self.discard_confirm.is_some() {
            return false;
        }
        let changed = self.input().is_some_and(|i| i.paste(raw));
        if changed {
            self.mark_edited();
        }
        changed
    }

    pub fn handle_key(&mut self, key: KeyEvent, latest_sub: Option<&Subscription>) -> EditorAction {
        if self.saving {
            return EditorAction::None;
        }
        if let Some(confirm) = &mut self.discard_confirm {
            if let Some(discard) = confirm.handle_key(key) {
                self.discard_confirm = None;
                if discard {
                    return EditorAction::Close { note: None };
                }
            }
            return EditorAction::None;
        }

        if let Some(picker) = &mut self.zone_picker {
            if let Some(chosen) = picker.handle_key(key) {
                self.zone_picker = None;
                if let Some(zone) = chosen {
                    self.zone.set(zone);
                    self.mark_edited();
                    let id = crate::live::next_id();
                    return EditorAction::Send(self.build_preview_command(id));
                }
            }
            return EditorAction::None;
        }

        if key.code == KeyCode::Esc {
            return self.request_cancel();
        }

        match key.code {
            KeyCode::Tab | KeyCode::Down => {
                self.move_focus(true);
                return EditorAction::None;
            }
            KeyCode::BackTab | KeyCode::Up => {
                self.move_focus(false);
                return EditorAction::None;
            }
            _ => {}
        }

        let activate = matches!(key.code, KeyCode::Enter | KeyCode::Char(' '));
        if key.code == KeyCode::PageDown {
            self.preview_scroll += self.preview_step;
        } else if key.code == KeyCode::PageUp {
            self.preview_scroll = self.preview_scroll.saturating_sub(self.preview_step);
        } else if (key.code == KeyCode::Char('s') && key.modifiers.contains(KeyModifiers::CONTROL))
            || (activate && self.focus == FormField::Save)
        {
            self.saving = true;
            self.save_error = None;
            self.pending_preview_id = None;
            self.preview_dirty_since = None;
            let request_id = next_id();
            self.pending_save_id = Some(request_id);
            return EditorAction::Send(EngineCommand::SaveSchedule {
                pool: self.pool,
                base_revision: self.base_revision,
                form: Box::new(self.to_form()),
                request_id,
            });
        } else if self.focus == FormField::Zone && key.code == KeyCode::Enter {
            self.zone_picker = Some(ZonePickerDialog::open(self.zone.value()));
        } else if let Some(input) = self.input() {
            if input.handle_key(key) {
                self.mark_edited();
            }
        } else {
            use FormField::*;
            let arrow = matches!(key.code, KeyCode::Left | KeyCode::Right);
            match self.focus {
                Provider if arrow || activate => self.cycle_provider(key.code != KeyCode::Left),
                Weekdays if arrow => {
                    self.weekday_cursor =
                        (self.weekday_cursor + if key.code == KeyCode::Left { 6 } else { 1 }) % 7;
                    return EditorAction::None;
                }
                Weekdays if activate => {
                    self.weekdays[self.weekday_cursor] = !self.weekdays[self.weekday_cursor]
                }
                BreakRemove(i) if activate && i < self.breaks.len() => {
                    self.breaks.remove(i);
                    self.focus = AddBreak;
                }
                AddBreak if activate && self.breaks.len() < MAX_BREAKS => {
                    self.focus = BreakStart(self.breaks.len());
                    self.breaks
                        .push((TextInput::default(), TextInput::default()));
                }
                DayOffRemove(i) if activate && i < self.days_off.len() => {
                    self.days_off.remove(i);
                    self.focus = AddDayOff;
                }
                AddDayOff if activate && self.days_off.len() < MAX_DAYS_OFF => {
                    self.focus = DayOff(self.days_off.len());
                    self.days_off.push(TextInput::default());
                }
                RequestMode if activate || arrow => self.request_manual = !self.request_manual,
                Learn if activate => self.learn = !self.learn,
                ApplyEstimate if activate => {
                    let Some(minutes) = self.recommended_minutes() else {
                        return EditorAction::None;
                    };
                    self.active_minutes.set(minutes.to_string());
                    self.request_manual = false;
                    self.learn = false;
                    self.focus = ActiveMinutes;
                }
                Reminder if activate => self.reminder = !self.reminder,
                LoadSaved if activate => {
                    if let Some(sub) = latest_sub
                        && sub
                            .saved
                            .as_ref()
                            .is_some_and(|s| s.revision != self.base_revision)
                    {
                        *self = Self::from_subscription(sub);
                        return EditorAction::Send(self.build_preview_command(next_id()));
                    }
                    self.save_error =
                        Some("Waiting for the saved schedule. Try again shortly.".into());
                    return EditorAction::None;
                }
                Cancel if activate => return self.request_cancel(),
                _ => return EditorAction::None,
            }
            self.mark_edited();
        }
        EditorAction::None
    }

    fn request_cancel(&mut self) -> EditorAction {
        if self.is_dirty() {
            self.discard_confirm = Some(ConfirmDialog::discard("this schedule"));
            EditorAction::None
        } else {
            EditorAction::Close { note: None }
        }
    }

    // Invalidate the previous request immediately, even during the debounce.
    pub fn refresh_preview(&mut self) {
        if !self.saving {
            self.pending_preview_id = None;
            self.preview_dirty_since = Some(Instant::now());
        }
    }

    fn mark_edited(&mut self) {
        self.refresh_preview();
        self.preview_scroll = 0;
        self.preview = None;
        self.preview_error = None;
        self.problems.clear();
        if !self.conflict {
            self.save_error = None;
        }
    }

    fn cycle_provider(&mut self, forward: bool) {
        if self.uses.len() <= 1 {
            return;
        }
        let cur = self
            .uses
            .iter()
            .position(|&p| p == self.provider)
            .unwrap_or(0);
        let next = if forward {
            (cur + 1) % self.uses.len()
        } else {
            (cur + self.uses.len() - 1) % self.uses.len()
        };
        self.provider = self.uses[next];
    }

    fn fields_order(&self) -> Vec<FormField> {
        let mut fields = Vec::new();
        if self.uses.len() > 1 {
            fields.push(FormField::Provider);
        }
        fields.push(FormField::Weekdays);
        fields.push(FormField::Start);
        fields.push(FormField::End);
        fields.push(FormField::Zone);
        for i in 0..self.breaks.len() {
            fields.push(FormField::BreakStart(i));
            fields.push(FormField::BreakEnd(i));
            fields.push(FormField::BreakRemove(i));
        }
        if self.breaks.len() < MAX_BREAKS {
            fields.push(FormField::AddBreak);
        }
        for i in 0..self.days_off.len() {
            fields.push(FormField::DayOff(i));
            fields.push(FormField::DayOffRemove(i));
        }
        if self.days_off.len() < MAX_DAYS_OFF {
            fields.push(FormField::AddDayOff);
        }
        fields.push(FormField::RequestMode);
        if self.request_manual {
            fields.push(FormField::RequestTime);
        }
        fields.push(FormField::ActiveMinutes);
        fields.push(FormField::Learn);
        if self.recommended_minutes().is_some() || self.focus == FormField::ApplyEstimate {
            fields.push(FormField::ApplyEstimate);
        }
        fields.push(FormField::Reserve);
        fields.push(FormField::Message);
        fields.push(FormField::Reminder);
        if self.conflict {
            fields.push(FormField::LoadSaved);
        }
        fields.push(FormField::Save);
        fields.push(FormField::Cancel);
        fields
    }

    fn move_focus(&mut self, forward: bool) {
        let order = self.fields_order();
        let idx = order.iter().position(|&f| f == self.focus).unwrap_or(0);
        let next = if forward {
            (idx + 1) % order.len()
        } else {
            (idx + order.len() - 1) % order.len()
        };
        self.focus = order[next];
    }

    pub fn footer_hints(&self) -> Vec<(&'static str, &'static str)> {
        use FormField::*;
        if self.saving {
            return vec![("Saving...", "")];
        }
        if self.discard_confirm.is_some() {
            return ConfirmDialog::hints();
        }
        if self.zone_picker.is_some() {
            return vec![
                ("Type", "search"),
                ("↑↓", "select"),
                ("Enter", "choose"),
                ("Esc", "back"),
            ];
        }
        let mut hints = vec![("↑↓", "field")];
        match self.focus {
            Weekdays => hints.extend([("←→", "day"), ("Space", "toggle")]),
            Provider | RequestMode => hints.push(("←→", "change")),
            Learn | Reminder => hints.push(("Space", "toggle")),
            Zone => hints.push(("Enter", "choose zone")),
            Save | Cancel | LoadSaved | AddBreak | BreakRemove(_) | AddDayOff | DayOffRemove(_)
            | ApplyEstimate => hints.push(("Enter", "select")),
            _ => hints.push(("Ctrl+U", "clear")),
        }
        hints.extend([("PgUp/Dn", "preview"), ("Ctrl+S", "save"), ("Esc", "back")]);
        hints
    }
}

fn field_for_problem(field: &str, fallback: FormField) -> FormField {
    match field {
        "provider" => FormField::Provider,
        "weekdays" => FormField::Weekdays,
        "start" => FormField::Start,
        "end" => FormField::End,
        "zone" => FormField::Zone,
        "request" => FormField::RequestTime,
        "active_minutes" => FormField::ActiveMinutes,
        "reserve" => FormField::Reserve,
        "message" => FormField::Message,
        "reminder" => FormField::Reminder,
        other => {
            if let Some(rest) = other.strip_prefix("breaks.")
                && let Ok(i) = rest.parse::<usize>()
            {
                FormField::BreakStart(i)
            } else if let Some(rest) = other.strip_prefix("days_off.")
                && let Ok(i) = rest.parse::<usize>()
            {
                FormField::DayOff(i)
            } else {
                fallback
            }
        }
    }
}
