//! Background engine for the live `mms` terminal app.
//!
//! Owns the single-instance lock, provider refresh loop, schedule dispatcher,
//! reminders, and queue runner, and publishes plain [`LiveData`] snapshots to
//! the UI thread so drawing never holds the ledger lock or queries SQLite.
use crate::{app, format::ALL_PROVIDERS};
use mms_dispatch::{
    Access, Dispatcher, Host, Notice, Notifier, Queue, Reminders, Rows, Runner, Schedules, Signals,
    Suggestions, View,
};
use mms_domain::{JobPermission, Permission};
use mms_providers::{Catalog, Selected};
use mms_refresh::{Ledger, Refresher, Subscriptions};
use mms_storage::{Chosen, Filter, Instance, Reminding, Saved, Setup, Unavailable};
use std::{
    path::Path,
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, Sender},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

/// How often the worker checks the SQLite store for changes saved by another
/// process (for example `mms pause`, `mms connect`, `mms use`, `mms schedule set`).
const SYNC_INTERVAL: Duration = Duration::from_millis(2_500);
/// Matches desktop `keep_fresh`: retry failed disables and tick `Refresher`.
const TICK_INTERVAL: Duration = Duration::from_secs(5);
/// Maximum activity rows loaded into the live Activity tab snapshot.
const ACTIVITY_LIMIT: u32 = 100;

/// Why the live app could not start.
#[derive(Debug)]
pub enum StartError {
    AlreadyRunning,
    Unavailable(Unavailable),
    ThreadFailed(std::io::Error),
}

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

    fn tag(self) -> u8 {
        match self {
            Self::Running => 0,
            Self::Paused => 1,
            Self::StoreUnavailable => 2,
        }
    }
}

/// Plain, owned data snapshot consumed by the drawing thread.
#[derive(Clone)]
pub struct LiveData {
    pub subscriptions: Subscriptions,
    pub schedule_view: View,
    pub suggestions: Suggestions,
    pub activity: Option<Rows>,
    pub notices: Vec<Notice>,
    pub pause: PauseState,
    pub zone: Option<String>,
}

/// Messages sent from the background engine worker to the UI thread.
pub enum EngineEvent {
    Data(Box<LiveData>),
    Note(String),
}

/// Commands sent from the UI thread or internal callbacks to the worker.
#[derive(Debug)]
pub enum EngineCommand {
    RefreshView,
    RefreshAll,
    TogglePause,
    DismissOldestNotice,
    Stop,
}

/// Acquires the shared single-instance lock without requesting an existing
/// desktop window to raise itself.
pub fn acquire_instance(cache_dir: &Path) -> Result<Instance, StartError> {
    match Instance::acquire_quiet(cache_dir) {
        Ok(Some(instance)) => Ok(instance),
        Ok(None) => Err(StartError::AlreadyRunning),
        Err(_) => Err(StartError::Unavailable(Unavailable::Inaccessible)),
    }
}

/// Terminal notifier: no OS notification service is assumed in a headless/SSH
/// terminal. The UI displays notices on every tab and rings the terminal bell
/// from the UI thread.
struct TerminalNotifier;

impl Notifier for TerminalNotifier {
    fn access(&self) -> Access {
        Access::NoService
    }

    fn ask(&self) {}

    fn show(&self, _title: &str, _body: &str) -> bool {
        false
    }
}

/// Shared handles to the three background dispatch loops so callbacks can wake
/// all of them without circular construction dependencies.
#[derive(Default)]
struct Loops {
    dispatcher: OnceLock<Arc<Dispatcher>>,
    reminders: OnceLock<Arc<Reminders>>,
    runner: OnceLock<Arc<Runner>>,
}

impl Loops {
    fn wake(&self) {
        if let Some(dispatcher) = self.dispatcher.get() {
            dispatcher.wake();
        }
        if let Some(reminders) = self.reminders.get() {
            reminders.wake();
        }
        if let Some(runner) = self.runner.get() {
            runner.wake();
        }
    }
}

pub struct Engine {
    catalog: Arc<Catalog>,
    dispatcher: Arc<Dispatcher>,
    reminders: Arc<Reminders>,
    runner: Arc<Runner>,
    cmd_tx: Sender<EngineCommand>,
    worker: Option<JoinHandle<()>>,
    instance: Option<Instance>,
    stopped: AtomicBool,
}

