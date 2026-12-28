//! Only the engine worker commits changes and updates the polling baseline.
use super::{EngineCommand, EngineEvent, SaveReportResult, Worker};
use crate::{
    app,
    format::{provider_index, provider_name, unusable_text},
    installations,
    provider_checks::{self, ProviderCheck, save_connection},
    report, retention,
};
use mms_dispatch::Refused;
use mms_domain::ProviderId;
use std::{io, thread};

impl Worker {
    pub(crate) fn handle_op(&mut self, cmd: EngineCommand, refresh_view: &mut bool) {
        match cmd {
            EngineCommand::Queue { request_id, op } => self.queue_op(request_id, op),
            EngineCommand::DismissNotice(number) => {
                self.reminders.dismiss(number);
                *refresh_view = true;
            }
            EngineCommand::FinishSetup => {
                match app::with_ledger(&self.ledger, |store| store.finish_setup()) {
                    Ok(()) => self.last_setup.finished = true,
                    Err(reason) => self.note(app::unavailable_text(reason)),
                }
                *refresh_view = true;
            }
            EngineCommand::CheckProvider {
                provider,
                request_id,
                explicit,
            } => {
                // A second shell may have disconnected this provider while the
                // setup screen or installation picker was open.
                if !explicit {
                    self.sync_external();
                    *refresh_view = true;
                    if self.connected(provider) == Some(false) {
                        let _ = self.ui_tx.send(EngineEvent::ProviderChanged(provider));
                        return;
                    }
                }
                self.spawn_provider_check(provider, request_id);
            }
            EngineCommand::InternalCheckDone {
                provider,
                epoch,
                request_id,
                check,
            } => {
                self.finish_provider_check(provider, epoch, request_id, *check, refresh_view);
            }
            EngineCommand::DisconnectProvider {
                provider,
                request_id,
            } => {
                let idx = provider_index(provider);
                self.provider_epochs[idx] = self.provider_epochs[idx].wrapping_add(1);
                let saved = save_connection(&self.ledger, provider, false);
                drop(self.refresher.switch(provider, false));
                self.unsaved_disconnect[idx] = saved.is_err();
                if saved.is_ok() {
                    self.decision(provider).connected = Some(false);
                }
                self.loops.wake();
                let result = saved.map_err(app::unavailable_text);
                let _ = self.ui_tx.send(EngineEvent::ProviderDisconnected {
                    provider,
                    request_id,
                    result,
                });
                *refresh_view = true;
            }
            EngineCommand::DiscoverInstallations {
                provider,
                request_id,
            } => {
                let catalog = self.catalog.clone();
                let ui_tx = self.ui_tx.clone();
                let spawned = thread::Builder::new()
                    .name("mms-discover".to_owned())
                    .spawn(move || {
                        let installations = catalog.discover(provider, &|| false);
                        let _ = ui_tx.send(EngineEvent::InstallationsFound {
                            provider,
                            request_id,
                            installations,
                        });
                    });
                if spawned.is_err() {
                    let _ = self.ui_tx.send(EngineEvent::InstallationsFound {
                        provider,
                        request_id,
                        installations: Vec::new(),
                    });
                }
            }
            EngineCommand::InspectInstallationPath {
                provider,
                path,
                request_id,
            } => {
                let result =
                    installations::inspect_installation_path(&self.catalog, provider, &path)
                        .map_err(|reason| unusable_text(provider, reason).to_owned());
                let _ = self.ui_tx.send(EngineEvent::PathInspected {
                    provider,
                    request_id,
                    result,
                });
            }
            EngineCommand::ChooseInstallation {
                provider,
                found,
                request_id,
            } => {
                let idx = provider_index(provider);
                self.provider_epochs[idx] = self.provider_epochs[idx].wrapping_add(1);
                let result = installations::commit_installation(
                    &self.catalog,
                    &self.refresher,
                    &self.ledger,
                    provider,
                    &found,
                );
                if let Ok(chosen) = &result {
                    self.last_versions[idx] = None;
                    self.decision(provider).chosen = Some(chosen.clone());
                    self.loops.wake();
                } else {
                    let chosen = self
                        .last_setup
                        .connections
                        .iter()
                        .find(|d| d.provider == provider)
                        .and_then(|d| d.chosen.as_ref());
                    Self::apply_choice(&self.catalog, provider, chosen);
                    if self.connected(provider) == Some(true) && !self.refresher.is_on(provider) {
                        drop(self.refresher.switch(provider, true));
                    }
                }
                let result = result.map(|_| found.resolved.display().to_string());
                let _ = self.ui_tx.send(EngineEvent::InstallationChosen {
                    provider,
                    request_id,
                    result,
                });
                *refresh_view = true;
            }
            EngineCommand::PreviewSchedule {
                pool,
                form,
                learn,
                request_id,
            } => {
                let result = self
                    .schedules
                    .preview_edit(pool, &form, learn)
                    .map(Box::new);
                let _ = self.ui_tx.send(EngineEvent::SchedulePreviewed {
                    pool,
                    request_id,
                    result,
                });
            }
            EngineCommand::SaveSchedule {
                pool,
                base_revision,
                form,
                request_id,
            } => {
                let result = self.schedules.save(pool, base_revision, &form);
                if result.is_ok() {
                    self.last_plans = self.read_plans();
                    self.loops.wake();
                }
                let _ = self.ui_tx.send(EngineEvent::ScheduleSaved {
                    pool,
                    request_id,
                    result,
                });
                *refresh_view = true;
            }
            EngineCommand::SkipSchedule {
                pool,
                base_revision,
                work_date,
            } => {
                let result = match self.schedules.skip(pool, base_revision, &work_date) {
                    Ok(_) => {
                        self.last_plans = self.read_plans();
                        self.loops.wake();
                        Ok(format!("Skipped the request for {work_date}."))
                    }
                    Err(refused) => Err(refused_summary(refused)),
                };
                let _ = self.ui_tx.send(EngineEvent::ScheduleActionDone { result });
                *refresh_view = true;
            }
            EngineCommand::UndoSkipSchedule {
                pool,
                base_revision,
            } => {
                let result = match self.schedules.undo_skip(pool, base_revision) {
                    Ok(_) => {
                        self.last_plans = self.read_plans();
                        self.loops.wake();
                        Ok("Restored the skipped request.".to_owned())
                    }
                    Err(refused) => Err(refused_summary(refused)),
                };
                let _ = self.ui_tx.send(EngineEvent::ScheduleActionDone { result });
                *refresh_view = true;
            }
            EngineCommand::EnableSchedule {
                pool,
                base_revision,
                first,
            } => {
                let result = self
                    .schedules
                    .enable(pool, base_revision, first)
                    .map(|_| "Automatic sending is on. Resume scheduling if paused.".to_owned())
                    .map_err(refused_summary);
                self.last_plans = self.read_plans();
                self.loops.wake();
                let _ = self.ui_tx.send(EngineEvent::ScheduleActionDone { result });
                *refresh_view = true;
            }
            EngineCommand::DisableSchedule { pool } => {
                let result = crate::schedule_actions::disable(&self.schedules, pool)
                    .map(|()| {
                        if pool.is_none() {
                            "All schedules are switched off.".to_owned()
                        } else {
                            "Automatic sending is switched off for this schedule.".to_owned()
                        }
                    })
                    .map_err(str::to_owned);
                self.last_plans = self.read_plans();
                self.loops.wake();
                let _ = self.ui_tx.send(EngineEvent::ScheduleActionDone { result });
                *refresh_view = true;
            }
            EngineCommand::SetActivityQuery { filter, limit } => {
                self.activity_filter = filter;
                self.activity_limit = limit.max(1);
                *refresh_view = true;
            }
            EngineCommand::SaveReminders { chosen, request_id } => {
                let saved = self.reminders.choose(&chosen);
                if saved {
                    self.last_reminding = self.read_reminding();
                    self.loops.wake();
                }
                let _ = self
                    .ui_tx
                    .send(EngineEvent::RemindersSaved { request_id, saved });
                *refresh_view = true;
            }
            EngineCommand::TestReminder => {
                let handed = self.reminders.try_out();
                let _ = self.ui_tx.send(EngineEvent::ReminderTested { handed });
            }
            EngineCommand::SetRetention {
                days,
                request_id,
                confirmed,
            } => {
                let result = if !confirmed
                    && !self
                        .reminders
                        .choices()
                        .is_some_and(|c| days >= c.retention_days)
                {
                    Err("History settings changed. Check the saved days and try again.".into())
                } else if self.schedules.keep_for(days) {
                    if days == 0 {
                        Ok("History retention set to 0 days (not recording).".to_owned())
                    } else {
                        Ok(format!(
                            "History retention set to {}.",
                            retention::format_days(days)
                        ))
                    }
                } else {
                    Err(
                        "Could not save history retention. Check free disk space and permissions."
                            .to_owned(),
                    )
                };
                let _ = self
                    .ui_tx
                    .send(EngineEvent::HistoryUpdated { request_id, result });
                *refresh_view = true;
            }
            EngineCommand::ClearHistory { request_id } => {
                let result = if self.schedules.clear() {
                    Ok("History cleared.".to_owned())
                } else {
                    Err(
                        "Could not clear history. Check free disk space and permissions."
                            .to_owned(),
                    )
                };
                let _ = self
                    .ui_tx
                    .send(EngineEvent::HistoryUpdated { request_id, result });
                *refresh_view = true;
            }
            EngineCommand::LoadReport { request_id } => {
                let text = self.schedules.report(self.reminders.access());
                let _ = self
                    .ui_tx
                    .send(EngineEvent::ReportLoaded { request_id, text });
            }
            EngineCommand::SaveReport {
                path,
                text,
                force,
                request_id,
            } => {
                let result = match report::write_report(&path, &text, force) {
                    Ok(()) => SaveReportResult::Saved,
                    Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {
                        SaveReportResult::AlreadyExists
                    }
                    Err(err) => SaveReportResult::Failed(err.to_string()),
                };
                let _ = self.ui_tx.send(EngineEvent::ReportSaved {
                    request_id,
                    path,
                    result,
                });
            }
            EngineCommand::RefreshView
            | EngineCommand::RefreshAll
            | EngineCommand::TogglePause
            | EngineCommand::Stop => {}
        }
    }

