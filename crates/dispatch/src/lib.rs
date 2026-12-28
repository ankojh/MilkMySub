//! Runs each planned start at most once.
//!
//! One loop looks at the clock, plans, and hands every start that is due to a
//! worker of its own, so that a slow provider never delays another pool. What
//! prevents a second request is the ledger, not this loop: a claim is saved
//! before the provider is read, and "dispatching" before the request goes out.
//!
//! Nothing here waits with the store locked, and no provider is called for a
//! start whose permission is not given.
mod activity;
mod form;
mod input;
mod learning;
mod preview;
mod queue;
mod remind;
mod report;
mod run;
mod schedules;
mod send;
mod suggest;

pub use activity::{Row, Rows};
pub use form::{Form, Pause, Problem};
pub use learning::{Learning, Recommendation};
pub use preview::{Check, Day, Estimate, Free, Moment, Preview, Stretch, Timeline};
pub use queue::{Account, LimitsForm, Package, Queue, QueueView, Queued, Signals, TaskForm};
pub use remind::{Access, Choices, Chosen, Notice, Notifier, Reminder, Reminders};
pub use run::Runner;
pub use schedules::{Current, Refused, Schedules, Sources, Subscription, Unplanned, Use, View};
pub use suggest::{Available, Suggestions, Waiting};

use mms_domain::{
    Field, Meter, Permission, PoolId, ProviderId, Schedule, StartEvidence, UtcInstant,
    adapter::Adapter,
};
use mms_refresh::{Clock, Ledger, Refresher};
use mms_scheduler::{
    ActiveMinutes, Break, Input, Plan, Reason as Unplannable, Start,
    decide::{Blocked, Planned, Reserve},
    local, plan,
};
use mms_storage::{Action, AttemptId, Reason, Slot, State, Store};
use serde::Serialize;
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{
        Arc, Condvar, Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Duration,
};
use time::Date;

/// How late a start may be. A starting default.
pub const GRACE: Duration = Duration::from_secs(10 * 60);
/// The longest time between two looks at the clock. Timers stand still while
/// the computer sleeps, and not every system reports a wake or a clock change.
const CHECK: Duration = Duration::from_secs(30);

/// One schedule that the user has completed and confirmed.
#[derive(Clone, Debug, PartialEq)]
pub struct Setup {
    pub provider: ProviderId,
    pub pool: PoolId,
    /// As it is saved. A different one in the store stops the start.
    pub schedule: Schedule,
    pub breaks: Vec<Break>,
    /// Workdays on which the user does not work.
    pub days_off: Vec<Date>,
    /// [`Start::Now`] is never planned.
    pub start: Start,
    pub active_minutes: Option<ActiveMinutes>,
    pub reserve: Reserve,
}

impl Setup {
    /// Plans one workday. The loop and the preview both use it.
    fn plan(
        &self,
        meters: &Field<Vec<Meter>>,
        now: UtcInstant,
        work_date: Date,
    ) -> Result<Plan, Unplannable> {
        plan(&self.input(meters, now), work_date)
    }

    fn input<'a>(&'a self, meters: &'a Field<Vec<Meter>>, now: UtcInstant) -> Input<'a> {
        Input {
            schedule: &self.schedule,
            breaks: &self.breaks,
            start: self.start,
            active_minutes: self.active_minutes,
            meters,
            // A start that has just passed is still found after a launch.
            now: now.before(GRACE),
        }
    }

    fn job(&self, zone: &str, plan: &Plan) -> Option<Job> {
        Some(Job {
            setup: self.clone(),
            zone: zone.to_owned(),
            work_date: plan.work_date,
            work_start: plan.work_start,
            start: plan.suggestion?.at,
        })
    }
}

/// Whether the planned request reduces the waiting. Without the user's
/// estimate, its period at least has to end during work.
fn helps(plan: &Plan) -> bool {
    match (&plan.comparison, plan.suggestion) {
        (_, None) => false,
        (Some(days), Some(_)) => days.planned.wait < days.baseline.wait,
        (None, Some(start)) => start.first_reset.at().value() < plan.work_end.value(),
    }
}

