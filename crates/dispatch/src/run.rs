//! Runs an approved task of the queue, at most one at a time.
//!
//! What prevents a second run is the ledger, not this loop: a claim is saved
//! before the CLI runs, and with "dispatching" the task has an outcome that no
//! restart takes back. Until everything that needs no reading is met, nothing
//! here reads a provider. In the shipped app that is never, because no provider
//! has a [`JobPermission`](mms_domain::JobPermission).
use crate::{
    CHECK, Change, Dispatcher, Event, locked,
    queue::{Found, Look, Queue, find, package},
    send::{LOOK, MAX_OUTPUT},
};
use mms_domain::{
    PoolId, ProviderId, Snapshot, UtcInstant,
    adapter::{Adapter, AdapterError, JobAnswer, Outcome, Request},
};
use mms_scheduler::{
    decide::{MAX_AGE, Reason as Cause},
    local,
    queue::{MARGIN, Reason as Stop, reset_of},
};
use mms_storage::{AttemptId, Error, MAX_RESULT, Reason, Run, State, TaskJob, TaskResult};
use std::{
    num::NonZeroU32,
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Duration,
};

/// The time between two readings of one provider that led to no run.
const READ_AGAIN: Duration = Duration::from_secs(5 * 60);

#[derive(Default)]
struct Table {
    woken: bool,
    /// Until when no provider is read again for the queue, on the timer that no
    /// clock change moves.
    holds: Vec<(ProviderId, Duration)>,
    /// An outcome that the store did not take yet.
    unsaved: Option<End>,
}

/// How a run ended.
struct End {
    id: AttemptId,
    task: i64,
    pool: PoolId,
    state: State,
    reason: Reason,
    result: Option<TaskResult>,
}

pub struct Runner {
    queue: Arc<Queue>,
    dispatcher: Arc<Dispatcher>,
    publish: Box<dyn Fn(Event) + Send + Sync>,
    table: Mutex<Table>,
    changed: Condvar,
    stopped: AtomicBool,
}

/// Why a claimed or running task stops.
fn why(stops: &[Stop]) -> Reason {
    let has = |wanted: &[Stop]| stops.iter().any(|stop| wanted.contains(stop));
    if has(&[Stop::NotIdle, Stop::IdleUnknown]) {
        Reason::UserReturned
    } else if has(&[Stop::Start(Cause::Paused), Stop::TaskPaused, Stop::QueueOff]) {
        Reason::Paused
    } else if has(&[Stop::ResetTooNear]) {
        Reason::Expired
    } else {
        Reason::Ineligible
    }
}

/// Bounds what a model wrote. Control characters and marks that change the
/// direction of text are left out, so that it shows as it is.
fn plain(text: &str, at: UtcInstant) -> TaskResult {
    let hidden = |c: char| {
        (c.is_control() && c != '\n' && c != '\t')
            || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
    };
    let mut text: String = text.chars().filter(|c| !hidden(*c)).collect();
    let cut = text.len() > MAX_RESULT;
    if cut {
        text.truncate(text.floor_char_boundary(MAX_RESULT));
    }
    TaskResult { at, cut, text }
}

impl Runner {
    /// Does nothing until [`Runner::start`]. `publish` says that a run changed.
    pub fn new(
        queue: Arc<Queue>,
        dispatcher: Arc<Dispatcher>,
        publish: impl Fn(Event) + Send + Sync + 'static,
    ) -> Arc<Self> {
        Arc::new(Self {
            queue,
            dispatcher,
            publish: Box::new(publish),
            table: Mutex::default(),
            changed: Condvar::new(),
            stopped: AtomicBool::new(false),
        })
    }

