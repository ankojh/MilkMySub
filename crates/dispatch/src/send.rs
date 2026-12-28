//! One start, from the first check to its saved result.
use crate::{Change, Claim, Dispatcher, Job, Phase, activity, locked, with_store};
use mms_domain::{
    Field, Meter, Permission, PoolId, ProviderId, Snapshot, StartEvidence, UtcInstant,
    adapter::{Adapter, AdapterError, Outcome, Receipt, Request},
};
use mms_refresh::{Clock, Ledger, NotReady, Problem};
use mms_scheduler::{
    Input as Day, Start,
    decide::{self, Allowed, Blocked, Decision, Input, MAX_AGE, Pause, decide},
    plan,
};
use mms_storage::{AttemptId, Block, Error, Reason, State};
use std::{
    num::NonZeroU32,
    panic::{AssertUnwindSafe, catch_unwind},
    sync::Mutex,
    time::Duration,
};

/// The first pause between two tries. Each one is twice as long as the last.
const PAUSE: Duration = Duration::from_secs(5);
const LONGEST_PAUSE: Duration = Duration::from_secs(60);
/// How long the provider's CLI may take to answer.
const TIMEOUT_MS: NonZeroU32 = NonZeroU32::new(2 * 60 * 1000).unwrap();
pub(crate) const MAX_OUTPUT: NonZeroU32 = NonZeroU32::new(1024 * 1024).unwrap();
/// While a CLI runs it asks many times a second whether to stop. The store and
/// the plans are read only this often.
pub(crate) const LOOK: Duration = Duration::from_millis(250);
/// The pause before a start looks again whether a queued task has stopped.
const STEP_ASIDE: Duration = Duration::from_millis(50);

pub(crate) fn meters(snapshot: &Snapshot, pool: PoolId) -> Option<&Field<Vec<Meter>>> {
    let Field::Known(pools) = &snapshot.pools else {
        return None;
    };
    let index = (0..pools.len()).find(|index| snapshot.confirmed_pool(*index) == Some(pool))?;
    Some(&pools[index].meters)
}

impl Dispatcher {
    /// Says how the entry goes on. No lock is held while a provider works.
    pub(crate) fn run(&self, job: &Job, claim: Option<Claim>) -> Phase {
        let pool = job.setup.pool;
        let Some(adapter) = self.adapter(job.setup.provider) else {
            return Phase::Over;
        };
        let claim = match claim {
            Some(claim) => claim,
            // The clock was set back before the first check.
            None if !job.passed(self.now()) => return Phase::Waiting,
            None => {
                // A start goes first. The task sees it, stops, and the next look
                // tries again. A late start ends like any other.
                let busy = self.store(|store| store.job_is_open(pool));
                let in_time = self.now().value() < job.planned().deadline.value();
                if in_time && busy.is_ok_and(|busy| busy) {
                    std::thread::sleep(STEP_ASIDE);
                    return Phase::Waiting;
                }
                match self.claim(job, adapter) {
                    Ok(claim) => claim,
                    Err(next) => return next,
                }
            }
        };
        let id = claim.id;
        let over = |reason| {
            self.close(pool, id, reason);
            Phase::Over
        };
        let withdrawn = || {
            self.publish(pool, Some(id), Change::Withdrawn);
            over(Reason::Ineligible)
        };

        if !self.in_force(job) {
            return over(self.gone(job, id));
        }
        let provider = job.setup.provider;
        let read = self.host.refresher.preflight(provider, pool, MAX_AGE);
        let reading = match read {
            Ok(snapshot) => Ok(snapshot),
            Err(NotReady::Off) => return withdrawn(),
            Err(NotReady::Failed(Problem::Provider(error))) => Err(error),
            Err(NotReady::Failed(Problem::NotSaved)) => Err(AdapterError::Offline),
            Err(NotReady::TooEarly) => Err(AdapterError::Throttled { retry_after: None }),
            // The decision names what is wrong with it.
            Err(NotReady::OtherPool | NotReady::NoRecentLimits) => {
                self.known(provider).ok_or(AdapterError::AccountChanged)
            }
        };
        let reading = reading.as_ref().map_err(|error| *error);
        match (self.decide(job, Some(id), reading, adapter), reading) {
            (Decision::Allow(_), Ok(snapshot)) => {
                if !self.in_force(job) {
                    return over(self.gone(job, id));
                }
                if !helps(job, snapshot, self.now()) {
                    self.publish(pool, Some(id), Change::NoBenefit);
                    return over(Reason::Expired);
                }
                self.send(job, id, snapshot, adapter);
                Phase::Over
            }
            (Decision::Recheck { at, until, .. }, _) => {
                let now = self.now();
                let pause = PAUSE * 2u32.pow(claim.tries.min(8));
                let ahead = Duration::try_from(at.value() - now.value()).unwrap_or_default();
                let wait = pause.min(LONGEST_PAUSE).max(ahead);
                let at = now.after(wait);
                if at.value() >= until.value() {
                    return over(Reason::Expired);
                }
                self.publish(pool, Some(id), Change::Retry { at });
                Phase::Again(Claim {
                    id,
                    tries: claim.tries + 1,
                    at: self.host.clock.elapsed() + wait,
                })
            }
            (Decision::Skip(blocked), _) => {
                let reason = why(&blocked);
                self.blocked(job, Some(id), blocked);
                over(reason)
            }
            // `decide` allows nothing without a reading.
            (Decision::Allow(_), Err(_)) => over(Reason::Ineligible),
        }
    }