/// Holds only codes, times and local IDs, so it may be shown and kept.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Event {
    pub at: UtcInstant,
    pub pool: Option<PoolId>,
    pub attempt: Option<AttemptId>,
    pub change: Change,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Change {
    /// The next start of a workday, or that there is none any more.
    Planned { start: Option<UtcInstant> },
    /// Nothing was sent, for these reasons.
    Blocked(Blocked),
    /// The schedule, the time zone or the connection changed, or the app
    /// closes. Nothing was sent for the old plan.
    Withdrawn,
    /// This late, an early request would not reduce the waiting any more.
    NoBenefit,
    /// The provider could not be read. The next try is at `at`.
    Retry { at: UtcInstant },
    /// The ledger has this new state.
    Saved { state: State, reason: Reason },
    /// The ledger could not be read or written. A start without a saved
    /// "dispatching" is never sent, and one without a saved result counts as
    /// sent.
    StorageError,
}

type Plans = dyn Fn(UtcInstant, &str) -> Vec<Setup> + Send + Sync;

/// What the loop works with. No callback runs while a lock is held here.
pub struct Host {
    pub refresher: Arc<Refresher>,
    pub adapters: Vec<(ProviderId, Arc<dyn Adapter>)>,
    pub ledger: Ledger,
    pub clock: Arc<dyn Clock>,
    /// The confirmed schedules, for the time and the computer's time zone.
    /// Asked often, so it must be quick.
    pub plans: Box<Plans>,
    /// Whether scheduling is paused in the running app. `None` when unknown,
    /// which counts as paused.
    pub paused: Box<dyn Fn() -> Option<bool> + Send + Sync>,
    /// The computer's time zone. Nothing starts without one.
    pub zone: Box<dyn Fn() -> Option<String> + Send + Sync>,
    /// `Permission::scheduled` in the live CLI and desktop host.
    pub permission: fn(ProviderId) -> Permission,
    pub evidence: fn(ProviderId, Option<&str>) -> StartEvidence,
    pub publish: Box<dyn Fn(Event) + Send + Sync>,
}

/// One planned start.
#[derive(Clone, Debug, PartialEq)]
struct Job {
    setup: Setup,
    /// Of the computer, when this was planned.
    zone: String,
    work_date: Date,
    work_start: UtcInstant,
    start: UtcInstant,
}

impl Job {
    /// Whether both are for one workday of the same plan. The start is not
    /// compared.
    fn same(&self, other: &Self) -> bool {
        self.work_date == other.work_date && self.zone == other.zone && self.setup == other.setup
    }

    fn passed(&self, now: UtcInstant) -> bool {
        self.start.value() <= now.value()
    }

    fn planned(&self) -> Planned {
        let late = self.start.after(GRACE);
        Planned {
            provider: self.setup.provider,
            pool: self.setup.pool,
            revision: self.setup.schedule.revision,
            start: self.start,
            deadline: if late.value() < self.work_start.value() {
                late
            } else {
                self.work_start
            },
        }
    }

    fn slot(&self) -> Slot {
        Slot {
            pool: self.setup.pool,
            kind: Action::Start,
            start: self.start,
            until: self.work_start,
            revision: self.setup.schedule.revision,
            work_date: self.work_date,
        }
    }
}

/// How far a start has come.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Phase {
    /// Planned again on each look until its time comes.
    Waiting,
    Running,
    /// Not read yet. The claim stays until the next try.
    Again(Claim),
    /// Over for this workday, whatever came out.
    Over,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Claim {
    id: AttemptId,
    tries: u32,
    /// On the timer that no clock change moves.
    at: Duration,
}

struct Entry {
    number: u64,
    job: Job,
    phase: Phase,
}

type Due = (u64, Job, Option<Claim>);

