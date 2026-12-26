//! Installed CLIs, the user's choice for each provider, and known versions.
use crate::{
    launch::{Executable, Fingerprint, Inspected, Kind, Problem, file_names, inspect},
    process::{Call, Diagnostic, Operation, Outcome, run},
    search::{Search, Trust, command_name},
};
use mms_domain::ProviderId;
use serde::{Serialize, Serializer};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        Mutex, MutexGuard, RwLock, RwLockReadGuard,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Duration,
};

const PROVIDERS: [ProviderId; 3] = [
    ProviderId::Codex,
    ProviderId::ClaudeCode,
    ProviderId::OpenCode,
];

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Ready,
    /// Outside the known install folders. Show the resolved path and ask.
    NeedsConfirmation,
    Broken(Problem),
}

/// One installation. Links to the same program appear once.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Found {
    pub provider: ProviderId,
    #[serde(serialize_with = "lossy")]
    pub path: PathBuf,
    #[serde(serialize_with = "lossy")]
    pub resolved: PathBuf,
    pub kind: Option<Kind>,
    pub status: Status,
    pub version: Option<String>,
}

fn lossy<S: Serializer>(path: &Path, to: S) -> Result<S::Ok, S::Error> {
    to.serialize_str(&path.to_string_lossy())
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Unusable {
    Missing,
    /// In a project, the current folder, or a place anyone can write to.
    UnsafeLocation,
    NeedsConfirmation,
    Broken(Problem),
}

#[derive(Clone)]
struct Choice {
    path: PathBuf,
    /// The target the user confirmed. None for an automatic choice, which
    /// must stay in a known folder.
    confirmed: Option<PathBuf>,
    by_user: bool,
}

#[derive(Default)]
struct State {
    choices: HashMap<ProviderId, Choice>,
    versions: HashMap<PathBuf, (Vec<(PathBuf, Fingerprint)>, String)>,
}

/// Choices last until the app closes. Saving them belongs to setup.
pub struct Catalog {
    search: Search,
    state: Mutex<State>,
    /// Held while CLIs are being probed, so repeated requests do not pile up.
    probing: Mutex<()>,
    /// Shared by adapters while they run a CLI.
    running: RwLock<()>,
    closing: AtomicBool,
}

impl Catalog {
    pub fn new(search: Search) -> Self {
        Self {
            search,
            state: Mutex::default(),
            probing: Mutex::default(),
            running: RwLock::default(),
            closing: AtomicBool::new(false),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn installed(&self, provider: ProviderId) -> Vec<(PathBuf, Inspected)> {
        let names = file_names(command_name(provider));
        let mut found: Vec<(PathBuf, Inspected)> = vec![];
        for folder in self.search.all_folders() {
            for path in names.iter().map(|name| folder.join(name)) {
                let inspected = inspect(&self.search, provider, &path);
                if matches!(inspected, Inspected::Absent | Inspected::Unsafe)
                    || found
                        .iter()
                        .any(|(_, seen)| seen.file() == inspected.file())
                {
                    continue;
                }
                found.push((path, inspected));
            }
        }
        found
    }

    /// Every installation of one provider, in PATH order. Runs nothing.
    pub fn scan(&self, provider: ProviderId) -> Vec<Found> {
        self.installed(provider)
            .into_iter()
            .filter_map(|(path, inspected)| self.found(provider, path, inspected))
            .collect()
    }

    /// Hold this while running a CLI, and stop once `closing` is true. None
    /// when the app is closing already.
    pub(crate) fn enter(&self) -> Option<RwLockReadGuard<'_, ()>> {
        let running = self.running.read().unwrap_or_else(|e| e.into_inner());
        (!self.closing()).then_some(running)
    }

    pub(crate) fn closing(&self) -> bool {
        self.closing.load(Ordering::Relaxed)
    }

    /// Stop every CLI and wait until its processes are gone. Call on exit:
    /// they run in their own group, so they would outlive the app.
    pub fn shut_down(&self) {
        self.closing.store(true, Ordering::Relaxed);
        drop(self.probing.lock());
        drop(self.running.write());
    }

    fn found(&self, provider: ProviderId, path: PathBuf, inspected: Inspected) -> Option<Found> {
        let (resolved, kind, status, version) = match inspected {
            Inspected::Absent | Inspected::Unsafe => return None,
            Inspected::Broken(file, problem) => (file, None, Status::Broken(problem), None),
            Inspected::Usable(executable, trust) => {
                let status = if trust == Trust::Familiar {
                    Status::Ready
                } else {
                    Status::NeedsConfirmation
                };
                let version = self.cached_version(&executable);
                (executable.resolved, Some(executable.kind), status, version)
            }
        };
        Some(Found {
            provider,
            path,
            resolved,
            kind,
            status,
            version,
        })
    }

    /// Scan every provider and read the version of each trusted CLI. This
    /// starts CLIs with `--version` only, and never an unconfirmed one.
    pub fn discover(&self, cancelled: &(dyn Fn() -> bool + Sync)) -> Vec<Found> {
        let _probing = self.probing.lock().unwrap_or_else(|e| e.into_inner());
        let cancelled = &|| self.closing() || cancelled();
        thread::scope(|scope| {
            let searches = PROVIDERS.map(|provider| {
                scope.spawn(move || {
                    let mut all = vec![];
                    for (path, mut inspected) in self.installed(provider) {
                        if let Inspected::Usable(executable, Trust::Familiar) = &mut inspected {
                            let _ = self.version(executable, cancelled);
                        }
                        all.extend(self.found(provider, path, inspected));
                    }
                    all
                })
            });
            let found = searches
                .into_iter()
                .flat_map(|s| s.join().unwrap_or_default());
            found.collect()
        })
    }

    /// Use this file for a provider. An unfamiliar one is refused until
    /// `confirmed` names the resolved path that the user was shown.
    pub fn choose(
        &self,
        provider: ProviderId,
        path: &Path,
        confirmed: Option<&Path>,
    ) -> Result<Executable, Unusable> {
        if !path.is_absolute() {
            return Err(Unusable::UnsafeLocation);
        }
        let choice = Choice {
            path: path.into(),
            confirmed: confirmed.map(Into::into),
            by_user: true,
        };
        let executable = self.check(provider, &choice)?;
        self.state().choices.insert(provider, choice);
        Ok(executable)
    }

    fn check(&self, provider: ProviderId, choice: &Choice) -> Result<Executable, Unusable> {
        match inspect(&self.search, provider, &choice.path) {
            Inspected::Absent => Err(Unusable::Missing),
            Inspected::Unsafe => Err(Unusable::UnsafeLocation),
            Inspected::Broken(_, problem) => Err(Unusable::Broken(problem)),
            Inspected::Usable(mut executable, trust) => {
                if trust != Trust::Familiar
                    && choice.confirmed.as_ref() != Some(&executable.resolved)
                {
                    return Err(Unusable::NeedsConfirmation);
                }
                executable.version = self.cached_version(&executable);
                Ok(*executable)
            }
        }
    }

    /// The CLI to run for a provider, checked again on every call. If the
    /// user's choice stops working this fails and never picks another one.
    pub fn executable(&self, provider: ProviderId) -> Result<Executable, Unusable> {
        let choice = self.state().choices.get(&provider).cloned();
        if let Some(choice) = choice {
            let checked = self.check(provider, &choice);
            if checked.is_ok() || choice.by_user {
                return checked;
            }
        }
        let mut reason = Unusable::Missing;
        for (path, inspected) in self.installed(provider) {
            let this = match inspected {
                Inspected::Usable(mut executable, Trust::Familiar) => {
                    executable.version = self.cached_version(&executable);
                    let choice = Choice {
                        path,
                        confirmed: None,
                        by_user: false,
                    };
                    self.state().choices.insert(provider, choice);
                    return Ok(*executable);
                }
                Inspected::Usable(..) => Unusable::NeedsConfirmation,
                Inspected::Broken(_, problem) => Unusable::Broken(problem),
                Inspected::Absent | Inspected::Unsafe => continue,
            };
            if reason == Unusable::Missing {
                reason = this;
            }
        }
        self.state().choices.remove(&provider);
        Err(reason)
    }

    fn cached_version(&self, executable: &Executable) -> Option<String> {
        let state = self.state();
        let (files, version) = state.versions.get(&executable.resolved)?;
        (*files == executable.files).then(|| version.clone())
    }

    /// Read `--version`, unless this exact file already answered.
    pub fn version(
        &self,
        executable: &mut Executable,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Option<Diagnostic>, Diagnostic> {
        executable.version = self.cached_version(executable);
        if executable.version.is_some() {
            return Ok(None);
        }
        let call = Call {
            operation: Operation::Version,
            args: &["--version".into()],
            input: b"",
            timeout: Duration::from_secs(10),
            max_output: 64 * 1024,
        };
        let (result, mut diagnostic) = run(executable, &call, cancelled);
        if diagnostic.outcome != Outcome::Succeeded {
            return Err(diagnostic);
        }
        let Some(version) = result.ok().and_then(|output| parse_version(&output.stdout)) else {
            diagnostic.outcome = Outcome::Malformed;
            return Err(diagnostic);
        };
        self.state().versions.insert(
            executable.resolved.clone(),
            (executable.files.clone(), version.clone()),
        );
        diagnostic.version = Some(version.clone());
        executable.version = Some(version);
        Ok(Some(diagnostic))
    }
}

/// Accepts `1.2.3`, `codex-cli 1.2.3-beta.1` or `1.2.3 (Name)`, and nothing
/// that could carry other output into a stored version.
fn parse_version(output: &[u8]) -> Option<String> {
    let line = std::str::from_utf8(output).ok()?.lines().next()?;
    let version = line.split_whitespace().find_map(|word| {
        let word = word.strip_prefix('v').unwrap_or(word);
        let core = word.split(['-', '+']).next()?;
        let parts: Vec<_> = core.split('.').collect();
        let numeric =
            |p: &&str| (1..=9).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_digit());
        (parts.len() == 3 && parts.iter().all(numeric)).then_some(word)
    })?;
    let plain = |b: u8| b.is_ascii_alphanumeric() || b".-+".contains(&b);
    (version.len() <= 40 && version.bytes().all(plain)).then(|| version.to_owned())
}
