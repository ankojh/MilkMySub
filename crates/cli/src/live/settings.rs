//! Providers and first start share the same checks, picker and connection decisions.
use super::{
    dialogs::ConfirmDialog,
    next_id,
    settings_forms::SettingsForm,
    settings_modals::{ConfirmKind, InstallDialog, ModalResult, SettingsModals},
    text::{Theme, sanitize, wrap_line},
};
use crate::{
    engine::{EngineCommand, LiveData},
    format::{
        ALL_PROVIDERS, meter_label, meter_usage, problem_with_next_step, provider_index,
        provider_name,
    },
    provider_checks::CheckSummary,
    retention,
};
use crossterm::event::{KeyCode, KeyEvent};
use mms_domain::{Field, ProviderId};
use ratatui::{Frame, layout::Rect, text::Line};

#[derive(Default)]
struct ProviderUi {
    pending: Option<u64>,
    summary: Option<CheckSummary>,
}

pub enum SettingsAction {
    None,
    Send(EngineCommand),
    FinishFirstStart,
    Note(String),
}

const REMINDERS: usize = 3;
const TEST: usize = 4;
const HISTORY: usize = 5;
const CLEAR: usize = 6;
const REPORT: usize = 7;

#[derive(Default)]
pub struct SettingsState {
    pub first_start: bool,
    focus: usize,
    providers: [ProviderUi; 3],
    pub modals: SettingsModals,
    form: Option<SettingsForm>,
    saving: Option<u64>,
}

impl SettingsState {
    fn check(&mut self, provider: ProviderId, explicit: bool) -> EngineCommand {
        let request_id = next_id();
        self.providers[provider_index(provider)].pending = Some(request_id);
        EngineCommand::CheckProvider {
            provider,
            explicit,
            request_id,
        }
    }

    pub fn start_first_start(&mut self) -> [EngineCommand; 3] {
        self.first_start = true;
        ALL_PROVIDERS.map(|p| self.check(p, false))
    }

    pub fn reset_provider(&mut self, provider: ProviderId) {
        self.providers[provider_index(provider)] = ProviderUi::default();
    }

    pub fn on_provider_checked(&mut self, provider: ProviderId, id: u64, summary: CheckSummary) {
        let state = &mut self.providers[provider_index(provider)];
        if state.pending == Some(id) {
            state.pending = None;
            state.summary = Some(summary);
        }
    }

    pub fn on_provider_disconnected(
        &mut self,
        provider: ProviderId,
        id: u64,
        result: Result<(), String>,
    ) -> Option<String> {
        if self.providers[provider_index(provider)].pending != Some(id) {
            return None;
        }
        self.reset_provider(provider);
        Some(match result {
            Ok(()) => format!(
                "Disconnected {}. Sign-in and history are unchanged.",
                provider_name(provider)
            ),
            Err(err) => err,
        })
    }

    pub fn on_installation_chosen(
        &mut self,
        provider: ProviderId,
        id: u64,
        result: Result<String, String>,
        data: &LiveData,
    ) -> (Option<EngineCommand>, Option<String>) {
        if self.providers[provider_index(provider)].pending != Some(id) {
            return (None, None);
        }
        self.reset_provider(provider);
        match result {
            Ok(_) if data.setup.state(provider).connected == Some(false) => (
                None,
                Some("CLI saved. Press c to check and connect.".into()),
            ),
            Ok(_) => (
                Some(self.check(provider, false)),
                Some("CLI saved. Checking...".into()),
            ),
            Err(err) => (None, Some(err)),
        }
    }

    pub fn has_popup(&self) -> bool {
        self.modals.is_open() || self.form.is_some() || self.saving.is_some()
    }
    pub fn paste(&mut self, raw: &str) -> bool {
        if self.saving.is_some() {
            return false;
        }
        if self.modals.is_open() {
            return self.modals.paste(raw);
        }
        self.form.as_mut().is_some_and(|form| form.paste(raw))
    }

    pub fn saved(&mut self, id: u64, result: Result<String, String>) -> Option<String> {
        if self.saving != Some(id) {
            return None;
        }
        self.saving = None;
        match result {
            Ok(msg) => {
                self.form = None;
                Some(msg)
            }
            Err(msg) => {
                if let Some(form) = &mut self.form {
                    form.show_error(msg);
                    None
                } else {
                    Some(msg)
                }
            }
        }
    }