impl Table {
    /// Marks what has to run now, and says how long the next one can wait.
    fn due(&mut self, now: UtcInstant, timer: Duration) -> (Vec<Due>, Duration) {
        let (mut due, mut delay) = (vec![], CHECK);
        for index in 0..self.entries.len() {
            let Entry { job, phase, number } = &self.entries[index];
            let left = |until: UtcInstant| {
                let left = until.value() - now.value();
                Duration::try_from(left).unwrap_or_default()
            };
            let (wait, claim) = match *phase {
                Phase::Waiting => (left(job.start), None),
                // The timer may have slept, so the wall clock counts as well.
                Phase::Again(claim) => {
                    let wait = claim.at.saturating_sub(timer);
                    (wait.min(left(job.planned().deadline)), Some(claim))
                }
                Phase::Running | Phase::Over => continue,
            };
            // After a change, the worker of the old plan ends first.
            let busy = |entry: &Entry| {
                entry.phase == Phase::Running && entry.job.setup.pool == job.setup.pool
            };
            if wait > Duration::ZERO {
                delay = delay.min(wait);
            } else if !self.entries.iter().any(busy) {
                due.push((*number, job.clone(), claim));
                self.entries[index].phase = Phase::Running;
            }
        }
        self.workers += due.len();
        (due, delay)
    }
}

#[derive(Default)]
struct Table {
    /// Whether the attempts of the last run are closed.
    recovered: bool,
    complained: bool,
    entries: Vec<Entry>,
    numbers: u64,
    workers: usize,
    woken: bool,
}

impl Table {
    fn wait_for_wake(&self, paused: Option<bool>) -> bool {
        self.recovered
            && self.workers == 0
            && paused == Some(true)
            && !self
                .entries
                .iter()
                .any(|entry| matches!(entry.phase, Phase::Again(_)))
    }
}

pub struct Dispatcher {
    host: Host,
    table: Mutex<Table>,
    changed: Condvar,
    stopped: AtomicBool,
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// Never keeps the store locked after `work`.
fn with_store<T>(
    ledger: &Ledger,
    work: impl FnOnce(&mut Store) -> mms_storage::Result<T>,
) -> mms_storage::Result<T> {
    match &mut *locked(ledger) {
        Ok(store) => work(store),
        Err(_) => Err(std::io::Error::other("the store is not available").into()),
    }
}

impl Dispatcher {
    /// Does nothing until [`Dispatcher::start`].
    pub fn new(host: Host) -> Arc<Self> {
        Arc::new(Self {
            host,
            table: Mutex::default(),
            changed: Condvar::new(),
            stopped: AtomicBool::new(false),
        })
    }

    /// Starts the loop. Only once, and only in the one running app: the first
    /// thing it does is to close every attempt that is still open.
    pub fn start(self: &Arc<Self>) -> std::io::Result<()> {
        let this = self.clone();
        let work = move || {
            while !this.stopped() {
                let delay = this.tick();
                // Host callbacks can take other locks. A wake during this
                // check stays recorded in the table until we consume it.
                let paused = (this.host.paused)();
                let idle = |table: &mut Table| !table.woken && !this.stopped();
                let table = locked(&this.table);
                // A pending retry still has a claim to close on pause.
                let mut table = if table.wait_for_wake(paused) {
                    this.changed
                        .wait_while(table, idle)
                        .unwrap_or_else(|e| e.into_inner())
                } else {
                    let waited = this.changed.wait_timeout_while(table, delay, idle);
                    waited.unwrap_or_else(|e| e.into_inner()).0
                };
                table.woken = false;
            }
        };
        thread::Builder::new().spawn(work).map(drop)
    }

    /// Something changed that a plan depends on.
    pub fn wake(&self) {
        locked(&self.table).woken = true;
        self.changed.notify_all();
    }

    /// Nothing starts from now on. A CLI that already sends is told to stop,
    /// and its attempt is uncertain.
    pub fn stop(&self) {
        self.stopped.store(true, Ordering::Release);
        self.wake();
    }

    fn stopped(&self) -> bool {
        self.stopped.load(Ordering::Acquire)
    }