    /// Starts the loop. Only once, in the one running app, after
    /// [`Dispatcher::start`].
    pub fn start(self: &Arc<Self>) -> std::io::Result<()> {
        let this = self.clone();
        let work = move || {
            while !this.stopped() {
                let delay = this.tick();
                let idle = |table: &mut Table| !table.woken && !this.stopped();
                let table = locked(&this.table);
                let mut table = match delay {
                    Some(delay) => {
                        let waited = this.changed.wait_timeout_while(table, delay, idle);
                        waited.unwrap_or_else(|e| e.into_inner()).0
                    }
                    None => this
                        .changed
                        .wait_while(table, idle)
                        .unwrap_or_else(|e| e.into_inner()),
                };
                table.woken = false;
            }
        };
        thread::Builder::new().spawn(work).map(drop)
    }

    /// Something changed that a task depends on.
    pub fn wake(&self) {
        locked(&self.table).woken = true;
        self.changed.notify_all();
    }

    /// Nothing runs from now on. A CLI that already runs is told to stop, and
    /// its task is uncertain.
    pub fn stop(&self) {
        self.stopped.store(true, Ordering::Release);
        self.wake();
    }

    fn stopped(&self) -> bool {
        self.stopped.load(Ordering::Acquire)
    }

    /// One look at the queue. It runs one task if nothing blocks it, and returns
    /// when that is over. `None` means that only a wake can change anything.
    /// The loop calls it. Tests call it instead of the loop.
    pub fn tick(&self) -> Option<Duration> {
        if self.stopped() {
            return None;
        }
        // An attempt that is still open would be closed under a new run.
        if !self.dispatcher.recovered() || !self.save_left() {
            return Some(CHECK);
        }
        // Before anything else, and without the idle signal: can any task run at
        // all, whatever the clock and the next reading say?
        let assume_away = Look {
            idle: Some(Duration::MAX),
            max_age: None,
            running: None,
        };
        let Some(seen) = self.queue.look(&assume_away) else {
            return Some(CHECK);
        };
        let changes = |stop: &Stop| stop.from_reading() || *stop == Stop::StartFirst;
        let possible = |found: &Found| found.blocked.iter().all(changes);
        if !seen.tasks.iter().any(possible) {
            return None;
        }
        let now = Look {
            idle: (self.queue.signals.idle)(),
            ..assume_away
        };
        let Some(seen) = self.queue.look(&now) else {
            return Some(CHECK);
        };
        let timer = self.queue.schedules.sources.clock.elapsed();
        // The user may be away with the window hidden, when nothing else reads.
        // An old reading is then no answer, and a new one is.
        let old = Stop::Start(Cause::StaleReading);
        let ready = |found: &&Found| {
            let blocked = &found.blocked;
            blocked.is_empty()
                || (blocked.contains(&old) && blocked.iter().all(|stop| stop.from_reading()))
        };
        let held = |provider| {
            let table = locked(&self.table);
            let mut holds = table.holds.iter();
            holds.any(|(held, until)| *held == provider && timer < *until)
        };
        let next = seen.tasks.iter().filter(ready);
        let next = next.map(|found| (found.task.id, found.task.job));
        if let Some((task, job)) = next.into_iter().find(|(_, job)| !held(job.provider)) {
            let provider = job.provider;
            let mut table = locked(&self.table);
            table.holds.retain(|(held, _)| *held != provider);
            table.holds.push((provider, timer + READ_AGAIN));
            drop(table);
            // After a panic an open claim blocks its pool, which is safe.
            let _ = catch_unwind(AssertUnwindSafe(|| self.run(task, job)));
            *locked(&self.queue.running) = None;
        }
        Some(CHECK)
    }

