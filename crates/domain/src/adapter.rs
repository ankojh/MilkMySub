//! Adapters report support per operation. Inspection and refresh never send prompts.
use super::{AccountRef, Installation, InstallationId, PoolId, Snapshot, UtcInstant};
use serde::Serialize;
use std::{num::NonZeroU32, time::Duration};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Capabilities {
    pub discover: bool,
    pub inspect: bool,
    pub refresh: bool,
    pub execute: bool,
    /// An allowance without a provider identity gets a new local ID with every
    /// sign-in, so a link by the user can never reach the next account.
    pub link: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AdapterError {
    ExpiredLogin,
    PermissionDenied,
    IncompatibleCli,
    Timeout,
    Throttled {
        retry_after: Option<Duration>,
    },
    UnavailableField,
    Unsupported,
    AccountChanged,
    Cancelled,
    Offline,
    /// Only for a start: the CLI would not use the signed-in subscription, or
    /// can't show that it would.
    NotASubscription,
}

pub type Outcome<T> = Result<T, AdapterError>;

/// What a reading found out.
#[derive(Clone, Debug, PartialEq)]
pub struct Inspection {
    pub snapshot: Snapshot,
    /// Why the limits are missing, when the provider did not give them. The
    /// rest of the snapshot is still true, and may show another account.
    pub problem: Option<AdapterError>,
}

impl From<Snapshot> for Inspection {
    fn from(snapshot: Snapshot) -> Self {
        Self {
            snapshot,
            problem: None,
        }
    }
}

pub struct Request<'a> {
    pub installation: InstallationId,
    pub pool: PoolId,
    pub message: &'a str,
    /// From the decision that allowed this start. Never send at or after it.
    pub until: UtcInstant,
    pub timeout_ms: NonZeroU32,
    pub max_output_bytes: NonZeroU32,
    pub cancelled: &'a (dyn Fn() -> bool + Sync),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Receipt {
    /// The provider answered. That alone does not show that a period started.
    Accepted {
        /// The end of the new period, when a reading made afterwards shows
        /// one. None means not confirmed, and is no reason to send again.
        reset_at: Option<UtcInstant>,
    },
    /// Only when the provider clearly says that it refused the request.
    Rejected,
    Uncertain,
}

/// What came of one queued task. It has no debug output, because the text is
/// what a model wrote about the user's data. Nothing may trust that text.
#[derive(Clone, PartialEq)]
pub enum JobAnswer {
    /// The provider answered completely.
    Text(String),
    /// It may have been sent. It must never be sent again.
    Uncertain,
}

pub trait Adapter: Send + Sync {
    fn capabilities(&self) -> Capabilities;
    fn discover(&self) -> Outcome<Vec<Installation>>;
    fn inspect(&self, installation: InstallationId) -> Outcome<Inspection>;
    /// Fails with `AccountChanged` for any other account. Only a result with a
    /// `problem` may leave the account unnamed.
    fn refresh(&self, installation: InstallationId, account: AccountRef) -> Outcome<Inspection>;
    /// One request. Enforce time and output bounds and honor cancellation.
    /// An error guarantees that the request was never sent. If transmission
    /// may have occurred and the outcome is unknown (including timeout or
    /// cancellation), return Ok(Receipt::Uncertain) to prevent a second send.
    fn execute(&self, request: Request<'_>) -> Outcome<Receipt>;
    /// One request without tools for a queued task, with the same promises as
    /// [`Adapter::execute`]. Permission to start never permits this.
    fn run_job(&self, request: Request<'_>) -> Outcome<JobAnswer> {
        let _ = request;
        Err(AdapterError::Unsupported)
    }
}

pub trait WallClock: Send + Sync {
    fn now(&self) -> UtcInstant;
}

pub trait MonotonicTimer: Send + Sync {
    /// Time since an arbitrary fixed origin, independent of wall-clock changes.
    fn elapsed(&self) -> Duration;
}