    /// Checks everything that needs no new reading, and only then reserves the
    /// slot. Without permission it ends here, and no provider is called. An error
    /// says how the entry goes on.
    fn claim(&self, job: &Job, adapter: &dyn Adapter) -> Result<Claim, Phase> {
        let pool = job.setup.pool;
        if !self.host.refresher.is_on(job.setup.provider) {
            self.publish(pool, None, Change::Withdrawn);
            return Err(Phase::Over);
        }
        // The last reading is too old to end a start, so it does not count.
        let unread = Err(AdapterError::Offline);
        if let Decision::Skip(blocked) = self.decide(job, None, unread, adapter) {
            // It still tells what else is missing.
            let known = self.known(job.setup.provider);
            let all = known.map(|known| self.decide(job, None, Ok(&known), adapter));
            let blocked = match all {
                Some(Decision::Skip(mut all)) => {
                    // It would have been read again.
                    all.reasons.retain(|r| *r != decide::Reason::StaleReading);
                    all
                }
                _ => blocked,
            };
            self.blocked(job, None, blocked);
            return Err(Phase::Over);
        }
        let now = self.now();
        match self.store(|store| store.claim(job.slot(), now)) {
            Ok(Some(id)) => {
                let (state, reason) = (State::Claimed, Reason::Reserved);
                self.publish(pool, Some(id), Change::Saved { state, reason });
                Ok(Claim {
                    id,
                    tries: 0,
                    at: Duration::ZERO,
                })
            }
            Ok(None) => {
                let blocked = Blocked {
                    permission: None,
                    reasons: vec![decide::Reason::AlreadyTried],
                };
                self.publish(pool, None, Change::Blocked(blocked));
                Err(Phase::Over)
            }
            // A task took the pool just now.
            Err(Error::Blocked) => Err(Phase::Waiting),
            Err(_) => {
                self.publish(pool, None, Change::StorageError);
                Err(Phase::Over)
            }
        }
    }

    /// Keeps the reason for Activity and for a reminder. No decision reads it.
    fn blocked(&self, job: &Job, id: Option<AttemptId>, blocked: Blocked) {
        // An earlier start of this workday says more.
        if !blocked.reasons.contains(&decide::Reason::AlreadyTried)
            && let Some(reason) = activity::code(&blocked)
        {
            let block = Block {
                pool: job.setup.pool,
                work_date: job.work_date,
                provider: job.setup.provider,
                zone: job.setup.schedule.zone.clone(),
                planned: job.start,
                at: self.now(),
                reason,
            };
            // Without it, only the explanation is missing.
            let _ = self.store(|store| store.block(&block));
        }
        self.publish(job.setup.pool, id, Change::Blocked(blocked));
    }

