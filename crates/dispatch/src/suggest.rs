//! What else the user can use while a limit is used up. It looks only at what
//! the app has already read, so it calls no provider and permits no request.
use crate::{form::RESERVE, schedules::Schedules};
use mms_domain::{Field, Freshness, Meter, Pool, PoolId, ProviderId, Snapshot, UtcInstant};
use mms_refresh::{Held, Subscription as Source};
use mms_scheduler::decide::{Look, Reserve, capacity, limits, used_up};
use serde::Serialize;
use std::time::Duration;

/// It names no account, and holds nothing that the user wrote.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Suggestions {
    /// Providers with a limit that is used up. Without one nobody waits.
    pub waiting: Vec<Waiting>,
    /// The one that resets first comes first. The order says nothing about how
    /// much work an allowance is good for.
    pub available: Vec<Available>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Waiting {
    pub provider: ProviderId,
    /// When every limit in the way has reset, if the provider reported that.
    pub reset: Option<UtcInstant>,
    /// Must not be shown from here on without a new answer.
    pub until: UtcInstant,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Available {
    pub provider: ProviderId,
    /// The share of every limit, in percent, that the user wants to keep.
    pub reserve: u8,
    pub read_at: UtcInstant,
    pub reset: Option<UtcInstant>,
    /// Must not be shown from here on without a new answer.
    pub until: UtcInstant,
}

fn pools(snapshot: &Snapshot) -> &[Pool] {
    match &snapshot.pools {
        Field::Known(pools) => pools,
        Field::Missing(_) => &[],
    }
}

/// A limit that is used up, and how long a reading of it counts.
type UsedUp<'a> = (&'a Meter, Duration);

/// Every used up limit in the way of one allowance, from all providers that use
/// the same account or could be using the same allowance. An old reading counts
/// until its reset.
pub(crate) fn in_the_way<'a>(
    sources: &'a [Source],
    source: &'a Source,
    pool: &Pool,
    id: Option<PoolId>,
    now: UtcInstant,
) -> Vec<UsedUp<'a>> {
    let mut found = vec![];
    for other in sources {
        let Some(snapshot) = &other.snapshot else {
            continue;
        };
        let mut add = |allowance| {
            let limits = limits(pools(snapshot), allowance);
            found.extend(limits.map(|(_, meter)| (meter, other.max_age())));
        };
        if std::ptr::eq(other, source) {
            add(pool.allowance);
        } else if let Some(id) = id {
            if snapshot.account == Field::Known(id.account) {
                add(id.allowance);
            }
            let same = |held: &&Held| held.possible_duplicates.contains(&id);
            for held in other.held.iter().filter(same) {
                add(held.allowance);
            }
        }
    }
    found.retain(|(meter, _)| {
        let over = matches!(meter.reset_at, Field::Known(at) if at.value() <= now.value());
        used_up(meter) && !over
    });
    found
}

fn waiting(provider: ProviderId, limits: &[UsedUp<'_>]) -> Option<Waiting> {
    // A wait that no recent reading shows may be over.
    let ends = limits.iter().filter_map(|(meter, max_age)| {
        let Field::Known(at) = &meter.observed_at else {
            return None;
        };
        (meter.freshness == Freshness::Fresh).then(|| at.after(*max_age))
    });
    let until = ends.min_by_key(|at| at.value())?;
    // All of them have to reset, and all of these times have to be current.
    let resets = limits.iter().map(|(meter, _)| match &meter.reset_at {
        Field::Known(at) if meter.freshness == Freshness::Fresh => Some(*at),
        _ => None,
    });
    let resets: Option<Vec<_>> = resets.collect();
    let reset = resets.and_then(|all| all.into_iter().max_by_key(|at| at.value()));
    let until = match reset {
        Some(reset) if reset.value() < until.value() => reset,
        _ => until,
    };
    Some(Waiting {
        provider,
        reset,
        until,
    })
}

/// Sorts by reset, unknown ones last.
fn first(reset: Option<UtcInstant>) -> (bool, Option<time::OffsetDateTime>) {
    (reset.is_none(), reset.map(UtcInstant::value))
}

/// `reserve` is what the user chose for a pool.
fn suggest(sources: &[Source], reserve: impl Fn(PoolId) -> u8, now: UtcInstant) -> Suggestions {
    let mut all = Suggestions::default();
    for source in sources {
        let Some(snapshot) = &source.snapshot else {
            continue;
        };
        let mut waits = vec![];
        let mut open = vec![];
        for (index, pool) in pools(snapshot).iter().enumerate() {
            let id = snapshot.confirmed_pool(index);
            let blocked = in_the_way(sources, source, pool, id, now);
            waits.extend(waiting(source.provider, &blocked));
            let Some(id) = id.filter(|_| blocked.is_empty()) else {
                continue;
            };
            let percent = reserve(id);
            let look = Reserve::new(percent).map(|reserve| Look {
                now,
                provider: source.provider,
                pool: id,
                max_age: source.max_age(),
                reserve,
            });
            let found = look.and_then(|look| capacity(&look, snapshot).ok());
            open.extend(found.map(|found| Available {
                provider: source.provider,
                reserve: percent,
                read_at: found.read_at,
                reset: found.reset,
                until: found.until,
            }));
        }
        // A provider with a limit that is used up is no way around the wait.
        if waits.is_empty() {
            all.available
                .extend(open.into_iter().min_by_key(|open| first(open.reset)));
        }
        all.waiting
            .extend(waits.into_iter().min_by_key(|wait| first(wait.reset)));
    }
    // Without a wait there is nothing to suggest.
    if all.waiting.is_empty() {
        return Suggestions::default();
    }
    all.available.sort_by_key(|open| first(open.reset));
    all
}

impl Schedules {
    /// For Overview. Starts no reading.
    pub fn suggestions(&self) -> Suggestions {
        let sources = self.sources.refresher.subscriptions().subscriptions;
        let now = self.sources.clock.now();
        let Ok(saved) = self.store(|store| store.plans()) else {
            // The user's reserves are not known, so nothing leaves them alone.
            return Suggestions {
                available: vec![],
                ..suggest(&sources, |_| RESERVE, now)
            };
        };
        let reserve = |pool| {
            let saved = saved.iter().find(|saved| saved.pool == pool);
            let plan = saved.and_then(|saved| saved.plan.as_ref());
            plan.map_or(RESERVE, |plan| plan.reserve)
        };
        suggest(&sources, reserve, now)
    }
}
