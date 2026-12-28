//! Shared start-up for CLI commands: storage, provider catalog, refresh service,
//! schedules and clean shutdown of child process groups.
use crate::output;
use mms_dispatch::{Schedules, Sources};
use mms_domain::{Permission, ProviderId, adapter::Adapter};
use mms_providers::{Catalog, Claude, Codex, OpenCode, Search, Selected, StatusLine, SystemClock};
use mms_refresh::{Ledger, Pending, Refresher, Subscriptions};
use mms_storage::{Chosen, Setup, Store, Unavailable};
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

/// Matches `identifier` in `src-tauri/tauri.conf.json`, so the CLI and desktop
/// app share one data folder and one instance lock folder.
const APP_ID: &str = "com.ankojh.milkmysub";

/// Shared core services constructed for both one-shot commands and the live engine.
pub struct Runtime {
    pub catalog: Arc<Catalog>,
    pub codex: Arc<Codex>,
    pub claude: Arc<Claude>,
    pub open_code: Arc<OpenCode>,
    pub adapters: Vec<(ProviderId, Arc<dyn Adapter>)>,
    pub refresher: Arc<Refresher>,
    pub schedules: Arc<Schedules>,
    pub ledger: Ledger,
    pub clock: Arc<SystemClock>,
}

pub struct App {
    pub catalog: Arc<Catalog>,
    pub codex: Arc<Codex>,
    pub claude: Arc<Claude>,
    pub open_code: Arc<OpenCode>,
    pub refresher: Arc<Refresher>,
    pub schedules: Arc<Schedules>,
    pub ledger: Ledger,
    pub clock: Arc<SystemClock>,
    interrupted: Arc<AtomicBool>,
}

/// Where MilkMySub keeps its SQLite store and helper files.
pub fn data_dir() -> Result<PathBuf, Unavailable> {
    // On Windows `dirs::data_dir` ignores environment variables, so tests
    // running the debug binary point `APPDATA` at a temporary home folder.
    #[cfg(all(windows, debug_assertions))]
    if let Some(dir) = std::env::var_os("APPDATA").filter(|d| !d.is_empty()) {
        let dir = PathBuf::from(dir);
        if dir.is_absolute() {
            return Ok(dir.join(APP_ID));
        }
    }
    dirs::data_dir()
        .map(|dir| dir.join(APP_ID))
        .ok_or(Unavailable::Inaccessible)
}

/// Where MilkMySub keeps its single-instance lock, matching the desktop app.
pub fn cache_dir() -> Result<PathBuf, Unavailable> {
    #[cfg(all(windows, debug_assertions))]
    if let Some(dir) = std::env::var_os("LOCALAPPDATA").filter(|d| !d.is_empty()) {
        let dir = PathBuf::from(dir);
        if dir.is_absolute() {
            return Ok(dir.join(APP_ID));
        }
    }
    dirs::cache_dir()
        .map(|dir| dir.join(APP_ID))
        .ok_or(Unavailable::Inaccessible)
}

/// System IANA time zone, if available.
pub fn system_zone() -> Option<String> {
    iana_time_zone::get_timezone().ok()
}

/// Runs `work` against the shared ledger, surfacing any storage error.
pub fn with_ledger<T>(
    ledger: &Ledger,
    work: impl FnOnce(&mut Store) -> mms_storage::Result<T>,
) -> Result<T, Unavailable> {
    let mut guard = ledger.lock().unwrap_or_else(|e| e.into_inner());
    match &mut *guard {
        Ok(store) => work(store).map_err(Unavailable::from),
        Err(reason) => Err(*reason),
    }
}

/// Reads the saved pause preference from the ledger. `None` when the store
/// cannot be read, which counts as paused.
pub fn read_paused(ledger: &Ledger) -> Option<bool> {
    let ledger = ledger.lock().unwrap_or_else(|e| e.into_inner());
    let prefs = ledger.as_ref().ok()?.preferences().ok()?;
    Some(!prefs.scheduling)
}

/// Opens the store, creates the provider catalog, adapters, refresher and
/// schedules, and restores saved CLI choices. Does not install any signal
/// handler or read any provider.
pub fn build_runtime(
    dir: &Path,
    publish: impl Fn(Subscriptions) + Send + Sync + 'static,
) -> Result<(Runtime, Setup), Unavailable> {
    let mut store = Store::open(dir).map_err(Unavailable::from)?;
    // Expired samples are harmless. The next launch retries cleanup.
    let _ = store.cleanup_now();
    let setup = store.setup().map_err(Unavailable::from)?;
    let ledger: Ledger = Arc::new(Mutex::new(Ok(store)));

    let catalog = Arc::new(Catalog::new(Search::system()));
    let clock = Arc::new(SystemClock);
    let status_line = StatusLine::system(dir, false);
    let codex = Arc::new(Codex::new(catalog.clone(), clock.clone()).with_scheduled_starts());
    let claude =
        Arc::new(Claude::new(catalog.clone(), clock.clone(), status_line).with_scheduled_starts());
    let open_code = Arc::new(OpenCode::new(catalog.clone(), clock.clone()));
    let adapters: Vec<(ProviderId, Arc<dyn Adapter>)> = vec![
        (ProviderId::Codex, codex.clone()),
        (ProviderId::ClaudeCode, claude.clone()),
        (ProviderId::OpenCode, open_code.clone()),
    ];
    let refresher = Refresher::new(adapters.clone(), ledger.clone(), clock.clone(), publish);

    let paused_ledger = ledger.clone();
    let schedules = Arc::new(Schedules::new(Sources {
        refresher: refresher.clone(),
        adapters: adapters.clone(),
        ledger: ledger.clone(),
        clock: clock.clone(),
        paused: Box::new(move || read_paused(&paused_ledger)),
        zone: Box::new(system_zone),
        permission: Permission::scheduled,
        evidence: mms_providers::scheduled_evidence,
    }));

    restore_choices(&catalog, &setup);

    Ok((
        Runtime {
            catalog,
            codex,
            claude,
            open_code,
            adapters,
            refresher,
            schedules,
            ledger,
            clock,
        },
        setup,
    ))
}

