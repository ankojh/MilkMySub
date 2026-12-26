//! One place that reads every provider. The window and the scheduler get the
//! same data from it, and a slow provider never delays another one.
//!
//! Each provider has one source, because an adapter reads only the
//! installation in use. A source starts switched off.
mod identity;
mod view;

pub use view::{Held, Problem, Subscription, Subscriptions};

use identity::{resolve, same_subscription};
use mms_domain::{
    AccountId, AccountRef, AllowanceId, Field, PoolId, ProviderId, Snapshot, UtcInstant, Version,
    WorkspaceId,
    adapter::{Adapter, AdapterError, Inspection, MonotonicTimer, WallClock},
};
use mms_storage::{Store, Unavailable};
use std::{
    panic::{AssertUnwindSafe, catch_unwind, resume_unwind},
    sync::{Arc, Condvar, Mutex, MutexGuard},
    thread,
    time::Duration,
};
use uuid::Uuid;

/// The one open store, or why there is none.
pub type Ledger = Arc<Mutex<Result<Store, Unavailable>>>;

/// Between two readings while the app is active.
pub const INTERVAL: Duration = Duration::from_secs(5 * 60);
/// The longest wait after repeated failures.
const LONGEST: Duration = Duration::from_secs(60 * 60);
/// The longest wait that a provider can ask for.
const LONGEST_HOLD: Duration = Duration::from_secs(24 * 60 * 60);
/// How many background readings may run at the same time.
const AT_ONCE: usize = 2;
/// Between two pulses, a longer gap means that the computer slept.
const ASLEEP: Duration = Duration::from_secs(30);

pub trait Clock: WallClock + MonotonicTimer {}
impl<T: WallClock + MonotonicTimer> Clock for T {}

/// Why a scheduler must not go on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NotReady {
    Off,
    /// The provider said when to ask again, and that time has not come.
    TooEarly,
    Failed(Problem),
    /// The provider no longer shows this pool.
    OtherPool,
    /// Limits are missing, or the provider measured them too long ago.
    NoRecentLimits,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NotLinked {
    /// The allowance is not there, is identified already, or would get two
    /// accounts, or the pool is not one this provider has shown.
    NotPossible,
    NotSaved,
}

struct Source {
    provider: ProviderId,
    adapter: Arc<dyn Adapter>,
    on: bool,
    /// Without this only the provider's own program gets new limits.
    passive: bool,
    /// The newest attempt that still runs.
    running: Option<u64>,
    /// A start waits for the reading that runs, so it never queues.
    urgent: bool,
    /// Results of attempts below this are too old to use.
    floor: u64,
    /// The attempt that gave the data below.
    adopted: u64,
    /// As the adapter returned it.
    raw: Option<Snapshot>,
    /// With the user's links.
    shown: Option<Snapshot>,
    held: Vec<Held>,
    problem: Option<Problem>,
    failures: u32,
    /// The next periodic reading.
    due: Option<Duration>,
    /// The provider asked not to be called before.
    hold: Duration,
}

impl Source {
    fn forget(&mut self) {
        (self.raw, self.shown) = (None, None);
        self.held.clear();
    }

    /// Whether the provider said when to ask again.
    fn hold_after(&mut self, error: AdapterError, now: Duration) -> bool {
        let AdapterError::Throttled {
            retry_after: Some(after),
        } = error
        else {
            return false;
        };
        self.hold = now + after.min(LONGEST_HOLD);
        true
    }

    fn ended(&mut self, number: u64) {
        if self.running == Some(number) {
            self.running = None;
        }
    }
}

struct State {
    sources: Vec<Source>,
    attempts: u64,
    /// Background readings that work now.
    calls: usize,
    revision: u64,
    pulse: Option<(UtcInstant, Duration)>,
    woke: bool,
}

impl State {
    fn source(&mut self, provider: ProviderId) -> Option<&mut Source> {
        self.sources.iter_mut().find(|s| s.provider == provider)
    }

    fn attempt(&mut self) -> u64 {
        self.attempts += 1;
        self.attempts
    }
}