    /// Reads the provider, checks everything again and runs the task once. No
    /// lock is held while a provider works.
    fn run(&self, task: i64, job: TaskJob) -> Option<()> {
        let host = &self.queue.schedules.sources;
        let store = &self.queue.schedules;
        let (provider, pool) = (job.provider, job.pool);
        let (_, adapter) = host.adapters.iter().find(|(known, _)| *known == provider)?;
        let read = host.refresher.preflight(provider, pool, MAX_AGE);
        let snapshot = read.ok()?;

        // Everything again, now with that reading.
        let seen = self.queue.look(&self.now(None))?;
        let found = seen.tasks.iter().find(|found| found.task.id == task)?;
        if !found.blocked.is_empty() {
            return None;
        }
        let shown = seen.sources.iter().find(|s| s.provider == provider)?;
        let reset = reset_of(shown.snapshot.as_ref()?, pool)?;
        let limit = Duration::from_secs(u64::from(job.minutes) * 60);
        let (end, last) = (seen.now.after(limit), reset.before(MARGIN));
        let until = if end.value() < last.value() {
            end
        } else {
            last
        };
        let zone = (host.zone)()?;
        let work_date = local(&zone, seen.now)?.date();
        let run = Run {
            task,
            digest: &found.package.digest,
            job,
            reset,
            until,
            work_date,
            zone: &zone,
        };
        let claimed = store.store(|store| store.claim_job(&run, seen.now));
        let id = match claimed {
            Ok(id) => id?,
            Err(_) => {
                self.publish(pool, None, Change::StorageError);
                return None;
            }
        };
        self.saved(pool, id, State::Claimed, Reason::Reserved);
        *locked(&self.queue.running) = Some(task);

        // Again, because saving took time. The text is read together with the
        // approval, right before the store takes the last step.
        let stops = self.stops(task, until);
        let message = if stops.is_empty() && !self.stopped() {
            let at = host.clock.now();
            store.store(|store| {
                let package = package(&find(store.queue_tasks()?, task)?);
                if package.digest != run.digest {
                    return Err(Error::Blocked);
                }
                store.dispatch_job(id, &run, at)?;
                Ok(package.text)
            })
        } else {
            Err(Error::Blocked)
        };
        let Ok(message) = message else {
            let (state, reason) = (State::Skipped, why(&stops));
            locked(&self.table).unsaved = Some(End::of(id, task, pool, state, reason));
            self.save_left();
            return None;
        };
        self.saved(pool, id, State::Dispatching, Reason::Approved);

        let stopped_by = Mutex::new(None);
        let ran = self.execute(&run, &snapshot, &message, &**adapter, &stopped_by);
        let stopped_by = *locked(&stopped_by);
        let (state, reason, text) = match ran {
            Ok(JobAnswer::Text(text)) => (State::Accepted, Reason::ProviderAccepted, Some(text)),
            Ok(JobAnswer::Uncertain) => {
                // The adapter watches the end of the time on its own.
                let late = host.clock.now().value() >= until.value();
                let reason = match stopped_by {
                    Some(reason) => reason,
                    None if late => Reason::Expired,
                    None => Reason::UnknownDelivery,
                };
                (State::Uncertain, reason, None)
            }
            // The adapter guarantees that nothing went out.
            Err(_) => (State::Failed, Reason::NotSent, None),
        };
        locked(&self.table).unsaved = Some(End {
            result: text.map(|text| plain(&text, host.clock.now())),
            ..End::of(id, task, pool, state, reason)
        });
        self.save_left();
        if ran_out(state) && !self.stopped() {
            // An ordinary reading, to see what it used.
            drop(host.refresher.refresh(provider));
        }
        Some(())
    }