    /// Whether the attempts of the last run are closed. No task may start before.
    pub(crate) fn recovered(&self) -> bool {
        locked(&self.table).recovered
    }

    /// The next planned start for this allowance, or one that is running or
    /// waits for another try. Queued tasks have to leave it enough time.
    pub fn next_start(&self, pool: PoolId) -> Option<UtcInstant> {
        let table = locked(&self.table);
        let open = table
            .entries
            .iter()
            .filter(|entry| entry.phase != Phase::Over && entry.job.setup.pool == pool);
        open.map(|entry| entry.job.start)
            .min_by_key(|start| start.value())
    }

    /// Returns when no start is being worked on.
    pub fn settle(&self) {
        let busy = |table: &mut Table| table.workers > 0;
        drop(self.changed.wait_while(locked(&self.table), busy));
    }

    /// One look at the clock: plans, starts what is due, and says when to look
    /// again. The loop calls it. Tests call it instead of the loop.
    pub fn tick(self: &Arc<Self>) -> Duration {
        if self.stopped() || !self.recover() {
            return CHECK;
        }
        let zone = (self.host.zone)();
        let (now, timer) = (self.now(), self.host.clock.elapsed());
        let setups = zone.as_deref().map(|zone| (self.host.plans)(now, zone));
        let setups = setups.unwrap_or_default();
        let jobs = self.plan(&setups, zone.as_deref().unwrap_or_default(), now);

        let mut table = locked(&self.table);
        let mut events = vec![];
        let mut withdrawn = vec![];
        table.entries.retain(|entry| {
            let job = &entry.job;
            let known = zone.as_ref() == Some(&job.zone) && setups.contains(&job.setup);
            match entry.phase {
                Phase::Waiting => {
                    let keep = known && (job.passed(now) || jobs.iter().any(|new| new.same(job)));
                    if !keep {
                        events.push((job.setup.pool, Change::Planned { start: None }));
                    }
                    keep
                }
                // Its worker sees by itself that the plan is gone.
                Phase::Running => true,
                Phase::Again(claim) => {
                    if !known {
                        withdrawn.push((job.setup.pool, claim.id));
                    }
                    known
                }
                Phase::Over => {
                    let today = local(&job.setup.schedule.zone, now);
                    known && today.is_some_and(|today| today.date() <= job.work_date)
                }
            }
        });
        for job in jobs {
            let entry = table.entries.iter_mut().find(|entry| entry.job.same(&job));
            let fixed = |entry: &Entry| entry.phase != Phase::Waiting || entry.job.passed(now);
            if entry.as_ref().is_some_and(|e| fixed(e) || e.job == job) {
                continue;
            }
            let start = Some(job.start);
            events.push((job.setup.pool, Change::Planned { start }));
            if let Some(entry) = entry {
                entry.job = job;
                continue;
            }
            table.numbers += 1;
            let number = table.numbers;
            table.entries.push(Entry {
                number,
                job,
                phase: Phase::Waiting,
            });
        }
        let (due, delay) = table.due(now, timer);
        drop(table);

        for (pool, change) in events {
            self.publish(pool, None, change);
        }
        for (pool, id) in withdrawn {
            self.publish(pool, Some(id), Change::Withdrawn);
            self.close(pool, id, Reason::Ineligible);
        }
        for (number, job, claim) in due {
            self.work(number, job, claim);
        }
        delay
    }

    /// Runs one start on a thread of its own.
    fn work(self: &Arc<Self>, number: u64, job: Job, claim: Option<Claim>) {
        let this = self.clone();
        let pool = job.setup.pool;
        let work = move || {
            let run = || this.run(&job, claim);
            // After a panic an open claim blocks its day, which is safe.
            let next = catch_unwind(AssertUnwindSafe(run)).unwrap_or(Phase::Over);
            this.done(number, next);
        };
        if thread::Builder::new().spawn(work).is_err() {
            if let Some(claim) = claim {
                self.close(pool, claim.id, Reason::NotSent);
            }
            self.done(number, Phase::Over);
        }
    }