pub struct Refresher {
    state: Mutex<State>,
    changed: Condvar,
    /// Held from the check that a result is still wanted until it is saved,
    /// shown and published. Never taken while `state` is locked.
    saving: Mutex<()>,
    ledger: Ledger,
    clock: Arc<dyn Clock>,
    /// Must not switch a source on or off, or link.
    publish: Box<dyn Fn(Subscriptions) + Send + Sync>,
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// A reading that has started.
#[must_use]
pub struct Pending {
    refresher: Arc<Refresher>,
    provider: ProviderId,
    number: u64,
}

impl Pending {
    /// Returns when the provider has no reading left that runs.
    pub fn wait(self) {
        drop(self.refresher.idle(self.provider));
    }
}

impl Refresher {
    pub fn new(
        adapters: Vec<(ProviderId, Arc<dyn Adapter>)>,
        ledger: Ledger,
        clock: Arc<dyn Clock>,
        publish: impl Fn(Subscriptions) + Send + Sync + 'static,
    ) -> Arc<Self> {
        let sources = adapters.into_iter().map(|(provider, adapter)| Source {
            provider,
            adapter,
            on: false,
            passive: true,
            running: None,
            urgent: false,
            floor: 0,
            adopted: 0,
            raw: None,
            shown: None,
            held: Vec::new(),
            problem: None,
            failures: 0,
            due: None,
            hold: Duration::ZERO,
        });
        Arc::new(Self {
            state: Mutex::new(State {
                sources: sources.collect(),
                attempts: 0,
                calls: 0,
                revision: 0,
                pulse: None,
                woke: false,
            }),
            changed: Condvar::new(),
            saving: Mutex::new(()),
            ledger,
            clock,
            publish: Box::new(publish),
        })
    }

    /// What is known now. Never waits for a provider or the disk.
    pub fn subscriptions(&self) -> Subscriptions {
        self.view(&locked(&self.state))
    }

    fn view(&self, state: &State) -> Subscriptions {
        let now = self.clock.now();
        let on = state.sources.iter().filter(|source| source.on);
        Subscriptions {
            version: Version::V1,
            revision: state.revision,
            subscriptions: on
                .map(|source| Subscription {
                    provider: source.provider,
                    passive: source.passive,
                    snapshot: source
                        .shown
                        .clone()
                        .map(|shown| view::aged(shown, source.problem, source.passive, now)),
                    problem: source.problem,
                    held: source.held.clone(),
                })
                .collect(),
        }
    }

    /// Only with `saving` held, so that events keep their order.
    fn announce(&self, mut state: MutexGuard<'_, State>) {
        state.revision += 1;
        let view = self.view(&state);
        drop(state);
        self.changed.notify_all();
        (self.publish)(view);
    }

    pub fn is_on(&self, provider: ProviderId) -> bool {
        let mut state = locked(&self.state);
        state.source(provider).is_some_and(|source| source.on)
    }

    /// Switching on starts a reading. Switching off forgets what was read and
    /// ignores what still runs.
    pub fn switch(self: &Arc<Self>, provider: ProviderId, on: bool) -> Option<Pending> {
        let saving = locked(&self.saving);
        let mut state = locked(&self.state);
        let floor = state.attempt();
        let source = state.source(provider)?;
        // A check may still run for one that is not on yet.
        if source.on != on || (!on && source.running.is_some()) {
            source.on = on;
            source.forget();
            (source.floor, source.running) = (floor, None);
            (source.problem, source.due, source.failures) = (None, None, 0);
            self.announce(state);
        } else {
            drop(state);
        }
        drop(saving);
        on.then(|| self.refresh(provider))?
    }

    /// A reading on request. Joins the one that runs. None when the source is
    /// off, or the provider said to wait longer.
    pub fn refresh(self: &Arc<Self>, provider: ProviderId) -> Option<Pending> {
        let mut state = locked(&self.state);
        state.source(provider)?.failures = 0;
        self.begin(state, provider)
    }

    fn begin(
        self: &Arc<Self>,
        mut state: MutexGuard<'_, State>,
        provider: ProviderId,
    ) -> Option<Pending> {
        let next = state.attempts + 1;
        let now = self.clock.elapsed();
        let source = state.source(provider).filter(|source| source.on)?;
        let pending = |number| Pending {
            refresher: self.clone(),
            provider,
            number,
        };
        if let Some(number) = source.running {
            return Some(pending(number));
        }
        if now < source.hold {
            return None;
        }
        (source.running, source.urgent) = (Some(next), false);
        let (adapter, raw) = (source.adapter.clone(), source.raw.clone());
        state.attempt();
        drop(state);
        let this = self.clone();
        let work = move || {
            let read = || this.read(provider, next, &*adapter, raw);
            // A broken adapter must not leave its source busy for good.
            let result = this
                .call(provider, read)
                .unwrap_or(Err(AdapterError::Cancelled));
            this.settle(provider, next, result);
        };
        if thread::Builder::new().spawn(work).is_err() {
            self.settle(provider, next, Err(AdapterError::Cancelled));
        }
        Some(pending(next))
    }

