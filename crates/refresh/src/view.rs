//! What the window gets, and how old data may be.
use mms_domain::{
    AllowanceId, Field, Freshness, Meter, Missing, Pool, PoolId, ProviderId, Snapshot, UtcInstant,
    Version, adapter::AdapterError,
};
use serde::Serialize;
use std::time::Duration;

/// Limits that the app reads itself are old after two missed readings.
const ACTIVE: Duration = Duration::from_secs(10 * 60);
/// Others arrive only while the provider's program is used.
const PASSIVE: Duration = Duration::from_secs(60 * 60);

/// The answer of the host and the event after every change.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Subscriptions {
    pub version: Version,
    /// Grows with every change. A smaller one is older.
    pub revision: u64,
    /// Only the sources that are switched on.
    pub subscriptions: Vec<Subscription>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Subscription {
    pub provider: ProviderId,
    /// A refresh reads the sign-in again. New limits come only from the
    /// provider's own program.
    pub passive: bool,
    /// The last good one. Its meters are stale while there is a problem.
    pub snapshot: Option<Snapshot>,
    pub problem: Option<Problem>,
    /// Allowances that nothing may use until they have an identity.
    pub held: Vec<Held>,
}

impl Subscription {
    /// Readings that are older are stale.
    pub fn max_age(&self) -> Duration {
        max_age(self.passive)
    }
}

fn max_age(passive: bool) -> Duration {
    if passive { PASSIVE } else { ACTIVE }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Problem {
    Provider(AdapterError),
    /// The store refused the last result, so the older one stays.
    NotSaved,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Held {
    pub allowance: AllowanceId,
    /// Pools of this provider that could be the same one.
    pub possible_duplicates: Vec<PoolId>,
}

/// Marks what is no longer current. Observation times stay as they were.
pub(crate) fn aged(
    mut snapshot: Snapshot,
    problem: Option<Problem>,
    passive: bool,
    now: UtcInstant,
) -> Snapshot {
    let limit = max_age(passive);
    if let Field::Known(pools) = &mut snapshot.pools {
        let meters = pools.iter_mut().filter_map(|pool| match &mut pool.meters {
            Field::Known(meters) => Some(meters),
            Field::Missing(_) => None,
        });
        for meter in meters.flatten() {
            if meter.freshness == Freshness::Fresh
                && let Some(reason) = stale(meter, problem, limit, now)
            {
                meter.freshness = Freshness::Stale(reason);
            }
        }
    }
    snapshot
}

fn stale(
    meter: &Meter,
    problem: Option<Problem>,
    limit: Duration,
    now: UtcInstant,
) -> Option<Missing> {
    if matches!(meter.reset_at, Field::Known(at) if at.value() <= now.value()) {
        return Some(Missing::Expired);
    }
    match age(meter, now) {
        None => Some(Missing::Unverified),
        _ if problem == Some(Problem::Provider(AdapterError::Offline)) => Some(Missing::Offline),
        Some(age) if age > limit || problem.is_some() => Some(Missing::NotReported),
        Some(_) => None,
    }
}

/// None without a time, or with one in the future.
fn age(meter: &Meter, now: UtcInstant) -> Option<Duration> {
    let Field::Known(at) = meter.observed_at else {
        return None;
    };
    (now.value() - at.value()).try_into().ok()
}

/// Every limit has to be there, current and measured within `max_age`. One that
/// the provider says does not exist has no reading.
pub(crate) fn recent(pool: &Pool, now: UtcInstant, max_age: Duration) -> bool {
    let Field::Known(meters) = &pool.meters else {
        return false;
    };
    !meters.is_empty()
        && meters.iter().all(|meter| {
            meter.freshness == Freshness::Fresh
                && matches!(
                    meter.reading,
                    Field::Known(_) | Field::Missing(Missing::NotApplicable)
                )
                && age(meter, now).is_some_and(|age| age <= max_age)
        })
}
