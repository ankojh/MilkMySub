//! Live terminal application for `mms` (run with no subcommand in a TTY).
mod activity;
mod dialogs;
mod overview;
mod queue;
mod schedule;
mod schedule_form;
mod settings;
mod settings_forms;
mod settings_modals;
mod terminal;
#[cfg(test)]
mod tests;
mod text;
pub use terminal::run;
pub(crate) use text::{escape_hidden, sanitize};
mod ui;
mod widgets;

fn next_id() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

use crate::{
    engine::{
        DEFAULT_ACTIVITY_LIMIT, EngineCommand, EngineEvent, LiveData, PauseState, SetupSnapshot,
    },
    live::{
        settings::SettingsAction,
        ui::{Tab, UiState},
    },
};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use mms_dispatch::{Suggestions, View};
use mms_domain::Version;
use mms_refresh::Subscriptions;
use mms_storage::Filter;
use std::collections::HashSet;

fn empty_data() -> LiveData {
    LiveData {
        queue: None,
        subscriptions: Subscriptions {
            version: Version::V1,
            revision: 0,
            subscriptions: Vec::new(),
        },
        schedule_view: View {
            readable: true,
            unsaved: false,
            zone: None,
            grace_minutes: 10,
            subscriptions: Vec::new(),
            unplanned: Vec::new(),
        },
        suggestions: Suggestions {
            waiting: Vec::new(),
            available: Vec::new(),
        },
        activity: None,
        activity_filter: Filter::default(),
        activity_limit: DEFAULT_ACTIVITY_LIMIT,
        notices: Vec::new(),
        pause: PauseState::Paused,
        zone: None,
        setup: SetupSnapshot::empty(),
        reminder_choices: None,
    }
}

fn handle_engine_event(
    event: EngineEvent,
    data: &mut LiveData,
    ui: &mut UiState,
    rung_notices: &mut HashSet<u64>,
    cmds: &mut Vec<EngineCommand>,
    note_out: &mut Option<String>,
    ring: &mut bool,
) {
    match event {
        EngineEvent::QueueDone { request_id, result } => {
            *note_out = ui.queue.done(request_id, result, data);
        }
        EngineEvent::ProviderChanged(provider) => ui.settings.reset_provider(provider),
        EngineEvent::Data(next) => {
            if let Some(ed) = &mut ui.schedule.editor
                && (next.subscriptions.revision != data.subscriptions.revision
                    || next.pause != data.pause
                    || next
                        .schedule_view
                        .subscriptions
                        .iter()
                        .find(|s| s.pool == ed.pool)
                        .and_then(|s| s.saved.as_ref())
                        != data
                            .schedule_view
                            .subscriptions
                            .iter()
                            .find(|s| s.pool == ed.pool)
                            .and_then(|s| s.saved.as_ref()))
            {
                ed.refresh_preview();
            }
            *data = *next;

            if ring_for_new_notices(data, rung_notices) {
                *ring = true;
            }
        }
        EngineEvent::Note(note) => {
            *note_out = Some(note);
        }
        EngineEvent::ProviderChecked {
            provider,
            request_id,
            summary,
        } => {
            ui.settings
                .on_provider_checked(provider, request_id, summary);
        }
        EngineEvent::ProviderDisconnected {
            provider,
            request_id,
            result,
        } => {
            *note_out = ui
                .settings
                .on_provider_disconnected(provider, request_id, result);
        }
        EngineEvent::InstallationsFound {
            provider,
            request_id,
            installations,
        } => {
            ui.settings
                .modals
                .on_installations_found(provider, request_id, installations);
        }
        EngineEvent::PathInspected {
            provider,
            request_id,
            result,
        } => {
            let action = ui
                .settings
                .modals
                .on_path_inspected(provider, request_id, result);
            let action = ui.settings.modal_result(action);
            apply_settings_action(action, ui, cmds, note_out);
        }
        EngineEvent::InstallationChosen {
            provider,
            request_id,
            result,
        } => {
            let (cmd, msg) = ui
                .settings
                .on_installation_chosen(provider, request_id, result, data);
            if let Some(cmd) = cmd {
                cmds.push(cmd);
            }
            *note_out = msg;
        }
        EngineEvent::SchedulePreviewed {
            pool,
            request_id,
            result,
        } => {
            if let Some(ed) = &mut ui.schedule.editor {
                ed.apply_preview_result(pool, request_id, result);
            }
        }
        EngineEvent::ScheduleSaved {
            pool,
            request_id,
            result,
        } => {
            if let Some(ed) = &mut ui.schedule.editor
                && let Some(msg) = ed.apply_save_result(pool, request_id, result)
            {
                ui.schedule.editor = None;
                ui.schedule.scroll_to_selection = true;
                *note_out = Some(msg);
            }
        }
        EngineEvent::ScheduleActionDone { result } => {
            *note_out = Some(match result {
                Ok(msg) | Err(msg) => msg,
            });
        }
        EngineEvent::RemindersSaved { request_id, saved } => {
            if let Some(msg) = ui.settings.saved(
                request_id,
                if saved {
                    Ok("Reminder settings saved.".into())
                } else {
                    Err("Could not save reminders. Check local storage.".into())
                },
            ) {
                *note_out = Some(msg);
            }
        }
        EngineEvent::ReminderTested { handed } => {
            *ring = true;
            *note_out = Some(if handed {
                "Test reminder sent.".to_owned()
            } else {
                "Test reminder: terminal bell rung (reminders also appear in the top bar)."
                    .to_owned()
            });
        }
        EngineEvent::HistoryUpdated { request_id, result } => {
            if let Some(msg) = ui.settings.saved(request_id, result) {
                *note_out = Some(msg);
            }
        }
        EngineEvent::ReportLoaded { request_id, text } => {
            ui.settings.modals.on_report_loaded(request_id, text);
        }
        EngineEvent::ReportSaved {
            request_id,
            path,
            result,
        } => {
            let action = ui.settings.modals.on_report_saved(request_id, path, result);
            let action = ui.settings.modal_result(action);
            apply_settings_action(action, ui, cmds, note_out);
        }
    }
}