impl Engine {
    /// Acquires the single-instance lock, opens the store, starts all loops,
    /// resumes connected providers and spawns the snapshot worker.
    pub fn open() -> Result<(Self, Receiver<EngineEvent>), StartError> {
        let cache_dir = app::cache_dir().map_err(StartError::Unavailable)?;
        let instance = acquire_instance(&cache_dir)?;
        let data_dir = app::data_dir().map_err(StartError::Unavailable)?;

        let (cmd_tx, cmd_rx) = mpsc::channel::<EngineCommand>();
        let (ui_tx, ui_rx) = mpsc::channel::<EngineEvent>();
        let loops = Arc::new(Loops::default());

        let publish_loops = loops.clone();
        let publish_tx = cmd_tx.clone();
        let (runtime, initial_setup) = app::build_runtime(&data_dir, move |_subs| {
            publish_loops.wake();
            let _ = publish_tx.send(EngineCommand::RefreshView);
        })
        .map_err(StartError::Unavailable)?;

        let remind_tx = cmd_tx.clone();
        let reminders = Reminders::new(
            runtime.schedules.clone(),
            Arc::new(TerminalNotifier),
            move || {
                let _ = remind_tx.send(EngineCommand::RefreshView);
            },
        );

        let plans_schedules = runtime.schedules.clone();
        let paused_ledger = runtime.ledger.clone();
        let dispatch_tx = cmd_tx.clone();
        let dispatch_reminders = reminders.clone();
        let dispatcher = Dispatcher::new(Host {
            refresher: runtime.refresher.clone(),
            adapters: runtime.adapters.clone(),
            ledger: runtime.ledger.clone(),
            clock: runtime.clock.clone(),
            plans: Box::new(move |_, _| plans_schedules.plans()),
            paused: Box::new(move || app::read_paused(&paused_ledger)),
            zone: Box::new(app::system_zone),
            permission: Permission::of,
            evidence: mms_providers::start_evidence,
            publish: Box::new(move |_event| {
                dispatch_reminders.wake();
                let _ = dispatch_tx.send(EngineCommand::RefreshView);
            }),
        });

        let next_dispatcher = dispatcher.clone();
        let queue = Arc::new(Queue::new(
            runtime.schedules.clone(),
            Signals {
                // Terminal sessions have no desktop idle probe; `None` reports
                // unknown idle so queued tasks stay safely blocked.
                idle: Box::new(|| None),
                bounded: mms_providers::job_bound,
                job_permission: JobPermission::of,
                next_start: Box::new(move |pool| next_dispatcher.next_start(pool)),
            },
            dirs::home_dir(),
        ));

        let runner_tx = cmd_tx.clone();
        let runner = Runner::new(queue, dispatcher.clone(), move |_event| {
            let _ = runner_tx.send(EngineCommand::RefreshView);
        });

        let _ = loops.dispatcher.set(dispatcher.clone());
        let _ = loops.reminders.set(reminders.clone());
        let _ = loops.runner.set(runner.clone());

        // Resume saved connected providers before starting the loops.
        for decided in &initial_setup.connections {
            if decided.connected == Some(true) {
                drop(runtime.refresher.switch(decided.provider, true));
            }
        }

        reminders.start().map_err(StartError::ThreadFailed)?;
        dispatcher.start().map_err(StartError::ThreadFailed)?;
        runner.start().map_err(StartError::ThreadFailed)?;

        let worker_ctx = Worker {
            catalog: runtime.catalog.clone(),
            refresher: runtime.refresher.clone(),
            schedules: runtime.schedules.clone(),
            reminders: reminders.clone(),
            ledger: runtime.ledger.clone(),
            loops,
            ui_tx,
            last_setup: initial_setup,
            last_paused: None,
            last_plans: None,
            last_reminding: None,
            last_fingerprint: None,
        };
        let worker = thread::Builder::new()
            .name("mms-live-engine".to_owned())
            .spawn(move || worker_ctx.run(cmd_rx))
            .map_err(StartError::ThreadFailed)?;

        Ok((
            Self {
                catalog: runtime.catalog,
                dispatcher,
                reminders,
                runner,
                cmd_tx,
                worker: Some(worker),
                instance: Some(instance),
                stopped: AtomicBool::new(false),
            },
            ui_rx,
        ))
    }

    pub fn catalog(&self) -> Arc<Catalog> {
        self.catalog.clone()
    }

    pub fn send(&self, cmd: EngineCommand) {
        let _ = self.cmd_tx.send(cmd);
    }

    /// Stops the worker, all dispatch loops in desktop order, any running
    /// provider CLI process groups, and releases the instance lock.
    pub fn stop(&mut self) {
        if self.stopped.swap(true, Ordering::SeqCst) {
            return;
        }
        let _ = self.cmd_tx.send(EngineCommand::Stop);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
        self.runner.stop();
        self.dispatcher.stop();
        self.reminders.stop();
        self.catalog.shut_down();
        self.dispatcher.settle();
        self.instance.take();
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.stop();
    }
}