    /// The only place that sends. Whatever happens, never twice.
    fn send(&self, job: &Job, id: AttemptId, snapshot: &Snapshot, adapter: &dyn Adapter) {
        let pool = job.setup.pool;
        let at = self.now();
        let message = self.store(|store| {
            let same = store.schedule(pool)?.as_ref() == Some(&job.setup.schedule);
            let message = store.message(pool)?.filter(|text| !text.trim().is_empty());
            let (true, Some(message)) = (same, message) else {
                return Err(Error::Blocked);
            };
            // Refuses when paused, or when the schedule has a newer revision.
            // The message changes only with the revision.
            store.transition(id, State::Dispatching, at, Reason::Approved)?;
            Ok(message)
        });
        let message = match message {
            Ok(message) => message,
            Err(error) => {
                let change = match error {
                    Error::Blocked => Change::Withdrawn,
                    _ => Change::StorageError,
                };
                self.publish(pool, Some(id), change);
                self.close(pool, id, Reason::NotSent);
                return;
            }
        };
        let (state, reason) = (State::Dispatching, Reason::Approved);
        self.publish(pool, Some(id), Change::Saved { state, reason });

        // Again, because saving took time and the clock may have been set.
        let result = match self.decide(job, Some(id), Ok(snapshot), adapter) {
            Decision::Allow(allowed) if self.in_force(job) => {
                self.execute(job, snapshot, &message, allowed, adapter)
            }
            _ => Err(AdapterError::Cancelled),
        };
        let (state, reason) = match result {
            Ok(Receipt::Accepted { .. }) => (State::Accepted, Reason::ProviderAccepted),
            Ok(Receipt::Rejected) => (State::Failed, Reason::ProviderRejected),
            Ok(Receipt::Uncertain) => (State::Uncertain, Reason::UnknownDelivery),
            // The adapter guarantees that nothing went out.
            Err(_) => (State::Failed, Reason::NotSent),
        };
        let saved = self.save(pool, id, state, reason);
        if let (true, Ok(Receipt::Accepted { reset_at: Some(at) })) = (saved, result) {
            // A later reading can still confirm it.
            let _ = self.store(|store| store.confirm(id, at));
        }
        if result.is_ok() && !self.stopped() {
            // An ordinary reading, to see the new period.
            drop(self.host.refresher.refresh(job.setup.provider));
        }
    }

    fn execute(
        &self,
        job: &Job,
        snapshot: &Snapshot,
        message: &str,
        allowed: Allowed,
        adapter: &dyn Adapter,
    ) -> Outcome<Receipt> {
        let looked = Mutex::new(self.host.clock.elapsed());
        let cancelled = || {
            if self.halted(job) {
                return true;
            }
            let now = self.host.clock.elapsed();
            let mut looked = locked(&looked);
            if now.saturating_sub(*looked) < LOOK {
                return false;
            }
            *looked = now;
            drop(looked);
            !self.in_force(job) || self.saved(job) == Some(false)
        };
        let request = Request {
            installation: snapshot.installation.id,
            pool: job.setup.pool,
            message,
            until: allowed.until(),
            timeout_ms: TIMEOUT_MS,
            max_output_bytes: MAX_OUTPUT,
            cancelled: &cancelled,
        };
        // A panic says nothing about what went out before it.
        catch_unwind(AssertUnwindSafe(|| adapter.execute(request)))
            .unwrap_or(Ok(Receipt::Uncertain))
    }

    fn adapter(&self, provider: ProviderId) -> Option<&dyn Adapter> {
        let found = self.host.adapters.iter().find(|(p, _)| *p == provider);
        found.map(|(_, adapter)| &**adapter)
    }

    fn known(&self, provider: ProviderId) -> Option<Snapshot> {
        let known = self.host.refresher.subscriptions().subscriptions;
        known.into_iter().find(|s| s.provider == provider)?.snapshot
    }

    /// Whether the app stops, is paused, or the provider was disconnected.
    fn halted(&self, job: &Job) -> bool {
        self.stopped()
            || (self.host.paused)() != Some(false)
            || !self.host.refresher.is_on(job.setup.provider)
    }

    /// Whether the plan is still the user's, apart from what the store says.
    fn in_force(&self, job: &Job) -> bool {
        !self.halted(job)
            && (self.host.zone)().as_ref() == Some(&job.zone)
            && (self.host.plans)(self.now(), &job.zone).contains(&job.setup)
    }

    /// Whether the store still has this schedule switched on.
    fn saved(&self, job: &Job) -> Option<bool> {
        let saved = self.store(|store| {
            Ok(store.preferences()?.scheduling
                && store.schedule(job.setup.pool)?.as_ref() == Some(&job.setup.schedule))
        });
        saved.ok()
    }

