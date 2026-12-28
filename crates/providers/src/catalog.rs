//! Installed CLIs, the user's choice for each provider, and known versions.
use crate::{
    launch::{Executable, Fingerprint, Inspected, Kind, Problem, file_names, inspect},
    process::{Call, Diagnostic, Operation, Outcome, run},
    search::{Search, Trust, command_name},
    values::installation_id,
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
    time::Duration,
};
use uuid::Uuid;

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
    /// The same as the ID of the installation in a snapshot.
    pub id: Uuid,
    pub provider: ProviderId,
    #[serde(serialize_with = "lossy")]
    pub path: PathBuf,
    #[serde(serialize_with = "lossy")]
    pub resolved: PathBuf,
    pub kind: Option<Kind>,
    pub status: Status,
    pub version: Option<String>,
    pub in_use: bool,
}

fn lossy<S: Serializer>(path: &Path, to: S) -> Result<S::Ok, S::Error> {
    to.serialize_str(&path.to_string_lossy())
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Unusable {
    Missing,
    /// The file that the user chose is gone. Another one may be installed.
    ChoiceMissing,
    /// In a project, the current folder, or a place anyone can write to.
    UnsafeLocation,
    NeedsConfirmation,
    Broken(Problem),
}

#[derive(Clone)]
struct Choice {
    path: PathBuf,
    /// The target the user confirmed. None for one that must stay in a known
    /// folder.
    confirmed: Option<PathBuf>,
    by_user: bool,
}

/// What the user chose, to give back to [`Catalog::restore`] after a restart.
#[derive(Clone, Debug, PartialEq)]
pub struct Selected {
    pub path: PathBuf,
    /// The resolved file, when it is outside the known folders.
    pub confirmed: Option<PathBuf>,
}

#[derive(Default)]
struct State {
    choices: HashMap<ProviderId, Choice>,
    /// Files that the user pointed to. They do not run before they are chosen.
    located: HashMap<ProviderId, PathBuf>,
    versions: HashMap<PathBuf, (Vec<(PathBuf, Fingerprint)>, String)>,
}

/// Choices last until the app closes. The host saves and restores them.
pub struct Catalog {
    search: Search,
    state: Mutex<State>,
    /// Held while the CLIs of a provider are being probed, so repeated
    /// requests do not pile up.
    probing: [Mutex<()>; 3],
    /// Shared by adapters while they run a CLI.
    running: RwLock<()>,
    closing: AtomicBool,
}

impl Catalog {
    pub fn new(search: Search) -> Self {
        Self {
            search,
            state: Mutex::default(),
            probing: Default::default(),
            running: RwLock::default(),
            closing: AtomicBool::new(false),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn installed(&self, provider: ProviderId) -> Vec<(PathBuf, Inspected)> {
        let names = file_names(command_name(provider));
        let folders = self.search.all_folders();
        let known = folders
            .iter()
            .flat_map(|folder| names.iter().map(|name| folder.join(name)));
        self.inspected(provider, known)
    }

    fn inspected(
        &self,
        provider: ProviderId,
        files: impl Iterator<Item = PathBuf>,
    ) -> Vec<(PathBuf, Inspected)> {
        let mut found: Vec<(PathBuf, Inspected)> = vec![];
        for path in files {
            let inspected = inspect(&self.search, provider, &path);
            if !matches!(inspected, Inspected::Absent | Inspected::Unsafe)
                && !found
                    .iter()
                    .any(|(_, seen)| seen.file() == inspected.file())
            {
                found.push((path, inspected));
            }
        }
        found
    }

    /// Also the files outside the search that the user chose or pointed to.
    fn offered(&self, provider: ProviderId) -> Vec<(PathBuf, Inspected)> {
        let own = {
            let state = self.state();
            let chosen = state.choices.get(&provider).map(|c| c.path.clone());
            [chosen, state.located.get(&provider).cloned()]
        };
        let found = self.installed(provider).into_iter().map(|(path, _)| path);
        self.inspected(provider, found.chain(own.into_iter().flatten()))
    }

    /// Every installation of one provider, in PATH order. Runs nothing.
    pub fn scan(&self, provider: ProviderId) -> Vec<Found> {
        self.describe(provider, self.offered(provider))
    }

    fn describe(&self, provider: ProviderId, files: Vec<(PathBuf, Inspected)>) -> Vec<Found> {
        let used = self.executable(provider).ok();
        let used = used.as_ref().map(Executable::resolved);
        files
            .into_iter()
            .filter_map(|(path, inspected)| self.found(provider, path, inspected))
            .map(|mut found| {
                found.in_use = used == Some(&found.resolved);
                if found.in_use {
                    // Also outside the known folders, once it is confirmed.
                    found.status = Status::Ready;
                }
                found
            })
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
        for probing in &self.probing {
            drop(probing.lock());
        }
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
            id: installation_id(provider, &resolved),
            provider,
            path,
            resolved,
            kind,
            status,
            version,
            in_use: false,
        })
    }

    /// Scans one provider and reads the version of each trusted CLI. This
    /// starts CLIs with `--version` only, and never an unconfirmed one.
    pub fn discover(
        &self,
        provider: ProviderId,
        cancelled: &(dyn Fn() -> bool + Sync),
    ) -> Vec<Found> {
        let probing = &self.probing[provider as usize];
        let _probing = probing.lock().unwrap_or_else(|e| e.into_inner());
        let cancelled = &|| self.closing() || cancelled();
        let mut files = self.offered(provider);
        let used = self.executable(provider).ok();
        let used = used.as_ref().map(Executable::resolved);
        for (_, inspected) in &mut files {
            if let Inspected::Usable(executable, trust) = inspected
                && (*trust == Trust::Familiar || used == Some(executable.resolved()))
            {
                let _ = self.version(executable, cancelled);
            }
        }
        self.describe(provider, files)
    }

    /// Offers a file that the user pointed to. It runs once it is selected.
    pub fn locate(&self, provider: ProviderId, path: &Path) -> Result<(), Unusable> {
        if !path.is_absolute() {
            return Err(Unusable::UnsafeLocation);
        }
        match inspect(&self.search, provider, path) {
            Inspected::Absent => Err(Unusable::Missing),
            Inspected::Unsafe => Err(Unusable::UnsafeLocation),
            Inspected::Broken(_, problem) => Err(Unusable::Broken(problem)),
            Inspected::Usable(..) => {
                self.state().located.insert(provider, path.into());
                Ok(())
            }
        }
    }

    /// Uses an installation that the user was shown. The ID names its
    /// resolved path, so the user has confirmed exactly that file.
    pub fn select(&self, provider: ProviderId, id: Uuid) -> Result<Selected, Unusable> {
        let found = self.scan(provider).into_iter().find(|f| f.id == id);
        let found = found.ok_or(Unusable::Missing)?;
        // Only outside the known folders. An update may move the others.
        let confirmed = match self.choose(provider, &found.path, None) {
            Err(Unusable::NeedsConfirmation) => Some(found.resolved),
            other => other.map(|_| None)?,
        };
        if confirmed.is_some() {
            self.choose(provider, &found.path, confirmed.as_deref())?;
        }
        Ok(Selected {
            path: found.path,
            confirmed,
        })
    }

    /// Takes back a saved choice. It is checked like any other before it runs.
    pub fn restore(&self, provider: ProviderId, selected: Selected) {
        let choice = Choice {
            path: selected.path,
            confirmed: selected.confirmed,
            by_user: true,
        };
        self.state().choices.insert(provider, choice);
    }

    /// Drops a remembered choice when saved setup no longer names one.
    pub fn clear_choice(&self, provider: ProviderId) {
        self.state().choices.remove(&provider);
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
                return checked.map_err(|reason| match reason {
                    Unusable::Missing => Unusable::ChoiceMissing,
                    other => other,
                });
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