struct Worker {
    catalog: Arc<Catalog>,
    refresher: Arc<Refresher>,
    schedules: Arc<Schedules>,
    reminders: Arc<Reminders>,
    ledger: Ledger,
    loops: Arc<Loops>,
    ui_tx: Sender<EngineEvent>,
    last_setup: Setup,
    last_paused: Option<Option<bool>>,
    last_plans: Option<Vec<Saved>>,
    last_reminding: Option<Reminding>,
    last_fingerprint: Option<Vec<u8>>,
}

impl Worker {
    fn run(mut self, cmd_rx: Receiver<EngineCommand>) {
        // Seed initial state for external-change comparisons and emit the first
        // snapshot immediately so the UI draws without waiting for CLIs.
        self.last_paused = Some(app::read_paused(&self.ledger));
        self.last_plans = self.read_plans();
        self.last_reminding = self.read_reminding();
        self.publish_snapshot();

        let mut last_sync = Instant::now();
        let mut last_tick = Instant::now();

        loop {
            let wait = SYNC_INTERVAL.saturating_sub(last_sync.elapsed());
            let mut stop = false;
            let mut refresh_view = false;
            let mut refresh_all = false;
            let mut toggle_pause = false;
            let mut dismiss_notice = false;

            match cmd_rx.recv_timeout(wait) {
                Ok(cmd) => apply_command(
                    cmd,
                    &mut stop,
                    &mut refresh_view,
                    &mut refresh_all,
                    &mut toggle_pause,
                    &mut dismiss_notice,
                ),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }

            // Drain any queued commands before doing expensive snapshot work.
            while let Ok(cmd) = cmd_rx.try_recv() {
                apply_command(
                    cmd,
                    &mut stop,
                    &mut refresh_view,
                    &mut refresh_all,
                    &mut toggle_pause,
                    &mut dismiss_notice,
                );
            }

            if stop {
                break;
            }

            if toggle_pause {
                self.handle_toggle_pause();
                refresh_view = true;
            }
            if dismiss_notice {
                self.handle_dismiss_oldest();
                refresh_view = true;
            }
            if refresh_all {
                self.sync_external();
                last_sync = Instant::now();
                drop(self.refresher.resume());
                let _ = self.ui_tx.send(EngineEvent::Note(
                    "Refreshing connected providers...".to_owned(),
                ));
                refresh_view = true;
            }

            if last_sync.elapsed() >= SYNC_INTERVAL {
                last_sync = Instant::now();
                self.sync_external();
                refresh_view = true;
            }

            if last_tick.elapsed() >= TICK_INTERVAL {
                last_tick = Instant::now();
                self.schedules.retry_disables();
                drop(self.refresher.tick(true));
            }

            if refresh_view {
                self.publish_snapshot();
            }
        }
    }

    fn handle_toggle_pause(&mut self) {
        let result = {
            let mut ledger = self.ledger.lock().unwrap_or_else(|e| e.into_inner());
            match &mut *ledger {
                Ok(store) => store.preferences().and_then(|mut prefs| {
                    prefs.scheduling = !prefs.scheduling;
                    store.set_preferences(&prefs).map(|()| prefs.scheduling)
                }),
                Err(_) => Err(std::io::Error::other("store unavailable").into()),
            }
        };
        match result {
            Ok(scheduling) => {
                self.last_paused = Some(Some(!scheduling));
                self.loops.wake();
                let note = if scheduling {
                    "Scheduling resumed."
                } else {
                    "Scheduling paused."
                };
                let _ = self.ui_tx.send(EngineEvent::Note(note.to_owned()));
            }
            Err(_) => {
                let _ = self.ui_tx.send(EngineEvent::Note(
                    "Couldn't save pause state. Check local storage.".to_owned(),
                ));
            }
        }
    }

    fn handle_dismiss_oldest(&self) {
        let notices = self.reminders.notices();
        if let Some(oldest) = notices.first() {
            self.reminders.dismiss(oldest.number);
        }
    }

