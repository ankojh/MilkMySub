//! Modal dialogs owned by the live Settings tab: CLI installation picker,
//! custom path inspection, confirmation prompts, and diagnostics report viewer.
use crate::{
    engine::{EngineCommand, SaveReportResult},
    format::provider_name,
    installations,
    live::{
        dialogs::{ConfirmDialog, PathDialog, TextViewerDialog, draw_centered_popup},
        text::{Theme, sanitize, truncate_width, wrap_line},
        widgets::adjust_scroll,
    },
};
use crossterm::event::{KeyCode, KeyEvent};
use mms_domain::ProviderId;
use mms_providers::{Found, InstallPage, Status};
use ratatui::{
    Frame,
    layout::Rect,
    style::Style,
    text::Line,
    widgets::{Block, Borders, Paragraph},
};
use std::path::PathBuf;

/// Interactive installation picker for one provider.
pub struct InstallDialog {
    pub provider: ProviderId,
    pub loading: bool,
    pub pending_id: Option<u64>,
    pub items: Vec<Found>,
    pub selected: usize,
    pub scroll: u16,
    pub error: Option<String>,
}

impl InstallDialog {
    pub fn open(provider: ProviderId, request_id: u64) -> Self {
        Self {
            provider,
            loading: true,
            pending_id: Some(request_id),
            items: Vec::new(),
            selected: 0,
            scroll: 0,
            error: None,
        }
    }

    pub fn draw(&mut self, frame: &mut Frame<'_>, area: Rect, theme: Theme) {
        let rect = draw_centered_popup(frame, area, 76, area.height.saturating_sub(2).max(12));
        let title = format!(" Choose {} installation ", provider_name(self.provider));
        let block = Block::default()
            .title(title)
            .borders(Borders::ALL)
            .border_style(theme.focus_label());
        let inner = block.inner(rect);
        frame.render_widget(block, rect);

        let inner_w = usize::from(inner.width).max(10);
        let list_h = usize::from(inner.height.saturating_sub(2)).max(1);

        let mut lines: Vec<Line<'static>> = Vec::new();
        let mut focus_range = (0usize, 1usize);

        if self.loading {
            lines.push(Line::styled(
                " Searching for installed CLIs...",
                theme.warn(),
            ));
        } else {
            if self.items.is_empty() {
                let msg = format!(
                    " No {} CLI found. Install from {}, or enter a path below.",
                    provider_name(self.provider),
                    InstallPage::from(self.provider).address()
                );
                for wrapped in wrap_line(&msg, inner_w) {
                    lines.push(Line::styled(wrapped, theme.muted()));
                }
                lines.push(Line::raw(""));
            } else {
                for (idx, found) in self.items.iter().enumerate() {
                    let start = lines.len();
                    let active = idx == self.selected;
                    let marker = if active { "> " } else { "  " };
                    let in_use = if found.in_use { " [in use]" } else { "" };
                    let head = format!(
                        "{marker}{}{in_use}",
                        sanitize(&found.path.display().to_string())
                    );
                    let style = if active {
                        theme.selected_row()
                    } else {
                        Style::default()
                    };
                    lines.extend(
                        wrap_line(&head, inner_w)
                            .into_iter()
                            .map(|s| Line::styled(s, style)),
                    );
                    if found.resolved != found.path {
                        let res = format!(
                            "    Resolved: {}",
                            sanitize(&found.resolved.display().to_string())
                        );
                        lines.extend(
                            wrap_line(&res, inner_w)
                                .into_iter()
                                .map(|s| Line::styled(s, theme.muted())),
                        );
                    }
                    let version = found.version.as_deref().unwrap_or("unknown");
                    let status = installations::installation_status_text(found.status);
                    let meta = sanitize(&format!("    Version: {version} · Status: {status}"));
                    let meta_style = match found.status {
                        Status::Ready => theme.muted(),
                        Status::NeedsConfirmation => theme.warn(),
                        Status::Broken(_) => theme.alert(),
                    };
                    lines.push(Line::styled(truncate_width(&meta, inner_w), meta_style));
                    if active {
                        focus_range = (start, lines.len());
                    }
                }
                lines.push(Line::raw(""));
            }

            let custom_idx = self.items.len();
            let active = self.selected == custom_idx;
            let start = lines.len();
            let style = if active {
                theme.button_focused()
            } else {
                theme.button_idle()
            };
            lines.push(Line::styled(" [ Enter another path... ]", style));
            if active {
                focus_range = (start, start + 1);
            }

            if let Some(err) = &self.error {
                lines.push(Line::raw(""));
                for wrapped in wrap_line(&format!(" {}", sanitize(err)), inner_w) {
                    lines.push(Line::styled(wrapped, theme.alert()));
                }
            }
        }

        adjust_scroll(
            &mut self.scroll,
            focus_range.0,
            focus_range.1,
            list_h,
            lines.len(),
        );
        let body_area = Rect::new(inner.x, inner.y, inner.width, list_h as u16);
        let hint_area = Rect::new(
            inner.x,
            inner.y + inner.height.saturating_sub(1),
            inner.width,
            1,
        );
        frame.render_widget(Paragraph::new(lines).scroll((self.scroll, 0)), body_area);
        frame.render_widget(
            Paragraph::new(Line::styled(
                truncate_width(
                    " Up/Down select · Enter choose · o enter path · Esc close",
                    inner_w,
                ),
                theme.muted(),
            )),
            hint_area,
        );
    }
}

