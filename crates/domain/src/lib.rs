//! Normalized subscription observations. No provider credentials or OS calls.
pub mod adapter;
mod message;
mod permission;
pub mod testing;

pub use message::{BadMessage, MAX_MESSAGE, Message};
pub use permission::{JobPermission, Permission};

use serde::{Deserialize, Serialize};
use std::num::NonZeroU32;
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
use uuid::Uuid;

macro_rules! local_ids {
    ($($name:ident),+) => {$(
        #[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
        pub struct $name(pub Uuid);
    )+};
}
local_ids!(InstallationId, AccountId, WorkspaceId, AllowanceId, MeterId);

macro_rules! choices {
    ($($name:ident { $($value:ident),+ })+) => {$(
        #[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
        #[serde(rename_all = "snake_case")]
        pub enum $name { $($value),+ }
    )+};
}
choices! {
    Version { V1 }
    ProviderId { Codex, ClaudeCode, OpenCode }
    Identity { Verified, UserLinked, Unresolved }
    Missing { NotReported, NotApplicable, Unsupported, SignedOut, Unverified, Expired, Offline }
    Auth { Subscription, ChatGpt, ApiKey, Bedrock, Gateway, SignedOut, Other }
    Billing { Subscription, Metered, Mixed, Unknown }
    Source { Cli, AppServer, StatusLine }
    Unit { Tokens, Requests, Credits }
    Period { Short, Weekly, Monthly, Other }
    Rule { FirstUse, Fixed, Rolling, Unknown }
    Window { Active, Inactive, Exhausted, Unknown }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Field<T> {
    Known(T),
    Missing(Missing),
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Freshness {
    Fresh,
    Stale(Missing),
    Unavailable(Missing),
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    Account,
    Workspace,
    Shared,
    ModelGroup(String),
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
pub struct AccountRef {
    pub billing_account: AccountId,
    /// Personal accounts get their own local workspace ID.
    pub workspace: WorkspaceId,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
pub struct PoolId {
    pub account: AccountRef,
    pub allowance: AllowanceId,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(try_from = "String", into = "String")]
pub struct UtcInstant(OffsetDateTime);

impl UtcInstant {
    pub fn value(self) -> OffsetDateTime {
        self.0
    }
    pub fn after(self, wait: std::time::Duration) -> Self {
        let wait = wait.try_into().unwrap_or(time::Duration::MAX);
        Self(self.0.saturating_add(wait))
    }
    pub fn before(self, wait: std::time::Duration) -> Self {
        let wait = wait.try_into().unwrap_or(time::Duration::MAX);
        Self(self.0.saturating_sub(wait))
    }
}

/// Whether two reported resets, `last` first, can be of one usage period. The
/// shortest period is five hours, and a provider can report one reset with
/// small differences, so less than an hour later is still the same one.
pub fn same_period(last: UtcInstant, reset: UtcInstant) -> bool {
    reset.value() < last.after(std::time::Duration::from_secs(60 * 60)).value()
}
impl TryFrom<String> for UtcInstant {
    type Error = &'static str;
    fn try_from(s: String) -> Result<Self, Self::Error> {
        // UTC only, with at most nanosecond precision. No lossy leap-second conversion.
        if !s.ends_with('Z')
            || s.as_bytes().get(10) != Some(&b'T')
            || s.get(17..19) == Some("60")
            || s.len() > 30
        {
            return Err("expected UTC RFC3339");
        }
        OffsetDateTime::parse(&s, &Rfc3339)
            .map(Self)
            .map_err(|_| "invalid instant")
    }
}
impl From<UtcInstant> for String {
    fn from(value: UtcInstant) -> Self {
        value.0.format(&Rfc3339).expect("parsed RFC3339")
    }
}

macro_rules! quantity {
    ($name:ident, $max:expr) => {
        #[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
        #[serde(try_from = "f64")]
        pub struct $name(f64);
        impl $name {
            pub fn value(self) -> f64 {
                self.0
            }
        }
        impl TryFrom<f64> for $name {
            type Error = &'static str;
            fn try_from(n: f64) -> Result<Self, Self::Error> {
                if (0.0..=$max).contains(&n) {
                    Ok(Self(n))
                } else {
                    Err("quantity out of range")
                }
            }
        }
    };
}
quantity!(Percentage, 100.0);
quantity!(Amount, f64::MAX);

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Native {
    pub unit: Unit,
    pub used: Amount,
    pub limit: Field<Amount>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Usage {
    Percentage {
        used: Percentage,
        native: Field<Native>,
    },
    Native {
        units: Native,
        percentage_missing: Missing,
    },
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Reading {
    pub usage: Usage,
    /// Explicit evidence only. Never derive from the percentage or reset.
    pub window: Window,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Meter {
    pub id: MeterId,
    pub source: Field<Source>,
    pub observed_at: Field<UtcInstant>,
    pub freshness: Freshness,
    pub period: Field<Period>,
    pub scope: Field<Scope>,
    pub rule: Field<Rule>,
    pub duration_seconds: Field<NonZeroU32>,
    pub reset_at: Field<UtcInstant>,
    pub reading: Field<Reading>,
}

impl Meter {
    pub fn window(&self) -> Window {
        match &self.reading {
            Field::Known(r) => r.window,
            Field::Missing(_) => Window::Unknown,
        }
    }

    /// Necessary evidence only. Never authorizes execution.
    pub fn has_inactive_evidence(&self) -> bool {
        self.freshness == Freshness::Fresh
            && matches!(self.observed_at, Field::Known(_))
            && self.rule == Field::Known(Rule::FirstUse)
            && self.window() == Window::Inactive
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Pool {
    pub allowance: AllowanceId,
    pub identity: Identity,
    /// Known empty means confirmed absence. Missing means no evidence.
    pub meters: Field<Vec<Meter>>,
}

/// Whether this CLI version can prove everything a start depends on: the
/// sign-in, the limits, that no window runs, and that paid use is ruled out.
/// Says nothing about [`Permission`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum StartEvidence {
    /// Local CLI. The user opts into a zero-use estimate of inactivity.
    /// Claude reports subscription use but cannot exclude paid fallback.
    Scheduled,
    Verified,
    /// Something is missing in the audited version.
    Incomplete,
    /// This version was never audited, or is not known.
    UntestedVersion,
}

/// When the user works, by the local clock.
#[derive(Clone, Debug, PartialEq)]
pub struct Schedule {
    pub revision: u32,
    /// IANA name.
    pub zone: String,
    /// Monday is bit zero. A shift belongs to the day on which it starts.
    pub weekdays: u8,
    pub start_minute: u16,
    /// On the next day unless it is after the start.
    pub end_minute: u16,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Installation {
    pub id: InstallationId,
    pub provider: ProviderId,
    pub cli_version: Field<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Snapshot {
    pub version: Version,
    pub installation: Installation,
    pub source: Field<Source>,
    pub observed_at: Field<UtcInstant>,
    pub account: Field<AccountRef>,
    pub label: Field<String>,
    pub plan: Field<String>,
    pub auth: Field<Auth>,
    pub billing: Field<Billing>,
    pub pools: Field<Vec<Pool>>,
}

impl Snapshot {
    pub fn confirmed_pool(&self, index: usize) -> Option<PoolId> {
        let Field::Known(account) = self.account else {
            return None;
        };
        let Field::Known(pools) = &self.pools else {
            return None;
        };
        let pool = pools.get(index)?;
        (pool.identity != Identity::Unresolved).then_some(PoolId {
            account,
            allowance: pool.allowance,
        })
    }
}