    /// Runs `read` for a result that the user waits for, in place of a reading
    /// that still runs. A result switches the source on. When the provider
    /// said to wait longer, the error says until when.
    pub fn check<T>(
        &self,
        provider: ProviderId,
        read: impl FnOnce() -> (T, Result<Inspection, AdapterError>),
    ) -> Result<T, UtcInstant> {
        let number = {
            let mut state = locked(&self.state);
            let number = state.attempt();
            let now = self.clock.elapsed();
            // Every provider has a source.
            if let Some(source) = state.source(provider) {
                if now < source.hold {
                    return Err(self.clock.now().after(source.hold - now));
                }
                source.running = Some(number);
            }
            number
        };
        // Not counted in the limit, because the user waits for it.
        let (answer, result) = match catch_unwind(AssertUnwindSafe(read)) {
            Ok((answer, result)) => (Ok(answer), result),
            Err(panic) => (Err(panic), Err(AdapterError::Cancelled)),
        };
        self.settle(provider, number, result);
        Ok(answer.unwrap_or_else(|panic| resume_unwind(panic)))
    }

    /// Runs one reading when fewer than [`AT_ONCE`] others run, or at once when
    /// a start waits for it.
    fn call<T>(&self, provider: ProviderId, work: impl FnOnce() -> T) -> thread::Result<T> {
        let state = locked(&self.state);
        let full = |state: &mut State| {
            state.calls >= AT_ONCE && !state.source(provider).is_some_and(|s| s.urgent)
        };
        let waited = self.changed.wait_while(state, full);
        waited.unwrap_or_else(|e| e.into_inner()).calls += 1;
        let result = catch_unwind(AssertUnwindSafe(work));
        locked(&self.state).calls -= 1;
        self.changed.notify_all();
        result
    }

    /// The adapter compares the account itself, right before it returns.
    fn read(
        &self,
        provider: ProviderId,
        number: u64,
        adapter: &dyn Adapter,
        raw: Option<Snapshot>,
    ) -> Result<Inspection, AdapterError> {
        if let Some(raw) = raw
            && let Field::Known(account) = raw.account
            && adapter.capabilities().refresh
        {
            match adapter.refresh(raw.installation.id, account) {
                // Nothing of the old account may stay while the new one is read.
                Err(AdapterError::AccountChanged) => self.drop_data(provider, number),
                // Another installation may be in use now.
                Err(AdapterError::IncompatibleCli) => {
                    let found = adapter.discover()?.into_iter().next();
                    if found.is_none_or(|found| found.id == raw.installation.id) {
                        return Err(AdapterError::IncompatibleCli);
                    }
                }
                other => return other,
            }
        }
        let found = adapter.discover()?.into_iter().next();
        let installation = found.ok_or(AdapterError::IncompatibleCli)?;
        adapter.inspect(installation.id)
    }

    fn drop_data(&self, provider: ProviderId, number: u64) {
        let _saving = locked(&self.saving);
        let mut state = locked(&self.state);
        if let Some(source) = state.source(provider).filter(|s| number >= s.floor) {
            source.forget();
            source.problem = Some(Problem::Provider(AdapterError::AccountChanged));
            self.announce(state);
        }
    }

    /// Saves and shows one result, unless a newer one came first.
    fn settle(&self, provider: ProviderId, number: u64, result: Result<Inspection, AdapterError>) {
        // Asked first, because an adapter may look at files to answer.
        let adapter = locked(&self.state)
            .source(provider)
            .map(|source| source.adapter.clone());
        let Some(adapter) = adapter else { return };
        let passive = catch_unwind(AssertUnwindSafe(|| !adapter.capabilities().refresh));

        let _saving = locked(&self.saving);
        let mut state = locked(&self.state);
        let now = self.clock.elapsed();
        let Some(source) = state.source(provider) else {
            return;
        };
        let was_off = !source.on;
        if number < source.floor || (was_off && result.is_err()) {
            source.ended(number);
            if let (true, Err(error)) = (number >= source.floor, &result) {
                source.hold_after(*error, now);
            }
            drop(state);
            self.changed.notify_all();
            return;
        }
        let last = source.raw.clone();
        drop(state);

        // A signed-in account without its limits says nothing new about them.
        let result = match result {
            Ok(Inspection {
                snapshot,
                problem: Some(problem),
            }) if last.is_some_and(|last| {
                matches!(last.pools, Field::Known(_)) && same_subscription(&last, &snapshot)
            }) =>
            {
                Err(problem)
            }
            other => other,
        };
        let saved = result.map(|reading| {
            let saved = self.save(&reading.snapshot);
            (reading, saved)
        });

        let mut state = locked(&self.state);
        let Some(source) = state.source(provider) else {
            return;
        };
        // Only now, so that nobody who waits sees the older data.
        source.ended(number);
        source.floor = number + 1;
        source.on = true;
        source.passive = passive.unwrap_or(true);
        source.problem = match saved {
            Ok((reading, Some((shown, held)))) => {
                source.adopted = number;
                (source.raw, source.shown) = (Some(reading.snapshot), Some(shown));
                source.held = held;
                reading.problem.map(Problem::Provider)
            }
            Ok((reading, None)) => {
                let last = source.raw.as_ref();
                if last.is_some_and(|last| !same_subscription(last, &reading.snapshot)) {
                    source.forget();
                }
                Some(Problem::NotSaved)
            }
            Err(error) => {
                if error == AdapterError::AccountChanged {
                    source.forget();
                }
                Some(Problem::Provider(error))
            }
        };
        let mut wait = INTERVAL;
        if source.problem.is_some() {
            wait = INTERVAL * 2u32.pow(source.failures.min(8));
            source.failures = source.failures.saturating_add(1);
        } else {
            source.failures = 0;
        }
        source.due = (!source.passive).then_some(now + wait.min(LONGEST));
        if let Some(Problem::Provider(error)) = source.problem
            && source.hold_after(error, now)
        {
            source.due = source.due.map(|due| due.max(source.hold));
        }
        self.announce(state);
    }