/// Action carried by a [`ConfirmDialog`].
pub enum ConfirmKind {
    UnfamiliarCli { provider: ProviderId, found: Found },
    ShortenRetention { days: u16 },
    ClearHistory,
    OverwriteReport { path: PathBuf, text: String },
    DiscardSettings,
    DiscardPath,
}

/// Action carried by a [`PathDialog`].
pub enum PathKind {
    CustomCli {
        provider: ProviderId,
        pending_id: Option<u64>,
    },
    SaveReport {
        text: String,
        pending_id: Option<u64>,
    },
}

/// Container for all Settings modal dialogs.
#[derive(Default)]
pub struct SettingsModals {
    pub install: Option<InstallDialog>,
    pub report_viewer: Option<TextViewerDialog>,
    pub pending_report_id: Option<u64>,
    pub path_dialog: Option<(PathDialog, PathKind)>,
    pub confirm_dialog: Option<(ConfirmDialog, ConfirmKind)>,
}

/// Result returned to [`crate::live::settings::SettingsState`] from a modal step.
pub enum ModalResult {
    None,
    Send(EngineCommand),
    CloseForm,
}

impl SettingsModals {
    pub fn is_open(&self) -> bool {
        self.pending_report_id.is_some()
            || self.confirm_dialog.is_some()
            || self.path_dialog.is_some()
            || self.install.is_some()
            || self.report_viewer.is_some()
    }

    pub fn paste(&mut self, raw: &str) -> bool {
        if self.confirm_dialog.is_none()
            && let Some((dialog, _)) = &mut self.path_dialog
        {
            dialog.paste(raw);
            return true;
        }
        false
    }

    pub fn open_confirm(&mut self, dialog: ConfirmDialog, kind: ConfirmKind) {
        self.confirm_dialog = Some((dialog, kind));
    }

