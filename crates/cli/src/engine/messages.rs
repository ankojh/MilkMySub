//! Messages for the live `mms` engine.
use crate::{
    format::{ALL_PROVIDERS, provider_index},
    provider_checks::{CheckSummary, ProviderCheck},
};
use mms_dispatch::{
    Choices, Chosen as ReminderChosen, Form, Notice, Preview, Refused, Rows, Suggestions, View,
};
use mms_domain::{Field, PoolId, ProviderId};
use mms_providers::Found;
use mms_refresh::Subscriptions;
use mms_storage::{Filter, Setup};
use serde::Serialize;
use std::path::PathBuf;

/// Default number of rows loaded into the live Activity tab.
pub const DEFAULT_ACTIVITY_LIMIT: u32 = 25;
/// How many additional rows "Show more" adds on the Activity tab.
pub const ACTIVITY_PAGE_STEP: u32 = 25;

/// Scheduling pause state shown in the live header.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PauseState {
    Running,
    Paused,
    /// The store could not be read; counts as paused.
    StoreUnavailable,
}

impl PauseState {
    pub fn from_reading(paused: Option<bool>) -> Self {
        match paused {
            Some(false) => Self::Running,
            Some(true) => Self::Paused,
            None => Self::StoreUnavailable,
        }
    }

    pub fn is_paused(self) -> bool {
        !matches!(self, Self::Running)
    }

    pub fn tag(self) -> u8 {
        match self {
            Self::Running => 0,
            Self::Paused => 1,
            Self::StoreUnavailable => 2,
        }
    }
}

/// Snapshot of one provider's connection and CLI selection state.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ProviderState {
    pub provider: ProviderId,
    pub connected: Option<bool>,
    pub chosen_path: Option<String>,
    pub cli_version: Option<String>,
}

/// Serializable snapshot of persisted setup decisions for the UI thread.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SetupSnapshot {
    pub finished: bool,
    pub providers: [ProviderState; 3],
}

impl SetupSnapshot {
    pub fn from_parts(
        setup: &Setup,
        subscriptions: &Subscriptions,
        cached_versions: &[Option<String>; 3],
        catalog: &mms_providers::Catalog,
    ) -> Self {
        let providers = std::array::from_fn(|idx| {
            let provider = ALL_PROVIDERS[idx];
            let decided = setup.connections.iter().find(|d| d.provider == provider);
            let cli = catalog.executable(provider).ok();
            let live_version = subscriptions
                .subscriptions
                .iter()
                .find(|s| s.provider == provider)
                .and_then(|s| s.snapshot.as_ref())
                .and_then(|snap| match &snap.installation.cli_version {
                    Field::Known(v) if !v.is_empty() => Some(v.clone()),
                    _ => None,
                });
            ProviderState {
                provider,
                connected: decided.and_then(|d| d.connected),
                chosen_path: decided
                    .and_then(|d| d.chosen.as_ref().map(|c| c.path.clone()))
                    .or_else(|| cli.as_ref().map(|c| c.resolved().display().to_string())),
                cli_version: live_version
                    .or_else(|| cached_versions[idx].clone())
                    .or_else(|| cli.as_ref()?.version().map(str::to_owned)),
            }
        });
        Self {
            finished: setup.finished,
            providers,
        }
    }

    pub fn empty() -> Self {
        Self {
            finished: true,
            providers: std::array::from_fn(|idx| ProviderState {
                provider: ALL_PROVIDERS[idx],
                connected: None,
                chosen_path: None,
                cli_version: None,
            }),
        }
    }

    /// True on first start before any provider has been connected or skipped.
    pub fn needs_first_start(&self) -> bool {
        !self.finished && self.providers.iter().all(|p| p.connected.is_none())
    }

    pub fn state(&self, provider: ProviderId) -> &ProviderState {
        &self.providers[provider_index(provider)]
    }
}

/// Plain, owned data snapshot consumed by the drawing thread.
#[derive(Clone)]
pub struct LiveData {
    pub queue: Option<mms_dispatch::QueueView>,
    pub subscriptions: Subscriptions,
    pub schedule_view: View,
    pub suggestions: Suggestions,
    pub activity: Option<Rows>,
    pub activity_filter: Filter,
    pub activity_limit: u32,
    pub notices: Vec<Notice>,
    pub pause: PauseState,
    pub zone: Option<String>,
    pub setup: SetupSnapshot,
    pub reminder_choices: Option<Choices>,
}