impl App {
    /// Opens the shared store, builds the provider adapters, restores saved
    /// CLI choices and installs the Ctrl+C handler. Does not read any provider.
    pub fn open() -> Result<Self, Unavailable> {
        let dir = data_dir()?;
        let (runtime, _) = build_runtime(&dir, |_| {})?;
        let interrupted = Arc::new(AtomicBool::new(false));
        install_interrupt(runtime.catalog.clone(), interrupted.clone());

        Ok(Self {
            catalog: runtime.catalog,
            codex: runtime.codex,
            claude: runtime.claude,
            open_code: runtime.open_code,
            refresher: runtime.refresher,
            schedules: runtime.schedules,
            ledger: runtime.ledger,
            clock: runtime.clock,
            interrupted,
        })
    }

    /// Reads setup state from the store without hiding storage errors.
    pub fn try_setup(&self) -> Result<Setup, Unavailable> {
        self.try_store(|store| store.setup())
    }

    /// Switches on saved connected providers (or just `only`) and waits for
    /// their readings to finish, returning an error if the store cannot be read.
    pub fn try_resume(&self, only: Option<ProviderId>) -> Result<(), Unavailable> {
        let setup = self.try_setup()?;
        let pendings: Vec<Pending> = setup
            .connections
            .into_iter()
            .filter(|decided| decided.connected == Some(true))
            .filter(|decided| only.is_none_or(|wanted| wanted == decided.provider))
            .filter_map(|decided| self.refresher.switch(decided.provider, true))
            .collect();
        for pending in pendings {
            pending.wait();
        }
        Ok(())
    }

    /// Runs `work` against the store, surfacing any storage error.
    pub fn try_store<T>(
        &self,
        work: impl FnOnce(&mut Store) -> mms_storage::Result<T>,
    ) -> Result<T, Unavailable> {
        with_ledger(&self.ledger, work)
    }

    pub fn interrupted(&self) -> bool {
        self.interrupted.load(Ordering::SeqCst)
    }

    /// Stops any running provider CLIs before exit.
    pub fn shut_down(&self) {
        self.catalog.shut_down();
    }
}

impl Drop for App {
    fn drop(&mut self) {
        self.catalog.shut_down();
    }
}

pub fn restore_choices(catalog: &Catalog, setup: &Setup) {
    for decided in &setup.connections {
        if let Some(Chosen { path, confirmed }) = &decided.chosen {
            let selected = Selected {
                path: path.into(),
                confirmed: confirmed.as_ref().map(Into::into),
            };
            catalog.restore(decided.provider, selected);
        }
    }
}

/// Provider CLIs run in their own process group, so shut them down on Ctrl+C.
fn install_interrupt(catalog: Arc<Catalog>, interrupted: Arc<AtomicBool>) {
    let _ = ctrlc::set_handler(move || {
        if !interrupted.swap(true, Ordering::SeqCst) {
            catalog.shut_down();
            std::process::exit(130);
        }
    });
}

/// Writes the human-readable reason and recovery step for an unavailable store to stderr.
pub fn report_unavailable(reason: Unavailable) {
    output::write_stderr(&format!("{}\n", unavailable_text(reason)));
}

pub fn unavailable_text(reason: Unavailable) -> String {
    let (why, recovery) = unavailable_message(reason);
    format!("{why} {recovery}")
}

fn unavailable_message(reason: Unavailable) -> (&'static str, &'static str) {
    match reason {
        Unavailable::NewerVersion => (
            "Your data was saved by a newer version of MilkMySub.",
            "Update MilkMySub, then try again.",
        ),
        Unavailable::Locked => (
            "Another program is using MilkMySub's data.",
            "Close other copies of MilkMySub, then try again.",
        ),
        Unavailable::DiskFull => (
            "There isn't enough free disk space.",
            "Free some space, then try again.",
        ),
        Unavailable::Damaged => (
            "The data file can't be read.",
            "Keep the file. Restore it from a backup if you have one, then try again.",
        ),
        Unavailable::Inaccessible => (
            "MilkMySub can't open its data folder.",
            "Check that your user account can write to the application data folder, then try again.",
        ),
    }
}
