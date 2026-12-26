//! What every adapter does before it reads, and what the window gets back.
use crate::{
    catalog::{Catalog, Unusable},
    compatibility::Support,
    launch::Executable,
    process::Outcome as Ended,
    values::local_id,
};
use mms_domain::{
    Field, Installation, InstallationId, Missing, ProviderId, Snapshot,
    adapter::{AdapterError, Outcome},
};
use serde::Serialize;

/// What the window shows for one provider. `P` says why limits are missing.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Checked<P> {
    pub version: Option<String>,
    /// What this version is known to report, and what to do without it.
    pub sign_in: Support,
    pub limits: Support,
    pub answer: Answer<P>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Answer<P> {
    /// There is no CLI that may run.
    NoCli(Unusable),
    Failed(AdapterError),
    Read {
        snapshot: Box<Snapshot>,
        /// Why a signed-in account came without its limits.
        limits_problem: Option<P>,
    },
}

impl Catalog {
    /// Known once the CLI has run.
    pub(crate) fn known_version(&self, provider: ProviderId) -> Option<String> {
        let executable = self.executable(provider).ok()?;
        executable.version().map(Into::into)
    }

    pub(crate) fn installation(&self, provider: ProviderId) -> Outcome<(Executable, Installation)> {
        let mut executable = self
            .executable(provider)
            .map_err(|_| AdapterError::IncompatibleCli)?;
        // Without a version the reading goes on, as for any untested one.
        let _ = self.version(&mut executable, &|| self.closing());
        let path = executable.resolved().to_string_lossy();
        let installation = Installation {
            id: InstallationId(local_id(provider, &["installation", &path])),
            provider,
            cli_version: match executable.version() {
                Some(version) => Field::Known(version.into()),
                None => Field::Missing(Missing::NotReported),
            },
        };
        Ok((executable, installation))
    }
}

/// What a run that gave no answer means for a reading.
pub(crate) fn unanswered(ended: Ended) -> AdapterError {
    match ended {
        Ended::TimedOut => AdapterError::Timeout,
        Ended::Cancelled => AdapterError::Cancelled,
        _ => AdapterError::IncompatibleCli,
    }
}