fn apply_settings_action(
    action: SettingsAction,
    ui: &mut UiState,
    cmds: &mut Vec<EngineCommand>,
    note_out: &mut Option<String>,
) {
    match action {
        SettingsAction::None => {}
        SettingsAction::Send(cmd) => cmds.push(cmd),
        SettingsAction::FinishFirstStart => {
            cmds.push(EngineCommand::FinishSetup);
            ui.tab = Tab::Overview;
        }
        SettingsAction::Note(msg) => {
            *note_out = Some(msg);
        }
    }
}

fn handle_paste(raw: &str, ui: &mut UiState) -> bool {
    if ui.show_help {
        return false;
    }
    match ui.tab {
        Tab::Overview => false,
        Tab::Queue => ui.queue.paste(raw),
        Tab::Schedule => ui.schedule.paste(raw),
        Tab::Activity => ui.activity.paste(raw),
        Tab::Settings => ui.settings.paste(raw),
    }
}

fn ring_for_new_notices(data: &LiveData, rung: &mut HashSet<u64>) -> bool {
    let mut ring = false;
    for notice in &data.notices {
        if rung.insert(notice.number) {
            ring = true;
        }
    }
    ring
}

/// Handles a single pressed key. Returns `true` when the app should quit.
pub(crate) fn handle_key_event(
    key: KeyEvent,
    data: &LiveData,
    ui: &mut UiState,
    commands: &mut Vec<EngineCommand>,
    note_out: &mut Option<String>,
    dirty: &mut bool,
) -> bool {
    if key.modifiers.contains(KeyModifiers::CONTROL) && matches!(key.code, KeyCode::Char('c' | 'C'))
    {
        return true;
    }

    if ui.show_help {
        match key.code {
            KeyCode::Char('q') => return true,
            KeyCode::Esc | KeyCode::Char('?') | KeyCode::Enter => {
                ui.show_help = false;
                *dirty = true;
            }
            _ => {}
        }
        return false;
    }

    // Route tab-specific interactions first; active forms/text inputs consume
    // all keys so letters like `q`, `p`, `r`, `d`, `1-5` never act as commands.
    let mut handled = false;

    match ui.tab {
        Tab::Overview => {}
        Tab::Queue => {
            if let Some(cmd) = ui.queue.handle_key(key, data, &mut handled) {
                commands.push(cmd);
            }
        }
        Tab::Schedule => {
            if let Some(cmd) = ui.schedule.handle_key(key, data, &mut handled, note_out) {
                commands.push(cmd);
            }
        }
        Tab::Activity => {
            if let Some(cmd) = ui.activity.handle_key(key, data, &mut handled) {
                commands.push(cmd);
            }
        }
        Tab::Settings => {
            let action = ui.settings.handle_key(key, data, &mut handled);
            apply_settings_action(action, ui, commands, note_out);
        }
    }

    if handled {
        *dirty = true;
        return false;
    }

    if ui.blocks_global_shortcuts() {
        if ui.tab == Tab::Schedule && ui.schedule.editor.is_none() {
            let step = i32::from((ui.page_height / 2).max(1));
            match key.code {
                KeyCode::PageUp => ui.scroll_by(-step),
                KeyCode::PageDown => ui.scroll_by(step),
                KeyCode::Up => ui.scroll_by(-1),
                KeyCode::Down => ui.scroll_by(1),
                _ => {}
            }
            *dirty = true;
        }
        return false;
    }

    // On first start, stay on the providers setup screen until finished/skipped.
    if ui.settings.first_start {
        if key.code == KeyCode::Char('q') {
            return true;
        }
        return false;
    }

    match key.code {
        KeyCode::Char('q') => return true,
        KeyCode::Char('?') => {
            ui.show_help = true;
            *dirty = true;
        }
        KeyCode::Char(n @ '1'..='5') => {
            ui.tab = Tab::ALL[n as usize - '1' as usize];
            *dirty = true;
        }
        KeyCode::Tab => {
            ui.tab = ui.tab.next();
            *dirty = true;
        }
        KeyCode::BackTab => {
            ui.tab = ui.tab.prev();
            *dirty = true;
        }
        KeyCode::Esc => {
            if ui.tab != Tab::Overview {
                ui.tab = Tab::Overview;
                *dirty = true;
            }
        }
        KeyCode::Up | KeyCode::Char('k') => {
            ui.scroll_by(-1);
            *dirty = true;
        }
        KeyCode::Down | KeyCode::Char('j') => {
            ui.scroll_by(1);
            *dirty = true;
        }
        KeyCode::PageUp => {
            let step = i32::from((ui.page_height / 2).max(1));
            ui.scroll_by(-step);
            *dirty = true;
        }
        KeyCode::PageDown => {
            let step = i32::from((ui.page_height / 2).max(1));
            ui.scroll_by(step);
            *dirty = true;
        }
        KeyCode::Home => {
            ui.scroll_top();
            *dirty = true;
        }
        KeyCode::End => {
            ui.scroll_bottom();
            *dirty = true;
        }
        KeyCode::Char('r') => {
            commands.push(EngineCommand::RefreshAll);
        }
        KeyCode::Char('p') => {
            commands.push(EngineCommand::TogglePause);
        }
        KeyCode::Left | KeyCode::Right if ui.tab == Tab::Overview && data.notices.len() > 1 => {
            let count = data.notices.len();
            let step = if key.code == KeyCode::Left {
                count - 1
            } else {
                1
            };
            let index = (ui.notice_index(data) + step) % count;
            ui.notice = Some(data.notices[index].number);
            *dirty = true;
        }
        KeyCode::Char('d') if !data.notices.is_empty() => {
            commands.push(EngineCommand::DismissNotice(
                data.notices[ui.notice_index(data)].number,
            ));
        }
        _ => {}
    }
    false
}