    /// The only place that sends a task. Whatever happens, never twice.
    fn execute(
        &self,
        run: &Run<'_>,
        snapshot: &Snapshot,
        message: &str,
        adapter: &dyn Adapter,
        stopped_by: &Mutex<Option<Reason>>,
    ) -> Outcome<JobAnswer> {
        let host = &self.queue.schedules.sources;
        let began = host.clock.elapsed();
        let left = run.until.value() - host.clock.now().value();
        let left = Duration::try_from(left).unwrap_or_default().as_millis();
        let timeout = u32::try_from(left).ok().and_then(NonZeroU32::new);
        let timeout_ms = timeout.ok_or(AdapterError::Timeout)?;
        // The first look is always a complete one.
        let looked = Mutex::new(None::<Duration>);
        let cancelled = || {
            let stop = |reason| {
                locked(stopped_by).get_or_insert(reason);
                true
            };
            if self.stopped() {
                return stop(Reason::Interrupted);
            }
            if (host.paused)() != Some(false) {
                return stop(Reason::Paused);
            }
            if !host.refresher.is_on(run.job.provider) {
                return stop(Reason::Ineligible);
            }
            let timer = host.clock.elapsed();
            // Also when the clock was set back.
            if timer.saturating_sub(began).as_millis() >= left {
                return stop(Reason::Expired);
            }
            let mut looked = locked(&looked);
            if looked.is_some_and(|last| timer.saturating_sub(last) < LOOK) {
                return false;
            }
            *looked = Some(timer);
            drop(looked);
            let stops = self.stops(run.task, run.until);
            !stops.is_empty() && stop(why(&stops))
        };
        let request = Request {
            installation: snapshot.installation.id,
            pool: run.job.pool,
            message,
            until: run.until,
            timeout_ms,
            max_output_bytes: MAX_OUTPUT,
            cancelled: &cancelled,
        };
        // A panic says nothing about what went out before it.
        catch_unwind(AssertUnwindSafe(|| adapter.run_job(request)))
            .unwrap_or(Ok(JobAnswer::Uncertain))
    }

    fn now(&self, running: Option<i64>) -> Look {
        Look {
            idle: (self.queue.signals.idle)(),
            max_age: Some(MAX_AGE),
            running,
        }
    }

    /// Why this task may not go on. The age of the reading does not count: while
    /// nobody uses the app, nothing reads the provider again. What the last one
    /// says does.
    fn stops(&self, task: i64, until: UtcInstant) -> Vec<Stop> {
        let gone = vec![Stop::NotApproved];
        let Some(mut seen) = self.queue.look(&self.now(Some(task))) else {
            return gone;
        };
        let Some(found) = seen.tasks.pop() else {
            return gone;
        };
        let mut stops = found.blocked;
        stops.retain(|stop| *stop != Stop::Start(Cause::StaleReading));
        if seen.now.value() >= until.value() {
            stops.push(Stop::ResetTooNear);
        }
        stops
    }

    /// Saves an outcome that is not in the store yet. Until that works, the
    /// store has "uncertain", and no other task runs.
    fn save_left(&self) -> bool {
        let Some(end) = locked(&self.table).unsaved.take() else {
            return true;
        };
        let at = self.queue.schedules.sources.clock.now();
        let saved = self.queue.schedules.store(|store| match end.state {
            // A reset of all data removed it.
            _ if store.history(end.id)?.is_empty() => Ok(()),
            State::Skipped => store.transition(end.id, end.state, at, end.reason),
            _ => store.finish_job(
                end.id,
                end.task,
                end.state,
                end.reason,
                at,
                end.result.as_ref(),
            ),
        });
        match saved {
            Ok(()) => {
                self.saved(end.pool, end.id, end.state, end.reason);
                true
            }
            Err(_) => {
                self.publish(end.pool, Some(end.id), Change::StorageError);
                locked(&self.table).unsaved = Some(end);
                false
            }
        }
    }

    fn saved(&self, pool: PoolId, id: AttemptId, state: State, reason: Reason) {
        self.publish(pool, Some(id), Change::Saved { state, reason });
    }

    fn publish(&self, pool: PoolId, attempt: Option<AttemptId>, change: Change) {
        (self.publish)(Event {
            at: self.queue.schedules.sources.clock.now(),
            pool: Some(pool),
            attempt,
            change,
        });
    }
}

impl End {
    fn of(id: AttemptId, task: i64, pool: PoolId, state: State, reason: Reason) -> Self {
        Self {
            id,
            task,
            pool,
            state,
            reason,
            result: None,
        }
    }
}

/// Whether a request went out, or may have.
fn ran_out(state: State) -> bool {
    matches!(state, State::Accepted | State::Uncertain)
}