    // Passive and failed reads can return the same expired reading.
    // Request at most one refresh per reset, grouping meters by provider.
    pub(super) fn refresh_expired(&mut self, readings: &mms_refresh::Subscriptions) {
        use mms_domain::{Field, Freshness, Missing};
        for sub in &readings.subscriptions {
            let Some(snapshot) = &sub.snapshot else {
                continue;
            };
            let Field::Known(pools) = &snapshot.pools else {
                continue;
            };
            let mut expired = false;
            for pool in pools {
                let Field::Known(meters) = &pool.meters else {
                    continue;
                };
                for meter in meters {
                    if meter.freshness == Freshness::Stale(Missing::Expired)
                        && let Field::Known(at) = meter.reset_at
                        && self.refreshed_resets.insert(meter.id, at) != Some(at)
                    {
                        expired = true;
                    }
                }
            }
            if expired {
                drop(self.refresher.refresh(sub.provider));
            }
        }
    }

    fn connected(&self, provider: ProviderId) -> Option<bool> {
        if self.unsaved_disconnect[provider_index(provider)] {
            return Some(false);
        }
        self.last_setup
            .connections
            .iter()
            .find(|d| d.provider == provider)
            .and_then(|d| d.connected)
    }

    fn decision(&mut self, provider: ProviderId) -> &mut mms_storage::Decided {
        let saved = &mut self.last_setup.connections;
        let index = saved
            .iter()
            .position(|d| d.provider == provider)
            .unwrap_or_else(|| {
                saved.push(mms_storage::Decided {
                    provider,
                    connected: None,
                    chosen: None,
                });
                saved.len() - 1
            });
        &mut saved[index]
    }