    fn done(&self, number: u64, next: Phase) {
        let mut table = locked(&self.table);
        if let Some(entry) = table.entries.iter_mut().find(|e| e.number == number) {
            entry.phase = next;
        }
        table.workers -= 1;
        table.woken = true;
        drop(table);
        self.changed.notify_all();
    }

    /// Closes what the last run left open. Nothing starts before that worked.
    fn recover(&self) -> bool {
        if locked(&self.table).recovered {
            return true;
        }
        let closed = self.store(|store| store.reconcile(self.now()));
        let mut table = locked(&self.table);
        table.recovered = closed.is_ok();
        let complained = std::mem::replace(&mut table.complained, closed.is_err());
        drop(table);
        let Ok(closed) = closed else {
            if !complained {
                self.emit(None, None, Change::StorageError);
            }
            return false;
        };
        let reason = Reason::Interrupted;
        for (id, pool, state) in closed {
            self.publish(pool, Some(id), Change::Saved { state, reason });
        }
        true
    }

    /// The starts for today's and tomorrow's workday of each schedule, never
    /// for an older one.
    fn plan(&self, setups: &[Setup], zone: &str, now: UtcInstant) -> Vec<Job> {
        let known = self.host.refresher.subscriptions().subscriptions;
        let mut jobs = vec![];
        for setup in setups {
            let snapshot = known
                .iter()
                .find(|source| source.provider == setup.provider)
                .and_then(|source| source.snapshot.as_ref());
            let meters = snapshot.and_then(|snapshot| send::meters(snapshot, setup.pool));
            let today = local(&setup.schedule.zone, now).map(|now| now.date());
            let (Some(meters), Some(today)) = (meters, today) else {
                continue;
            };
            if setup.start == Start::Now {
                continue;
            }
            let days = [Some(today), today.next_day()].into_iter().flatten();
            for work_date in days.filter(|day| !setup.days_off.contains(day)) {
                let plan = setup.plan(meters, now, work_date).ok();
                jobs.extend(plan.and_then(|plan| setup.job(zone, &plan)));
            }
        }
        jobs
    }

    fn now(&self) -> UtcInstant {
        self.host.clock.now()
    }

    fn store<T>(
        &self,
        work: impl FnOnce(&mut Store) -> mms_storage::Result<T>,
    ) -> mms_storage::Result<T> {
        with_store(&self.host.ledger, work)
    }

    fn publish(&self, pool: PoolId, attempt: Option<AttemptId>, change: Change) {
        self.emit(Some(pool), attempt, change);
    }

    fn emit(&self, pool: Option<PoolId>, attempt: Option<AttemptId>, change: Change) {
        (self.host.publish)(Event {
            at: self.now(),
            pool,
            attempt,
            change,
        });
    }

    /// Saves what became of an attempt.
    fn save(&self, pool: PoolId, id: AttemptId, state: State, reason: Reason) -> bool {
        let at = self.now();
        let saved = self.store(|store| store.transition(id, state, at, reason));
        let change = match saved {
            Ok(()) => Change::Saved { state, reason },
            Err(_) => Change::StorageError,
        };
        self.publish(pool, Some(id), change);
        saved.is_ok()
    }

    /// For a claim that was never sent.
    fn close(&self, pool: PoolId, id: AttemptId, reason: Reason) {
        self.save(pool, id, State::Skipped, reason);
    }
}

#[cfg(test)]
mod wait_tests {
    use super::Table;

    #[test]
    fn only_a_recovered_idle_and_confirmed_pause_waits_without_a_timeout() {
        let mut table = Table::default();
        assert!(!table.wait_for_wake(Some(true)), "retry recovery");
        table.recovered = true;
        assert!(!table.wait_for_wake(None), "check unknown state again");
        assert!(!table.wait_for_wake(Some(false)), "check active deadlines");
        assert!(table.wait_for_wake(Some(true)), "no timer while paused");
        table.workers = 1;
        assert!(!table.wait_for_wake(Some(true)), "finish active work");
    }
}