    /// The snapshot with the user's links, once it is saved.
    fn save(&self, raw: &Snapshot) -> Option<(Snapshot, Vec<Held>)> {
        let mut ledger = locked(&self.ledger);
        let store = ledger.as_mut().ok()?;
        let links = store.links(raw.installation.id).ok()?;
        let (shown, _) = resolve(raw, &links, &[]);
        store.record(&shown).ok()?;
        let resolved = resolve(
            raw,
            &links,
            &store.known_pools(raw.installation.provider).ok()?,
        );
        // Expired samples are harmless. The next reading tries again.
        let _ = store.cleanup(self.clock.now());
        Some(resolved)
    }

    /// Starts what is due. Call it every few seconds, with whether the user
    /// can see the app. Nothing runs while they can't.
    pub fn tick(self: &Arc<Self>, active: bool) -> Vec<Pending> {
        let mut state = locked(&self.state);
        let (wall, now) = (self.clock.now(), self.clock.elapsed());
        if let Some((last_wall, last)) = state.pulse.replace((wall, now)) {
            // The timer stands still during sleep on some systems, so the two
            // clocks drift apart. On others the pulse just comes late. The
            // first case also covers a clock that was set.
            let gap = now.saturating_sub(last);
            let drift = (wall.value() - last_wall.value()).as_seconds_f64() - gap.as_secs_f64();
            state.woke |= gap > ASLEEP || drift.abs() > ASLEEP.as_secs_f64();
        }
        if !active {
            return Vec::new();
        }
        if std::mem::take(&mut state.woke) {
            drop(state);
            return self.resume();
        }
        let due = |source: &&Source| source.due.is_some_and(|due| due <= now);
        let due: Vec<_> = state
            .sources
            .iter()
            .filter(due)
            .map(|source| source.provider)
            .collect();
        drop(state);
        due.into_iter()
            .filter_map(|provider| self.begin(locked(&self.state), provider))
            .collect()
    }

    /// Reads every source again, for example after the computer slept.
    pub fn resume(self: &Arc<Self>) -> Vec<Pending> {
        let sources: Vec<_> = {
            let state = locked(&self.state);
            state.sources.iter().map(|source| source.provider).collect()
        };
        sources
            .into_iter()
            .filter_map(|provider| self.refresh(provider))
            .collect()
    }

    fn idle(&self, provider: ProviderId) -> MutexGuard<'_, State> {
        let busy = |state: &mut State| state.source(provider).is_some_and(|s| s.running.is_some());
        let waited = self.changed.wait_while(locked(&self.state), busy);
        waited.unwrap_or_else(|e| e.into_inner())
    }