    pub fn modal_result(&mut self, result: ModalResult) -> SettingsAction {
        match result {
            ModalResult::None => SettingsAction::None,
            ModalResult::CloseForm => {
                self.form = None;
                SettingsAction::None
            }
            ModalResult::Send(cmd) => {
                match &cmd {
                    EngineCommand::ChooseInstallation {
                        provider,
                        request_id,
                        ..
                    } => self.providers[provider_index(*provider)].pending = Some(*request_id),
                    EngineCommand::SetRetention { request_id, .. }
                    | EngineCommand::ClearHistory { request_id }
                    | EngineCommand::SaveReminders { request_id, .. } => {
                        self.saving = Some(*request_id)
                    }
                    _ => {}
                }
                SettingsAction::Send(cmd)
            }
        }
    }

    pub fn handle_key(
        &mut self,
        key: KeyEvent,
        data: &LiveData,
        handled: &mut bool,
    ) -> SettingsAction {
        *handled = true;
        if self.saving.is_some() {
            return SettingsAction::None;
        }
        if self.modals.is_open() {
            let res = self.modals.handle_key(key);
            return self.modal_result(res);
        }
        if let Some(form) = &mut self.form {
            let res = form.handle_key(key, &mut self.modals, data.reminder_choices.as_ref());
            return self.modal_result(res);
        }
        let count = if self.first_start { 3 } else { REPORT + 1 };
        let provider = ALL_PROVIDERS.get(self.focus).copied();
        match key.code {
            KeyCode::Esc | KeyCode::Char('g') if self.first_start => {
                self.first_start = false;
                self.focus = 0;
                return SettingsAction::FinishFirstStart;
            }
            KeyCode::Up | KeyCode::Char('k') => self.focus = (self.focus + count - 1) % count,
            KeyCode::Down | KeyCode::Char('j') => self.focus = (self.focus + 1) % count,
            KeyCode::Enter | KeyCode::Char('c' | 'u' | 'x') if provider.is_some() => {
                let provider = ALL_PROVIDERS[self.focus];
                let state = &mut self.providers[self.focus];
                if state.pending.is_some() {
                    return SettingsAction::None;
                }
                let request_id = next_id();
                let cmd = match key.code {
                    KeyCode::Char('x') if data.setup.state(provider).connected == Some(true) => {
                        state.pending = Some(request_id);
                        EngineCommand::DisconnectProvider {
                            provider,
                            request_id,
                        }
                    }
                    KeyCode::Char('u') => {
                        self.modals.install = Some(InstallDialog::open(provider, request_id));
                        EngineCommand::DiscoverInstallations {
                            provider,
                            request_id,
                        }
                    }
                    KeyCode::Char('x') => return SettingsAction::None,
                    _ => self.check(provider, true),
                };
                return SettingsAction::Send(cmd);
            }
            KeyCode::Enter => match self.focus {
                REMINDERS | HISTORY => {
                    let Some(choices) = &data.reminder_choices else {
                        return SettingsAction::Note(
                            "Can't read settings. Check local storage.".into(),
                        );
                    };
                    self.form = Some(SettingsForm::open(choices, self.focus == HISTORY));
                }
                TEST => return SettingsAction::Send(EngineCommand::TestReminder),
                CLEAR => self.modals.open_confirm(
                    ConfirmDialog::new(
                        "Clear history for all providers?",
                        retention::CLEAR_WARNING,
                        "Clear history",
                        "Cancel",
                    ),
                    ConfirmKind::ClearHistory,
                ),
                REPORT => {
                    let request_id = next_id();
                    self.modals.pending_report_id = Some(request_id);
                    return SettingsAction::Send(EngineCommand::LoadReport { request_id });
                }
                _ => {}
            },
            _ => *handled = false,
        }
        SettingsAction::None
    }

    pub fn footer_hints(&self, data: &LiveData) -> Vec<(&'static str, &'static str)> {
        if self.saving.is_some() {
            return vec![("Saving...", "")];
        }
        if self.modals.is_open() {
            return self.modals.footer_hints();
        }
        if let Some(form) = &self.form {
            return form.hints();
        }
        let mut hints = vec![("↑↓", "select")];
        if let Some(&provider) = ALL_PROVIDERS.get(self.focus) {
            if self.providers[self.focus].pending.is_none() {
                if data.setup.state(provider).connected == Some(true) {
                    hints.extend([("c", "check"), ("x", "disconnect")]);
                } else {
                    hints.push(("c", "check and connect"));
                }
                hints.push(("u", "choose CLI"));
            }
        } else {
            hints.push(("Enter", "open"));
        }
        if self.first_start {
            hints.extend([("g", "overview"), ("q", "quit")]);
        }
        hints
    }

    pub fn draw_popups(&mut self, frame: &mut Frame<'_>, area: Rect, theme: Theme) {
        if let Some(form) = &self.form {
            form.draw(frame, area, theme);
        }
        self.modals.draw(frame, area, theme);
    }