    /// Reports why a plan is not in force any more.
    fn gone(&self, job: &Job, id: AttemptId) -> Reason {
        self.publish(job.setup.pool, Some(id), Change::Withdrawn);
        if (self.host.paused)() == Some(false) {
            Reason::Ineligible
        } else {
            Reason::Paused
        }
    }

    fn decide(
        &self,
        job: &Job,
        own: Option<AttemptId>,
        reading: Outcome<&Snapshot>,
        adapter: &dyn Adapter,
    ) -> Decision {
        let judge = Judge {
            ledger: &self.host.ledger,
            clock: &*self.host.clock,
            paused: &*self.host.paused,
            permission: self.host.permission,
            evidence: self.host.evidence,
            agreed: None,
        };
        judge.decide(job, own, reading, adapter)
    }
}

/// Whether this CLI version and its adapter can do what a request needs.
pub(crate) fn evidence(
    check: fn(ProviderId, Option<&str>) -> StartEvidence,
    provider: ProviderId,
    snapshot: &Snapshot,
    adapter: &dyn Adapter,
) -> StartEvidence {
    let version = match &snapshot.installation.cli_version {
        Field::Known(version) => Some(version.as_str()),
        Field::Missing(_) => None,
    };
    match check(provider, version) {
        StartEvidence::Verified | StartEvidence::Scheduled if !adapter.capabilities().execute => {
            StartEvidence::Incomplete
        }
        other => other,
    }
}

/// Collects what [`decide`] needs, for a real start and for the dry run.
pub(crate) struct Judge<'a> {
    pub ledger: &'a Ledger,
    pub clock: &'a dyn Clock,
    pub paused: &'a dyn Fn() -> Option<bool>,
    pub permission: fn(ProviderId) -> Permission,
    pub evidence: fn(ProviderId, Option<&str>) -> StartEvidence,
    /// Only the dry run assumes that the user agreed to a revision.
    pub agreed: Option<u32>,
}

impl Judge<'_> {
    pub fn decide(
        &self,
        job: &Job,
        own: Option<AttemptId>,
        reading: Outcome<&Snapshot>,
        adapter: &dyn Adapter,
    ) -> Decision {
        let provider = job.setup.provider;
        let evidence = match reading {
            Ok(snapshot) => evidence(self.evidence, provider, snapshot, adapter),
            // Nothing is allowed without a reading, so its version can wait.
            Err(_) if !adapter.capabilities().execute => StartEvidence::Incomplete,
            Err(_) => StartEvidence::Verified,
        };
        let stored = with_store(self.ledger, |store| {
            let schedule = store.schedule(job.setup.pool)?;
            let message = store.message(job.setup.pool)?;
            let message = message.is_some_and(|text| !text.trim().is_empty());
            Ok((
                !store.preferences()?.scheduling,
                store.taken(job.slot(), own)?,
                schedule.filter(|_| message),
            ))
        });
        let (paused, taken, schedule) = match stored {
            Ok((paused, taken, schedule)) => (Some(paused), Some(taken), schedule),
            Err(_) => (None, None, None),
        };
        decide(&Input {
            now: self.clock.now(),
            planned: job.planned(),
            permission: (self.permission)(provider),
            evidence,
            consent: self.agreed.or(schedule.map(|schedule| schedule.revision)),
            pause: Pause::combined((self.paused)(), paused),
            taken,
            reading,
            max_age: MAX_AGE,
            reserve: job.setup.reserve,
        })
    }
}

/// How the ledger names a start that was blocked after its claim.
fn why(blocked: &Blocked) -> Reason {
    if blocked.reasons.contains(&decide::Reason::Paused) {
        Reason::Paused
    } else if blocked.reasons.contains(&decide::Reason::DeadlineMissed) {
        Reason::Expired
    } else {
        Reason::Ineligible
    }
}

/// Whether a request at this moment still reduces the waiting.
fn helps(job: &Job, snapshot: &Snapshot, now: UtcInstant) -> bool {
    let Some(meters) = meters(snapshot, job.setup.pool) else {
        return false;
    };
    let day = Day {
        schedule: &job.setup.schedule,
        breaks: &job.setup.breaks,
        start: Start::Now,
        active_minutes: job.setup.active_minutes,
        meters,
        now,
    };
    plan(&day, job.work_date).is_ok_and(|plan| crate::helps(&plan))
}