    /// For the scheduler, right before it decides. Always asks the provider
    /// again and accepts nothing older than `max_age`. This proves that the
    /// limits are recent, not that they allow a start. The snapshot shows
    /// `pool` with the sign-in and billing that were read together with it.
    pub fn preflight(
        self: &Arc<Self>,
        provider: ProviderId,
        pool: PoolId,
        max_age: Duration,
    ) -> Result<Snapshot, NotReady> {
        let mut state = locked(&self.state);
        if state.source(provider).is_none_or(|source| !source.on) {
            return Err(NotReady::Off);
        }
        let pending = self.begin(state, provider).ok_or(NotReady::TooEarly)?;
        // It may wait for its turn, also when it was running before.
        if let Some(source) = locked(&self.state).source(provider) {
            source.urgent = source.running == Some(pending.number);
        }
        self.changed.notify_all();
        let mut state = self.idle(provider);
        let source = state.source(provider).filter(|source| source.on);
        let source = source.ok_or(NotReady::Off)?;
        if let Some(problem) = source.problem {
            return Err(NotReady::Failed(problem));
        }
        if source.adopted < pending.number {
            return Err(NotReady::Failed(Problem::Provider(AdapterError::Cancelled)));
        }
        let shown = source.shown.clone().ok_or(NotReady::OtherPool)?;
        let now = self.clock.now();
        let shown = view::aged(shown, None, source.passive, now);
        let Field::Known(pools) = &shown.pools else {
            return Err(NotReady::OtherPool);
        };
        let index = (0..pools.len()).find(|i| shown.confirmed_pool(*i) == Some(pool));
        let found = &pools[index.ok_or(NotReady::OtherPool)?];
        if !view::recent(found, now, max_age) {
            return Err(NotReady::NoRecentLimits);
        }
        Ok(shown)
    }

    /// The user says what an unresolved allowance is: a new subscription, or
    /// one that this provider has shown before. Any schedule of that pool is
    /// removed, so the user has to agree to it again.
    pub fn link(
        &self,
        provider: ProviderId,
        allowance: AllowanceId,
        to: Option<PoolId>,
    ) -> Result<PoolId, NotLinked> {
        let adapter = locked(&self.state)
            .source(provider)
            .map(|source| source.adapter.clone());
        if !adapter.is_some_and(|adapter| adapter.capabilities().link) {
            return Err(NotLinked::NotPossible);
        }
        let _saving = locked(&self.saving);
        let raw = locked(&self.state)
            .source(provider)
            .and_then(|source| source.raw.clone())
            .ok_or(NotLinked::NotPossible)?;
        let mut ledger = locked(&self.ledger);
        let store = ledger.as_mut().map_err(|_| NotLinked::NotSaved)?;
        let known = store.known_pools(provider);
        let known = known.map_err(|_| NotLinked::NotSaved)?;
        let links = store.links(raw.installation.id);
        let mut links = links.map_err(|_| NotLinked::NotSaved)?;
        links.retain(|(linked, _)| *linked != allowance);
        let to = match to {
            Some(pool) if known.contains(&pool) => pool,
            Some(_) => return Err(NotLinked::NotPossible),
            None => PoolId {
                account: match resolve(&raw, &links, &[]).0.account {
                    Field::Known(account) => account,
                    Field::Missing(_) => AccountRef {
                        billing_account: AccountId(Uuid::new_v4()),
                        workspace: WorkspaceId(Uuid::new_v4()),
                    },
                },
                allowance: AllowanceId(Uuid::new_v4()),
            },
        };
        links.push((allowance, to));
        let (linked, _) = resolve(&raw, &links, &[]);
        let Field::Known(pools) = &raw.pools else {
            return Err(NotLinked::NotPossible);
        };
        let index = pools.iter().position(|pool| pool.allowance == allowance);
        if index.and_then(|index| linked.confirmed_pool(index)) != Some(to) {
            return Err(NotLinked::NotPossible);
        }
        let saved = store.link(allowance, to, &linked);
        saved.map_err(|_| NotLinked::NotSaved)?;
        drop(ledger);
        self.relinked(provider, &raw);
        Ok(to)
    }

    /// The allowance has no identity again, and nothing can use it.
    pub fn unlink(&self, provider: ProviderId, allowance: AllowanceId) -> Result<(), NotLinked> {
        let _saving = locked(&self.saving);
        let raw = locked(&self.state)
            .source(provider)
            .and_then(|source| source.raw.clone())
            .ok_or(NotLinked::NotPossible)?;
        {
            let mut ledger = locked(&self.ledger);
            let store = ledger.as_mut().map_err(|_| NotLinked::NotSaved)?;
            let removed = store.unlink(raw.installation.id, allowance);
            removed.map_err(|_| NotLinked::NotSaved)?;
        }
        self.relinked(provider, &raw);
        Ok(())
    }

    /// Only with `saving` held.
    fn relinked(&self, provider: ProviderId, raw: &Snapshot) {
        let resolved = self.save(raw);
        let mut state = locked(&self.state);
        if let Some(source) = state.source(provider) {
            match resolved {
                Some((shown, held)) => (source.shown, source.held) = (Some(shown), held),
                // The link is not known for sure any more.
                None => {
                    source.forget();
                    source.problem = Some(Problem::NotSaved);
                }
            }
            self.announce(state);
        }
    }
}