    pub fn handle_key(&mut self, key: KeyEvent) -> ModalResult {
        if self.pending_report_id.is_some() {
            if key.code == KeyCode::Esc {
                self.pending_report_id = None;
            }
            return ModalResult::None;
        }
        if let Some((dialog, _)) = &mut self.confirm_dialog {
            if let Some(confirmed) = dialog.handle_key(key) {
                let Some((_, kind)) = self.confirm_dialog.take() else {
                    return ModalResult::None;
                };
                if !confirmed {
                    return ModalResult::None;
                }
                return match kind {
                    ConfirmKind::UnfamiliarCli { provider, found } => {
                        self.install = None;
                        self.path_dialog = None;
                        let id = crate::live::next_id();
                        ModalResult::Send(EngineCommand::ChooseInstallation {
                            provider,
                            found,
                            request_id: id,
                        })
                    }
                    ConfirmKind::ShortenRetention { days } => {
                        let id = crate::live::next_id();
                        ModalResult::Send(EngineCommand::SetRetention {
                            confirmed: true,
                            days,
                            request_id: id,
                        })
                    }
                    ConfirmKind::ClearHistory => {
                        let id = crate::live::next_id();
                        ModalResult::Send(EngineCommand::ClearHistory { request_id: id })
                    }
                    ConfirmKind::OverwriteReport { path, text } => {
                        let id = crate::live::next_id();
                        if let Some((dialog, PathKind::SaveReport { pending_id, .. })) =
                            &mut self.path_dialog
                        {
                            dialog.busy = true;
                            *pending_id = Some(id);
                        }
                        ModalResult::Send(EngineCommand::SaveReport {
                            path,
                            text,
                            force: true,
                            request_id: id,
                        })
                    }
                    ConfirmKind::DiscardPath => {
                        self.path_dialog = None;
                        ModalResult::None
                    }
                    ConfirmKind::DiscardSettings => ModalResult::CloseForm,
                };
            }
            return ModalResult::None;
        }

        if let Some((dialog, kind)) = &mut self.path_dialog {
            if let Some(answer) = dialog.handle_key(key) {
                match answer {
                    None => {
                        if dialog.changed() {
                            self.open_confirm(
                                ConfirmDialog::discard("the file path"),
                                ConfirmKind::DiscardPath,
                            );
                        } else {
                            self.path_dialog = None;
                        }
                    }
                    Some(raw_path) => {
                        let id = crate::live::next_id();
                        dialog.busy = true;
                        match kind {
                            PathKind::CustomCli {
                                provider,
                                pending_id,
                            } => {
                                *pending_id = Some(id);
                                return ModalResult::Send(EngineCommand::InspectInstallationPath {
                                    provider: *provider,
                                    path: PathBuf::from(raw_path),
                                    request_id: id,
                                });
                            }
                            PathKind::SaveReport { text, pending_id } => {
                                *pending_id = Some(id);
                                return ModalResult::Send(EngineCommand::SaveReport {
                                    path: PathBuf::from(raw_path),
                                    text: text.clone(),
                                    force: false,
                                    request_id: id,
                                });
                            }
                        }
                    }
                }
            }
            return ModalResult::None;
        }

        if let Some(install) = &mut self.install {
            let max_idx = install.items.len();
            match key.code {
                KeyCode::Esc => {
                    self.install = None;
                }
                KeyCode::Up | KeyCode::Char('k') if !install.loading => {
                    install.selected = install.selected.saturating_sub(1);
                    install.error = None;
                }
                KeyCode::Down | KeyCode::Char('j') if !install.loading => {
                    if install.selected < max_idx {
                        install.selected += 1;
                    }
                    install.error = None;
                }
                KeyCode::Char('o') if !install.loading => {
                    let provider = install.provider;
                    self.open_custom_cli_prompt(provider);
                }
                KeyCode::Enter if !install.loading => {
                    let provider = install.provider;
                    if install.selected == install.items.len() {
                        self.open_custom_cli_prompt(provider);
                    } else if let Some(found) = install.items.get(install.selected).cloned() {
                        return self.select_found(provider, found);
                    }
                }
                _ => {}
            }
            return ModalResult::None;
        }

        if let Some(viewer) = &mut self.report_viewer {
            match key.code {
                KeyCode::Esc => {
                    self.report_viewer = None;
                }
                KeyCode::Up | KeyCode::Char('k') => viewer.scroll_by(-1),
                KeyCode::Down | KeyCode::Char('j') => viewer.scroll_by(1),
                KeyCode::PageUp => viewer.scroll_by(-i32::from((viewer.page_height / 2).max(1))),
                KeyCode::PageDown => viewer.scroll_by(i32::from((viewer.page_height / 2).max(1))),
                KeyCode::Home => viewer.scroll = 0,
                KeyCode::End => viewer.scroll = viewer.max_scroll,
                KeyCode::Char('s') => {
                    let text = viewer.text.clone();
                    self.path_dialog = Some((
                        PathDialog::new(
                            "Save diagnostics report",
                            "Enter the file path to save the shown report text. Existing files will ask before overwriting.",
                            "",
                            "/path/to/report.txt",
                        ),
                        PathKind::SaveReport {
                            text,
                            pending_id: None,
                        },
                    ));
                }
                _ => {}
            }
        }
        ModalResult::None
    }

    fn open_custom_cli_prompt(&mut self, provider: ProviderId) {
        self.path_dialog = Some((
            PathDialog::new(
                format!("Enter {} CLI path", provider_name(provider)),
                "Enter the full path to the CLI executable. MilkMySub inspects it without running it first.",
                "",
                "/usr/local/bin/...",
            ),
            PathKind::CustomCli {
                provider,
                pending_id: None,
            },
        ));
    }

    fn select_found(&mut self, provider: ProviderId, found: Found) -> ModalResult {
        match found.status {
            Status::Broken(problem) => {
                let msg = crate::format::unusable_text(
                    provider,
                    mms_providers::Unusable::Broken(problem),
                )
                .to_owned();
                if let Some(install) = &mut self.install {
                    install.error = Some(msg);
                }
                ModalResult::None
            }
            Status::NeedsConfirmation => {
                let notice = installations::confirm_path_notice(provider, &found);
                self.confirm_dialog = Some((
                    ConfirmDialog::new(
                        "Confirm CLI installation",
                        format!("{notice}\n\nUse this file?"),
                        "Use this file",
                        "Cancel",
                    ),
                    ConfirmKind::UnfamiliarCli { provider, found },
                ));
                ModalResult::None
            }
            Status::Ready => {
                self.install = None;
                self.path_dialog = None;
                let id = crate::live::next_id();
                ModalResult::Send(EngineCommand::ChooseInstallation {
                    provider,
                    found,
                    request_id: id,
                })
            }
        }
    }

    pub fn on_installations_found(
        &mut self,
        provider: ProviderId,
        request_id: u64,
        installations: Vec<Found>,
    ) {
        if let Some(dialog) = &mut self.install
            && dialog.provider == provider
            && dialog.pending_id == Some(request_id)
        {
            dialog.loading = false;
            dialog.pending_id = None;
            dialog.selected = installations.iter().position(|f| f.in_use).unwrap_or(0);
            dialog.items = installations;
        }
    }