/// Outcome of writing a diagnostics report to disk.
#[derive(Clone, Debug)]
pub enum SaveReportResult {
    Saved,
    AlreadyExists,
    Failed(String),
}

/// Messages sent from the background engine worker to the UI thread.
pub enum EngineEvent {
    QueueDone {
        request_id: u64,
        result: Result<super::QueueReply, Refused>,
    },
    Data(Box<LiveData>),
    Note(String),
    ProviderChanged(ProviderId),
    ProviderChecked {
        provider: ProviderId,
        request_id: u64,
        summary: CheckSummary,
    },
    ProviderDisconnected {
        provider: ProviderId,
        request_id: u64,
        result: Result<(), String>,
    },
    InstallationsFound {
        provider: ProviderId,
        request_id: u64,
        installations: Vec<Found>,
    },
    PathInspected {
        provider: ProviderId,
        request_id: u64,
        result: Result<Found, String>,
    },
    InstallationChosen {
        provider: ProviderId,
        request_id: u64,
        result: Result<String, String>,
    },
    SchedulePreviewed {
        pool: PoolId,
        request_id: u64,
        result: Result<Box<Preview>, Refused>,
    },
    ScheduleSaved {
        pool: PoolId,
        request_id: u64,
        result: Result<u32, Refused>,
    },
    ScheduleActionDone {
        result: Result<String, String>,
    },
    RemindersSaved {
        request_id: u64,
        saved: bool,
    },
    ReminderTested {
        handed: bool,
    },
    HistoryUpdated {
        request_id: u64,
        result: Result<String, String>,
    },
    ReportLoaded {
        request_id: u64,
        text: String,
    },
    ReportSaved {
        request_id: u64,
        path: PathBuf,
        result: SaveReportResult,
    },
}

/// Commands sent from the UI thread or internal callbacks to the worker.
pub enum EngineCommand {
    Queue {
        request_id: u64,
        op: super::QueueOp,
    },
    RefreshView,
    RefreshAll,
    TogglePause,
    DismissNotice(u64),
    FinishSetup,
    CheckProvider {
        explicit: bool,
        provider: ProviderId,
        request_id: u64,
    },
    DisconnectProvider {
        provider: ProviderId,
        request_id: u64,
    },
    DiscoverInstallations {
        provider: ProviderId,
        request_id: u64,
    },
    InspectInstallationPath {
        provider: ProviderId,
        path: PathBuf,
        request_id: u64,
    },
    ChooseInstallation {
        provider: ProviderId,
        found: Found,
        request_id: u64,
    },
    PreviewSchedule {
        pool: PoolId,
        form: Box<Form>,
        learn: bool,
        request_id: u64,
    },
    SaveSchedule {
        pool: PoolId,
        base_revision: u32,
        form: Box<Form>,
        request_id: u64,
    },
    SkipSchedule {
        pool: PoolId,
        base_revision: u32,
        work_date: String,
    },
    UndoSkipSchedule {
        pool: PoolId,
        base_revision: u32,
    },
    EnableSchedule {
        pool: PoolId,
        base_revision: u32,
        first: mms_domain::UtcInstant,
    },
    DisableSchedule {
        pool: Option<PoolId>,
    },
    SetActivityQuery {
        filter: Filter,
        limit: u32,
    },
    SaveReminders {
        chosen: ReminderChosen,
        request_id: u64,
    },
    TestReminder,
    SetRetention {
        confirmed: bool,
        days: u16,
        request_id: u64,
    },
    ClearHistory {
        request_id: u64,
    },
    LoadReport {
        request_id: u64,
    },
    SaveReport {
        path: PathBuf,
        text: String,
        force: bool,
        request_id: u64,
    },
    /// Internal completion from a spawned provider check thread.
    InternalCheckDone {
        provider: ProviderId,
        epoch: u64,
        request_id: u64,
        check: Box<ProviderCheck>,
    },
    Stop,
}