    pub fn build_lines(
        &self,
        data: &LiveData,
        width: usize,
        theme: Theme,
    ) -> (Vec<Line<'static>>, (usize, usize)) {
        let mut lines = vec![];
        let mut focus = (0, 1);
        if self.first_start {
            lines.push(Line::styled("Welcome to MilkMySub", theme.title()));
            lines.push(Line::raw(
                "We check all three CLIs and connect those that answer. No messages are sent.",
            ));
            lines.push(Line::styled(
                "Press g for Overview at any time. You can change connections in Settings.",
                theme.muted(),
            ));
            lines.push(Line::raw(""));
        }
        lines.push(Line::styled("Providers", theme.heading()));
        for (index, provider) in ALL_PROVIDERS.into_iter().enumerate() {
            let start = lines.len();
            let state = data.setup.state(provider);
            let ui = &self.providers[index];
            let selected = self.focus == index;
            let marker = if selected { ">" } else { " " };
            let status = if ui.pending.is_some() {
                "Checking..."
            } else if state.connected == Some(true) {
                "Connected"
            } else {
                "Not connected"
            };
            let version = state
                .cli_version
                .as_ref()
                .map(|v| format!(" · {}", sanitize(v)))
                .unwrap_or_default();
            lines.push(Line::styled(
                format!("{marker} {}  {status}{version}", provider_name(provider)),
                if selected {
                    theme.selected_row()
                } else {
                    theme.heading()
                },
            ));
            let mut detail = |text: &str, style| {
                for line in wrap_line(&format!("    {}", sanitize(text)), width) {
                    lines.push(Line::styled(line, style));
                }
            };
            if let Some(path) = &state.chosen_path {
                detail(path, theme.muted());
            }
            let live = data
                .subscriptions
                .subscriptions
                .iter()
                .find(|s| s.provider == provider);
            if ui.pending.is_none() {
                if let Some(snapshot) = live.and_then(|s| s.snapshot.as_ref()) {
                    let mut limits = vec![];
                    if let Field::Known(plan) = &snapshot.plan {
                        limits.push(plan.clone());
                    }
                    if let Field::Known(label) = &snapshot.label {
                        limits.push(label.clone());
                    }
                    if let Field::Known(pools) = &snapshot.pools {
                        for pool in pools {
                            if let Field::Known(meters) = &pool.meters {
                                for meter in meters {
                                    limits.push(format!(
                                        "{} {}",
                                        meter_label(meter),
                                        meter_usage(&meter.reading)
                                    ));
                                }
                            }
                        }
                    }
                    if !limits.is_empty() {
                        detail(&limits.join(" · "), theme.ok());
                    }
                }
                if let Some(problem) = live.and_then(|s| s.problem) {
                    let (why, step) = problem_with_next_step(provider, problem);
                    detail(&format!("{why} {step}"), theme.warn());
                } else if let Some(summary) = &ui.summary {
                    if !matches!(
                        live.and_then(|s| s.snapshot.as_ref()).map(|s| &s.auth),
                        Some(Field::Known(
                            mms_domain::Auth::ChatGpt | mms_domain::Auth::Subscription
                        ))
                    ) || summary.next_step.is_some()
                    {
                        detail(&summary.headline, theme.muted());
                    }
                    if let Some(step) = &summary.next_step {
                        detail(step, theme.warn());
                    }
                }
            }
            if selected {
                focus = (start, lines.len());
            }
        }
        if !self.first_start {
            let choices = data.reminder_choices.as_ref();
            let quiet = choices
                .and_then(|c| c.quiet.as_ref())
                .map(|(a, b)| format!("{a}–{b}"))
                .unwrap_or_else(|| "off".into());
            let details = if choices.is_some_and(|c| c.details) {
                "on"
            } else {
                "off"
            };
            let days = choices
                .map(|c| retention::format_days(c.retention_days))
                .unwrap_or_default();
            for (index, title, label) in [
                (
                    REMINDERS,
                    "Reminders",
                    if choices.is_some() {
                        format!("Quiet hours {quiet} · Desktop notification details {details}")
                    } else {
                        "Settings unavailable".into()
                    },
                ),
                (TEST, "", "Test reminder and terminal bell".into()),
                (HISTORY, "History", format!("Keep usage history for {days}")),
                (CLEAR, "", "Clear history...".into()),
                (
                    REPORT,
                    "Diagnostics",
                    "View or save a report without personal data".into(),
                ),
            ] {
                if !title.is_empty() {
                    lines.push(Line::styled(title, theme.heading()));
                }
                if self.focus == index {
                    focus = (lines.len(), lines.len() + 1);
                    lines.push(Line::styled(format!("> {label}"), theme.selected_row()));
                } else {
                    lines.push(Line::raw(format!("  {label}")));
                }
            }
        }
        (lines, focus)
    }
}