    /// Detects connections, CLI path choices, pause state, schedules or
    /// reminder settings modified by another process (such as `mms pause` or
    /// `mms connect` in a second shell) and applies them live.
    fn sync_external(&mut self) {
        let mut wake_needed = false;

        if let Some(setup) = self.read_setup()
            && setup != self.last_setup
        {
            for provider in ALL_PROVIDERS {
                let old = self
                    .last_setup
                    .connections
                    .iter()
                    .find(|d| d.provider == provider);
                let new = setup.connections.iter().find(|d| d.provider == provider);
                let old_connected = old.and_then(|d| d.connected) == Some(true);
                let new_connected = new.and_then(|d| d.connected) == Some(true);
                let old_chosen = old.and_then(|d| d.chosen.as_ref());
                let new_chosen = new.and_then(|d| d.chosen.as_ref());

                if old_chosen != new_chosen {
                    match new_chosen {
                        Some(Chosen { path, confirmed }) => {
                            self.catalog.restore(
                                provider,
                                Selected {
                                    path: path.into(),
                                    confirmed: confirmed.as_ref().map(Into::into),
                                },
                            );
                        }
                        None => self.catalog.clear_choice(provider),
                    }
                    // Drop the cached reading from the old CLI before re-reading.
                    if old_connected || new_connected {
                        drop(self.refresher.switch(provider, false));
                        if new_connected {
                            drop(self.refresher.switch(provider, true));
                        }
                        wake_needed = true;
                    }
                } else if old_connected != new_connected {
                    drop(self.refresher.switch(provider, new_connected));
                    wake_needed = true;
                }
            }
            self.last_setup = setup;
        }

        let paused = app::read_paused(&self.ledger);
        if self.last_paused != Some(paused) {
            self.last_paused = Some(paused);
            wake_needed = true;
        }

        let plans = self.read_plans();
        if plans.is_some() && plans != self.last_plans {
            self.last_plans = plans;
            wake_needed = true;
        }

        let reminding = self.read_reminding();
        if reminding.is_some() && reminding != self.last_reminding {
            self.last_reminding = reminding;
            wake_needed = true;
        }

        if wake_needed {
            self.loops.wake();
        }
    }

    fn read_setup(&self) -> Option<Setup> {
        let ledger = self.ledger.lock().unwrap_or_else(|e| e.into_inner());
        ledger.as_ref().ok()?.setup().ok()
    }

    fn read_plans(&self) -> Option<Vec<Saved>> {
        let ledger = self.ledger.lock().unwrap_or_else(|e| e.into_inner());
        ledger.as_ref().ok()?.plans().ok()
    }

    fn read_reminding(&self) -> Option<Reminding> {
        let ledger = self.ledger.lock().unwrap_or_else(|e| e.into_inner());
        ledger.as_ref().ok()?.reminding().ok()
    }

    fn publish_snapshot(&mut self) {
        let pause = PauseState::from_reading(app::read_paused(&self.ledger));
        let subscriptions = self.refresher.subscriptions();
        let schedule_view = self.schedules.view();
        let suggestions = self.schedules.suggestions();
        let activity = self.schedules.activity(&Filter::default(), ACTIVITY_LIMIT);
        let notices = self.reminders.notices();
        let zone = app::system_zone();

        let fingerprint = serde_json::to_vec(&(
            &subscriptions,
            &schedule_view,
            &suggestions,
            &activity,
            &notices,
            pause.tag(),
            &zone,
        ))
        .ok();

        let changed = match (&self.last_fingerprint, &fingerprint) {
            (Some(prev), Some(curr)) => prev != curr,
            _ => true,
        };
        if changed {
            self.last_fingerprint = fingerprint;
            let data = LiveData {
                subscriptions,
                schedule_view,
                suggestions,
                activity,
                notices,
                pause,
                zone,
            };
            let _ = self.ui_tx.send(EngineEvent::Data(Box::new(data)));
        }
    }
}

fn apply_command(
    cmd: EngineCommand,
    stop: &mut bool,
    refresh_view: &mut bool,
    refresh_all: &mut bool,
    toggle_pause: &mut bool,
    dismiss_notice: &mut bool,
) {
    match cmd {
        EngineCommand::RefreshView => *refresh_view = true,
        EngineCommand::RefreshAll => *refresh_all = true,
        EngineCommand::TogglePause => *toggle_pause = true,
        EngineCommand::DismissOldestNotice => *dismiss_notice = true,
        EngineCommand::Stop => *stop = true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn second_start_is_refused_without_requesting_window() {
        let dir = tempfile::tempdir().expect("temp dir");

        let owner = Instance::acquire(dir.path())
            .expect("lock")
            .expect("first owner holds the lock");

        let second = acquire_instance(dir.path());
        assert!(matches!(second, Err(StartError::AlreadyRunning)));
        assert!(
            !owner.requested(),
            "live CLI must not ask an existing desktop window to surface"
        );
        assert!(
            !dir.path().join("show-window").exists(),
            "show-window request file must not be created"
        );

        drop(owner);
    }
}
