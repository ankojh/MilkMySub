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
    Throttled { retry_after: Option<Duration> },
    UnavailableField,
    Unsupported,
    AccountChanged,
    Cancelled,
    Offline,
}

pub type Outcome<T> = Result<T, AdapterError>;

pub struct Request<'a> {
    pub installation: InstallationId,
    pub pool: PoolId,
    pub message: &'a str,
    pub timeout_ms: NonZeroU32,
    pub max_output_bytes: NonZeroU32,
    pub cancelled: &'a (dyn Fn() -> bool + Sync),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Receipt {
    Accepted,
    Rejected,
    Uncertain,
}

pub trait Adapter: Send + Sync {
    fn capabilities(&self) -> Capabilities;
    fn discover(&self) -> Outcome<Vec<Installation>>;
    fn inspect(&self, installation: InstallationId) -> Outcome<Snapshot>;
    fn refresh(&self, installation: InstallationId, account: AccountRef) -> Outcome<Snapshot>;
    /// One request. Enforce time and output bounds and honor cancellation.
    /// An error guarantees that the request was never sent. If transmission
    /// may have occurred and the outcome is unknown (including timeout or
    /// cancellation), return Ok(Receipt::Uncertain) to prevent a second send.
    fn execute(&self, request: Request<'_>) -> Outcome<Receipt>;
}

pub trait WallClock: Send + Sync {
    fn now(&self) -> UtcInstant;
}

pub trait MonotonicTimer: Send + Sync {
    /// Time since an arbitrary fixed origin, independent of wall-clock changes.
    fn elapsed(&self) -> Duration;
}