    fn note(&self, text: String) {
        let _ = self.ui_tx.send(EngineEvent::Note(text));
    }

    fn spawn_provider_check(&self, provider: ProviderId, request_id: u64) {
        let idx = provider_index(provider);
        let epoch = self.provider_epochs[idx];
        let codex = self.codex.clone();
        let claude = self.claude.clone();
        let open_code = self.open_code.clone();
        let refresher = self.refresher.clone();
        let cmd_tx = self.cmd_tx.clone();
        let name = format!("mms-check-{}", provider_name(provider));
        let spawned = thread::Builder::new().name(name).spawn(move || {
            let check = provider_checks::check_provider_raw(
                &codex, &claude, &open_code, &refresher, provider,
            );
            let _ = cmd_tx.send(EngineCommand::InternalCheckDone {
                provider,
                epoch,
                request_id,
                check: Box::new(check),
            });
        });
        if spawned.is_err() {
            let _ = self.ui_tx.send(EngineEvent::ProviderChecked {
                provider,
                request_id,
                summary: provider_checks::CheckSummary {
                    version: None,
                    headline: "Could not start the check.".into(),
                    next_step: Some("Press c to try again.".into()),
                },
            });
        }
    }

    fn finish_provider_check(
        &mut self,
        provider: ProviderId,
        epoch: u64,
        request_id: u64,
        check: ProviderCheck,
        refresh_view: &mut bool,
    ) {
        let idx = provider_index(provider);
        self.sync_external();
        if epoch != self.provider_epochs[idx] {
            *refresh_view = true;
            return;
        }
        if self.refresher.is_on(provider) && self.connected(provider) != Some(true) {
            match save_connection(&self.ledger, provider, true) {
                Ok(()) => {
                    self.unsaved_disconnect[idx] = false;
                    self.decision(provider).connected = Some(true);
                }
                Err(reason) => {
                    drop(self.refresher.switch(provider, false));
                    self.note(app::unavailable_text(reason));
                }
            }
            self.loops.wake();
        }
        // A failed check after switching installations still needs normal
        // refreshes for a previously connected provider.
        if !self.refresher.is_on(provider) && self.connected(provider) == Some(true) {
            drop(self.refresher.switch(provider, true));
        }
        let zone = app::system_zone();
        let summary = provider_checks::summarize_check(provider, &check, zone.as_deref());
        if summary.version.is_some() {
            self.last_versions[idx] = summary.version.clone();
        }
        let _ = self.ui_tx.send(EngineEvent::ProviderChecked {
            provider,
            request_id,
            summary,
        });
        *refresh_view = true;
    }
}

pub(crate) fn refused_summary(refused: Refused) -> String {
    match refused {
        Refused::Outdated => "This schedule was changed in the meantime. Try again.".to_owned(),
        Refused::Moved => "The next request changed in the meantime. Try again.".to_owned(),
        Refused::NotSaved => {
            "This couldn't be saved. Check free disk space and permissions.".to_owned()
        }
        Refused::NotPossible(reasons) => reasons
            .into_iter()
            .next()
            .map(|w| format!("{} {}", w.reason, w.instead))
            .unwrap_or_else(|| "Nothing was changed.".to_owned()),
        Refused::Problems(problems) => problems
            .into_iter()
            .next()
            .map(|p| p.text)
            .unwrap_or_else(|| "Nothing was saved.".to_owned()),
    }
}