    pub fn on_path_inspected(
        &mut self,
        provider: ProviderId,
        request_id: u64,
        result: Result<Found, String>,
    ) -> ModalResult {
        let matches = matches!(
            &self.path_dialog,
            Some((_, PathKind::CustomCli { provider: p, pending_id: Some(id) }))
                if *p == provider && *id == request_id
        );
        if !matches {
            return ModalResult::None;
        }
        match result {
            Ok(found) => {
                if let Status::Broken(problem) = found.status {
                    if let Some((dialog, PathKind::CustomCli { pending_id, .. })) =
                        &mut self.path_dialog
                    {
                        dialog.busy = false;
                        *pending_id = None;
                        dialog.error = Some(
                            crate::format::unusable_text(
                                provider,
                                mms_providers::Unusable::Broken(problem),
                            )
                            .to_owned(),
                        );
                    }
                    return ModalResult::None;
                }
                if let Some((dialog, PathKind::CustomCli { pending_id, .. })) =
                    &mut self.path_dialog
                {
                    dialog.busy = false;
                    *pending_id = None;
                }
                self.select_found(provider, found)
            }
            Err(err) => {
                if let Some((dialog, PathKind::CustomCli { pending_id, .. })) =
                    &mut self.path_dialog
                {
                    dialog.busy = false;
                    *pending_id = None;
                    dialog.error = Some(err);
                }
                ModalResult::None
            }
        }
    }

    pub fn on_report_loaded(&mut self, request_id: u64, text: String) {
        if self.pending_report_id != Some(request_id) {
            return;
        }
        self.pending_report_id = None;
        self.report_viewer = Some(TextViewerDialog::new(
            "Diagnostics report (no personal data)",
            text,
            Some("Up/Down/PgUp/PgDn scroll · s save to file · Esc close".to_owned()),
        ));
    }

    pub fn on_report_saved(
        &mut self,
        request_id: u64,
        path: PathBuf,
        result: SaveReportResult,
    ) -> ModalResult {
        let Some((dialog, PathKind::SaveReport { text, pending_id })) = &mut self.path_dialog
        else {
            return ModalResult::None;
        };
        if *pending_id != Some(request_id) {
            return ModalResult::None;
        }
        *pending_id = None;
        dialog.busy = false;
        match result {
            SaveReportResult::Saved => {
                self.path_dialog = None;
                if let Some(viewer) = &mut self.report_viewer {
                    viewer.action_hint = Some(format!(
                        "Saved to {}",
                        sanitize(&path.display().to_string())
                    ));
                }
                return ModalResult::None;
            }
            SaveReportResult::AlreadyExists => {
                self.confirm_dialog = Some((
                    ConfirmDialog::new(
                        "File already exists",
                        format!("Overwrite {} with this report?", path.display()),
                        "Overwrite",
                        "Cancel",
                    ),
                    ConfirmKind::OverwriteReport {
                        path,
                        text: text.clone(),
                    },
                ));
            }
            SaveReportResult::Failed(err) => {
                dialog.error = Some(format!("Could not write file: {err}"))
            }
        }
        ModalResult::None
    }

    pub fn footer_hints(&self) -> Vec<(&'static str, &'static str)> {
        if self.pending_report_id.is_some() || self.install.as_ref().is_some_and(|i| i.loading) {
            return vec![("Esc", "cancel")];
        }
        if self.confirm_dialog.is_some() {
            ConfirmDialog::hints()
        } else if let Some((dialog, _)) = &self.path_dialog {
            if dialog.busy {
                return vec![("Working...", "")];
            }
            vec![
                ("Ctrl+U", "clear"),
                ("Enter", "continue"),
                ("Esc", "cancel"),
            ]
        } else if self.install.is_some() {
            vec![
                ("Up/Down", "select"),
                ("Enter", "choose"),
                ("o", "enter path"),
                ("Esc", "close"),
            ]
        } else {
            vec![("Up/Down/PgDn", "scroll"), ("s", "save"), ("Esc", "close")]
        }
    }

    pub fn draw(&mut self, frame: &mut Frame<'_>, area: Rect, theme: Theme) {
        if let Some(viewer) = &mut self.report_viewer {
            viewer.draw(frame, area, theme);
        }
        if let Some(install) = &mut self.install {
            install.draw(frame, area, theme);
        }
        if let Some((dialog, _)) = &self.path_dialog {
            dialog.draw(frame, area, theme);
        }
        if let Some((confirm, _)) = &mut self.confirm_dialog {
            confirm.draw(frame, area, theme);
        }
    }
}
