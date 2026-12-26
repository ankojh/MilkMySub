use mms_domain::{adapter::*, testing::*, *};
use mms_refresh::*;
use mms_storage::{Schedule, Store, Unavailable};
use serde_json::{Value, from_value, json, to_value};
use std::{
    sync::{
        Arc, Condvar, Mutex, MutexGuard,
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
    time::Duration,
};
use time::format_description::well_known::Rfc3339;
use uuid::Uuid;

const START: &str = "2026-01-01T00:00:00Z";
const MINUTE: u64 = 60;

fn snapshot(name: &str) -> Snapshot {
    let mut all: Value =
        serde_json::from_str(include_str!("../../../fixtures/snapshots-v1.json")).unwrap();
    from_value(all[name].take()).unwrap()
}

fn instant(text: &str) -> UtcInstant {
    text.to_owned().try_into().unwrap()
}

fn uuid(n: u128) -> Uuid {
    Uuid::from_u128(n)
}

/// The same provider with another account signed in.
fn other_account() -> Snapshot {
    let mut other = snapshot("multi_pool");
    other.account = Field::Known(AccountRef {
        billing_account: AccountId(uuid(0x20)),
        workspace: WorkspaceId(uuid(0x21)),
    });
    pools(&mut other).truncate(1);
    pools(&mut other)[0].allowance = AllowanceId(uuid(0x22));
    other
}

fn signed_out() -> Snapshot {
    let mut out = snapshot("multi_pool");
    out.account = Field::Missing(Missing::SignedOut);
    out.auth = Field::Known(Auth::SignedOut);
    out.pools = Field::Missing(Missing::SignedOut);
    out
}

/// Limits without a provider identity, as Claude Code gives them.
fn unresolved(allowance: u128) -> Snapshot {
    let mut snapshot = snapshot("multi_pool");
    snapshot.installation.provider = ProviderId::ClaudeCode;
    snapshot.installation.id = InstallationId(uuid(0x30));
    snapshot.account = Field::Missing(Missing::NotReported);
    pools(&mut snapshot).truncate(1);
    pools(&mut snapshot)[0].identity = Identity::Unresolved;
    pools(&mut snapshot)[0].allowance = AllowanceId(uuid(allowance));
    snapshot
}

fn pools(snapshot: &mut Snapshot) -> &mut Vec<Pool> {
    match &mut snapshot.pools {
        Field::Known(pools) => pools,
        Field::Missing(_) => panic!("pools expected"),
    }
}

fn meters(snapshot: &mut Snapshot) -> impl Iterator<Item = &mut Meter> {
    pools(snapshot)
        .iter_mut()
        .filter_map(|pool| match &mut pool.meters {
            Field::Known(meters) => Some(meters),
            Field::Missing(_) => None,
        })
        .flatten()
}

/// The fake provider behind a gate, with answers that can change.
struct Gated {
    fake: Mutex<Arc<FakeProvider>>,
    closed: Mutex<bool>,
    opened: Condvar,
    calls: AtomicUsize,
    entered: Mutex<mpsc::Sender<()>>,
    waiting: Mutex<mpsc::Receiver<()>>,
}

impl Gated {
    fn new(snapshot: Snapshot) -> Arc<Self> {
        let (entered, waiting) = mpsc::channel();
        Arc::new(Self {
            fake: Mutex::new(Arc::new(FakeProvider::new(snapshot))),
            closed: Mutex::new(false),
            opened: Condvar::new(),
            calls: AtomicUsize::new(0),
            entered: Mutex::new(entered),
            waiting: Mutex::new(waiting),
        })
    }
    fn answer(&self, change: impl FnOnce(&mut FakeProvider)) {
        let mut fake = self.fake.lock().unwrap();
        let mut next = FakeProvider::new(fake.snapshot.clone());
        next.capabilities = fake.capabilities;
        change(&mut next);
        *fake = Arc::new(next);
    }
    fn show(&self, snapshot: Snapshot) {
        self.answer(|fake| fake.snapshot = snapshot);
    }
    fn fail(&self, error: AdapterError) {
        self.answer(|fake| fake.refresh_result = Some(Err(error)));
    }
    fn close(&self) {
        *self.closed.lock().unwrap() = true;
    }
    fn open(&self) {
        *self.closed.lock().unwrap() = false;
        self.opened.notify_all();
    }
    /// Returns once a call hangs at the closed gate.
    fn hangs(&self) {
        let waiting = self.waiting.lock().unwrap();
        waiting.recv_timeout(Duration::from_secs(10)).unwrap();
    }
    fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
    /// The answer is the one from when the call began.
    fn pass(&self) -> Arc<FakeProvider> {
        let fake = self.fake.lock().unwrap().clone();
        self.calls.fetch_add(1, Ordering::SeqCst);
        let closed = self.closed.lock().unwrap();
        if *closed {
            self.entered.lock().unwrap().send(()).unwrap();
        }
        drop(self.opened.wait_while(closed, |closed| *closed).unwrap());
        fake
    }
}

impl Adapter for Gated {
    fn capabilities(&self) -> Capabilities {
        self.fake.lock().unwrap().capabilities
    }
    fn discover(&self) -> Outcome<Vec<Installation>> {
        self.fake.lock().unwrap().discover()
    }
    fn inspect(&self, id: InstallationId) -> Outcome<Inspection> {
        self.pass().inspect(id)
    }
    fn refresh(&self, id: InstallationId, account: AccountRef) -> Outcome<Inspection> {
        self.pass().refresh(id, account)
    }
    fn execute(&self, _: Request<'_>) -> Outcome<Receipt> {
        panic!("a refresh never sends")
    }
}

struct Bench {
    codex: Arc<Gated>,
    claude: Arc<Gated>,
    open_code: Arc<Gated>,
    clock: Arc<FakeClock>,
    ledger: Ledger,
    events: Arc<(Mutex<Vec<Subscriptions>>, Condvar)>,
    refresher: Arc<Refresher>,
    dir: tempfile::TempDir,
}

fn bench() -> Bench {
    let codex = Gated::new(snapshot("multi_pool"));
    let claude = Gated::new(unresolved(0x40));
    claude.answer(|fake| {
        fake.capabilities.refresh = false;
        fake.capabilities.link = true;
    });
    let mut third = snapshot("weekly_only");
    third.installation.provider = ProviderId::OpenCode;
    third.installation.id = InstallationId(uuid(0x50));
    let open_code = Gated::new(third);
    let clock = Arc::new(FakeClock::new(instant(START)));
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let ledger: Ledger = Arc::new(Mutex::new(Ok(store)));
    let events = Arc::new((Mutex::new(Vec::new()), Condvar::new()));
    let sink = events.clone();
    let adapters: Vec<(ProviderId, Arc<dyn Adapter>)> = vec![
        (ProviderId::Codex, codex.clone()),
        (ProviderId::ClaudeCode, claude.clone()),
        (ProviderId::OpenCode, open_code.clone()),
    ];
    let refresher = Refresher::new(adapters, ledger.clone(), clock.clone(), move |event| {
        sink.0.lock().unwrap().push(event);
        sink.1.notify_all();
    });
    Bench {
        codex,
        claude,
        open_code,
        clock,
        ledger,
        events,
        refresher,
        dir,
    }
}

impl Bench {
    fn on(&self, provider: ProviderId) {
        self.refresher.switch(provider, true).unwrap().wait();
    }
    fn refresh(&self, provider: ProviderId) {
        self.refresher.refresh(provider).unwrap().wait();
    }
    fn view(&self, provider: ProviderId) -> Subscription {
        let all = self.refresher.subscriptions().subscriptions;
        all.into_iter().find(|s| s.provider == provider).unwrap()
    }
    fn shown(&self, provider: ProviderId) -> Snapshot {
        self.view(provider).snapshot.unwrap()
    }
    fn freshness(&self, provider: ProviderId) -> Vec<Freshness> {
        let mut shown = self.shown(provider);
        meters(&mut shown).map(|m| m.freshness.clone()).collect()
    }
    /// All events up to the state that is shown now. A reading wakes those who
    /// wait for it right before it publishes, so its event can still be missing.
    fn events(&self) -> MutexGuard<'_, Vec<Subscriptions>> {
        let shown = self.refresher.subscriptions().revision;
        let (events, came) = &*self.events;
        let missing = |events: &mut Vec<Subscriptions>| {
            events.last().map_or(0, |event| event.revision) < shown
        };
        let limit = Duration::from_secs(10);
        let events = events.lock().unwrap();
        let (events, waited) = came.wait_timeout_while(events, limit, missing).unwrap();
        assert!(!waited.timed_out(), "no event for revision {shown}");
        events
    }
    fn now(&self) -> String {
        self.clock.now().into()
    }
    fn sleep(&self, seconds: u64) {
        let later = self.clock.now().value() + Duration::from_secs(seconds);
        self.clock
            .set_wall(instant(&later.format(&Rfc3339).unwrap()));
    }
    /// Lets time pass with a pulse every five seconds, as the host does.
    fn pass(&self, seconds: u64) {
        for _ in 0..seconds / 5 {
            self.sleep(5);
            self.clock.advance_timer(Duration::from_secs(5));
            for pending in self.refresher.tick(true) {
                pending.wait();
            }
        }
    }
    fn store<T>(&self, work: impl FnOnce(&mut Store) -> T) -> T {
        work(self.ledger.lock().unwrap().as_mut().unwrap())
    }
}

/// `snapshot` measured at `at`, with resets that are far away.
fn measured(mut snapshot: Snapshot, at: &str) -> Snapshot {
    snapshot.observed_at = Field::Known(instant(at));
    for meter in meters(&mut snapshot) {
        meter.observed_at = Field::Known(instant(at));
        meter.reset_at = Field::Known(instant("2026-02-01T00:00:00Z"));
    }
    snapshot
}

fn schedule() -> Schedule {
    Schedule {
        revision: 1,
        zone: "Asia/Kolkata".into(),
        weekdays: 31,
        start_minute: 540,
        end_minute: 1080,
    }
}

use ProviderId::{ClaudeCode, Codex, OpenCode};

#[test]
fn ten_callers_share_one_call_and_a_hung_provider_blocks_nobody() {
    let b = bench();
    b.on(Codex);
    b.on(OpenCode);
    let before = b.codex.calls();
    b.codex.close();
    let gate = std::sync::Barrier::new(10);
    std::thread::scope(|scope| {
        let callers: Vec<_> = (0..10)
            .map(|_| {
                scope.spawn(|| {
                    gate.wait();
                    b.refresher.refresh(Codex).unwrap()
                })
            })
            .collect();
        let pending: Vec<_> = callers.into_iter().map(|c| c.join().unwrap()).collect();
        b.codex.hangs();
        // Cached data and another account do not wait for the hung one.
        assert!(b.view(Codex).snapshot.is_some());
        let other = b.open_code.calls();
        b.refresh(OpenCode);
        assert_eq!(b.open_code.calls(), other + 1);
        b.codex.open();
        pending.into_iter().for_each(Pending::wait);
    });
    assert_eq!(b.codex.calls(), before + 1);
    assert_eq!(b.view(Codex).problem, None);
}

#[test]
fn at_most_two_background_readings_run_at_once() {
    let b = bench();
    let all = [
        (Codex, &b.codex),
        (OpenCode, &b.open_code),
        (ClaudeCode, &b.claude),
    ];
    all.iter().for_each(|(_, gated)| gated.close());
    let mut pending = Vec::new();
    for (provider, gated) in &all[..2] {
        pending.push(b.refresher.switch(*provider, true).unwrap());
        gated.hangs();
    }
    pending.push(b.refresher.switch(ClaudeCode, true).unwrap());
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(b.claude.calls(), 0);
    // The user's own check does not wait in line.
    let checked = b.refresher.check(ClaudeCode, || {
        let snapshot = unresolved(0x40);
        (
            (),
            Ok(Inspection {
                snapshot,
                problem: None,
            }),
        )
    });
    assert!(checked.is_ok());
    b.codex.open();
    b.claude.hangs();
    b.open_code.open();
    b.claude.open();
    pending.into_iter().for_each(Pending::wait);
    assert_eq!(b.claude.calls(), 1);
}

#[test]
fn waits_grow_until_the_provider_recovers() {
    let b = bench();
    let far = |b: &Bench| measured(snapshot("multi_pool"), &b.now());
    b.codex.show(far(&b));
    b.on(Codex);
    let calls = || b.codex.calls();
    assert_eq!(calls(), 1);
    b.pass(5 * MINUTE - 5);
    assert_eq!(calls(), 1);
    b.pass(5);
    assert_eq!(calls(), 2);

    // Offline. The last good sample stays, marked, with its own time.
    let good = b.shown(Codex);
    b.codex.fail(AdapterError::Offline);
    b.pass(5 * MINUTE);
    assert_eq!(calls(), 3);
    let view = b.view(Codex);
    let offline = Problem::Provider(AdapterError::Offline);
    assert_eq!(view.problem, Some(offline));
    let mut kept = view.snapshot.unwrap();
    assert_eq!(kept.observed_at, good.observed_at);
    assert!(meters(&mut kept).all(|m| m.freshness == Freshness::Stale(Missing::Offline)));
    let Field::Known(pool) = kept.pools.clone() else {
        panic!()
    };
    assert_eq!(pool.len(), 2);
    // 5, 10, 20, 40 minutes, then an hour every time.
    for (minutes, total) in [(5, 4), (10, 5), (20, 6), (40, 7), (60, 8), (60, 9)] {
        b.pass(minutes * MINUTE - 5);
        assert_eq!(calls(), total - 1, "before {minutes}");
        b.pass(5);
        assert_eq!(calls(), total, "after {minutes}");
    }

    // The computer slept: read at once, and count from the start again.
    b.sleep(3 * 60 * MINUTE);
    b.pass(5);
    assert_eq!(calls(), 10);
    b.pass(5 * MINUTE);
    assert_eq!(calls(), 11);

    // A retry instruction also holds back the user, a resume and preflight.
    let wait = Duration::from_secs(30 * MINUTE);
    b.codex.fail(AdapterError::Throttled {
        retry_after: Some(wait),
    });
    b.refresh(Codex);
    assert_eq!(calls(), 12);
    let pool = snapshot("multi_pool").confirmed_pool(0).unwrap();
    b.pass(29 * MINUTE);
    b.sleep(60 * MINUTE);
    b.pass(5);
    assert!(b.refresher.refresh(Codex).is_none());
    assert!(
        b.refresher
            .check(Codex, || -> ((), _) { panic!() })
            .is_err()
    );
    let early = b.refresher.preflight(Codex, pool, wait);
    assert_eq!(early, Err(NotReady::TooEarly));
    assert_eq!(calls(), 12);

    // Recovery brings back fresh data and the usual pace.
    b.codex.show(far(&b));
    b.pass(MINUTE);
    assert_eq!(calls(), 13);
    assert_eq!(b.view(Codex).problem, None);
    assert_eq!(b.freshness(Codex), vec![Freshness::Fresh; 3]);
    b.pass(5 * MINUTE);
    assert_eq!(calls(), 14);
}

#[test]
fn nothing_periodic_runs_for_hidden_passive_or_disabled_sources() {
    let b = bench();
    b.on(Codex);
    b.on(ClaudeCode);
    b.pass(20 * MINUTE);
    assert_eq!((b.codex.calls(), b.claude.calls()), (5, 1));
    // Nothing runs while the window is hidden, not even after a sleep.
    for _ in 0..240 {
        b.sleep(5);
        b.clock.advance_timer(Duration::from_secs(5));
        assert!(b.refresher.tick(false).is_empty());
    }
    b.sleep(60 * MINUTE);
    assert!(b.refresher.tick(false).is_empty());
    assert_eq!(b.codex.calls(), 5);
    // Back in view, everything is read once.
    b.pass(5);
    assert_eq!((b.codex.calls(), b.claude.calls()), (6, 2));

    assert!(b.refresher.switch(Codex, false).is_none());
    b.pass(20 * MINUTE);
    b.sleep(60 * MINUTE);
    b.pass(5);
    assert_eq!(b.codex.calls(), 6);
    assert!(b.refresher.refresh(Codex).is_none());
    let all = b.refresher.subscriptions().subscriptions;
    assert_eq!(all.len(), 1);
    // Never switched on.
    assert_eq!(b.open_code.calls(), 0);
}

#[test]
fn a_passive_source_keeps_its_true_age() {
    let b = bench();
    b.claude.show(measured(unresolved(0x40), START));
    b.on(ClaudeCode);
    assert_eq!(b.freshness(ClaudeCode), vec![Freshness::Fresh; 2]);
    b.pass(59 * MINUTE);
    assert_eq!(b.freshness(ClaudeCode), vec![Freshness::Fresh; 2]);
    b.pass(2 * MINUTE);
    b.refresh(ClaudeCode);
    assert_eq!(b.claude.calls(), 2);
    let old = Freshness::Stale(Missing::NotReported);
    assert_eq!(b.freshness(ClaudeCode), vec![old; 2]);
    let mut shown = b.shown(ClaudeCode);
    let start = Field::Known(instant(START));
    assert!(meters(&mut shown).all(|meter| meter.observed_at == start));
    assert!(b.view(ClaudeCode).passive);
    // Past its reset, or measured in the future, a limit is not current either.
    b.claude.show(unresolved(0x40));
    b.clock.set_wall(instant("2026-01-01T05:00:00Z"));
    b.refresh(ClaudeCode);
    let expired = Freshness::Stale(Missing::Expired);
    assert_eq!(b.freshness(ClaudeCode)[0], expired);
    b.clock.set_wall(instant("2025-12-31T23:00:00Z"));
    let early = Freshness::Stale(Missing::Unverified);
    assert_eq!(b.freshness(ClaudeCode), vec![early; 2]);
}

#[test]
fn signing_out_during_a_refresh_discards_the_old_result() {
    let b = bench();
    b.on(Codex);
    let old = snapshot("multi_pool").confirmed_pool(0).unwrap();
    b.store(|s| s.save_schedule(old, &schedule(), Some("hello")))
        .unwrap();
    let samples = b.store(|s| s.recent(old, 100)).unwrap().len();

    // The old answer is on its way when the user signs out and checks.
    let late = measured(snapshot("multi_pool"), "2026-01-01T00:01:00Z");
    b.clock.set_wall(instant("2026-01-01T00:01:00Z"));
    b.codex.show(late);
    b.codex.close();
    let pending = b.refresher.refresh(Codex).unwrap();
    b.codex.hangs();
    let result = Inspection {
        snapshot: signed_out(),
        problem: None,
    };
    b.refresher.check(Codex, || ((), Ok(result))).unwrap();
    assert_eq!(b.shown(Codex), signed_out());
    let revision = b.refresher.subscriptions().revision;
    b.codex.open();
    pending.wait();
    // The superseded call ends on its own time.
    b.codex.show(signed_out());
    b.refresh(Codex);
    assert_eq!(b.shown(Codex), signed_out());
    assert_eq!(b.refresher.subscriptions().revision, revision + 1);
    assert_eq!(b.store(|s| s.recent(old, 100)).unwrap().len(), samples);

    // Another account has nothing scheduled, and the old pool is not ready.
    b.codex
        .show(measured(other_account(), "2026-01-01T00:01:00Z"));
    b.refresh(Codex);
    let new = other_account().confirmed_pool(0).unwrap();
    assert_eq!(b.shown(Codex).confirmed_pool(0), Some(new));
    assert_eq!(b.store(|s| s.schedule(new)).unwrap(), None);
    assert_eq!(b.store(|s| s.message(new)).unwrap(), None);
    let hour = Duration::from_secs(60 * MINUTE);
    let gone = b.refresher.preflight(Codex, old, hour);
    assert_eq!(gone, Err(NotReady::OtherPool));
    assert!(b.refresher.preflight(Codex, new, hour).is_ok());
}

#[test]
fn an_account_change_seen_by_the_provider_drops_the_old_data_first() {
    let b = bench();
    b.on(Codex);
    let before = b.events().len();
    b.codex.show(other_account());
    b.refresh(Codex);
    let events = &b.events()[before..];
    assert_eq!(events.len(), 2);
    let between = &events[0].subscriptions[0];
    assert_eq!(between.snapshot, None);
    let changed = Problem::Provider(AdapterError::AccountChanged);
    assert_eq!(between.problem, Some(changed));
    assert_eq!(events[1].subscriptions[0].snapshot, Some(other_account()));
    assert_eq!(events[1].subscriptions[0].problem, None);
}

#[test]
fn missing_fields_never_take_over_an_older_balance() {
    let b = bench();
    b.on(Codex);
    let pool = snapshot("multi_pool").confirmed_pool(0).unwrap();
    let hour = Duration::from_secs(60 * MINUTE);
    assert!(b.refresher.preflight(Codex, pool, hour).is_ok());
    for case in ["missing_usage", "unknown_plan"] {
        b.codex.show(snapshot(case));
        b.refresh(Codex);
        let view = b.view(Codex);
        assert_eq!(view.snapshot, Some(snapshot(case)), "{case}");
        assert_eq!(view.problem, None);
        assert!(b.refresher.preflight(Codex, pool, hour).is_err(), "{case}");
    }
    // Signed in, and the limits failed: that is not an answer without limits.
    b.codex.show(snapshot("multi_pool"));
    b.refresh(Codex);
    let read = |snapshot| {
        let problem = Some(AdapterError::Timeout);
        ((), Ok(Inspection { snapshot, problem }))
    };
    b.refresher
        .check(Codex, || read(snapshot("unknown_plan")))
        .unwrap();
    let view = b.view(Codex);
    let timeout = Problem::Provider(AdapterError::Timeout);
    assert_eq!(view.problem, Some(timeout));
    let stale = Freshness::Stale(Missing::NotReported);
    assert_eq!(b.freshness(Codex), vec![stale; 3]);
    // For another account the old limits do not stay.
    let mut other = other_account();
    other.pools = Field::Missing(Missing::NotReported);
    b.refresher.check(Codex, || read(other.clone())).unwrap();
    assert_eq!(b.shown(Codex), other);
}

/// Codex names no account when its limits fail, so only the label and the plan
/// can show that somebody else signed in.
#[test]
fn an_account_switch_does_not_hide_behind_failed_limits() {
    let problem = Some(AdapterError::Timeout);
    let unnamed = |label: &str, plan: &str| {
        let mut unnamed = snapshot("multi_pool");
        unnamed.account = Field::Missing(Missing::NotReported);
        unnamed.pools = Field::Missing(Missing::NotReported);
        unnamed.label = Field::Known(label.into());
        unnamed.plan = Field::Known(plan.into());
        unnamed
    };
    let mut last = snapshot("multi_pool");
    last.label = Field::Known("A".into());
    last.plan = Field::Known("plus".into());
    let mut last_unnamed = last.clone();
    last_unnamed.account = Field::Missing(Missing::NotReported);
    for pool in pools(&mut last_unnamed) {
        pool.identity = Identity::Unresolved;
    }

    type Read = fn(&Bench, Snapshot);
    let asked: Read = |b, _| b.refresh(Codex);
    let periodic: Read = |b, _| b.pass(5 * MINUTE);
    let checked: Read = |b, snapshot| {
        let problem = Some(AdapterError::Timeout);
        let read = || ((), Ok(Inspection { snapshot, problem }));
        b.refresher.check(Codex, read).unwrap()
    };
    for (path, read) in [("asked", asked), ("periodic", periodic), ("check", checked)] {
        for last in [&last, &last_unnamed] {
            let after = |new: &Snapshot| {
                let b = bench();
                b.codex.show(last.clone());
                b.on(Codex);
                b.codex.answer(|fake| {
                    fake.snapshot = new.clone();
                    fake.problem = problem;
                });
                read(&b, new.clone());
                let view = b.view(Codex);
                assert_eq!(view.problem, problem.map(Problem::Provider), "{path}");
                view.snapshot.unwrap()
            };
            for other in [unnamed("B", "plus"), unnamed("A", "pro")] {
                assert_eq!(after(&other), other, "{path}");
            }
            // Nothing speaks against the same account, also not a missing name.
            let mut silent = unnamed("A", "plus");
            silent.label = Field::Missing(Missing::NotReported);
            for same in [unnamed("A", "plus"), silent] {
                let mut kept = after(&same);
                assert_eq!(kept.label, last.label, "{path}");
                assert_eq!(kept.account, last.account, "{path}");
                let stale = |m: &mut Meter| matches!(m.freshness, Freshness::Stale(_));
                assert_eq!(meters(&mut kept).count(), 3, "{path}");
                assert!(meters(&mut kept).all(stale), "{path}");
            }
        }
    }
}

#[test]
fn an_older_result_never_replaces_a_newer_one() {
    let b = bench();
    b.on(Codex);
    b.codex.show(snapshot("weekly_only"));
    b.codex.close();
    let slow = b.refresher.refresh(Codex).unwrap();
    b.codex.hangs();
    // Switching off and on again starts a new call and gives up the slow one.
    b.refresher.switch(Codex, false);
    b.codex.show(snapshot("no_reset"));
    let new = b.refresher.switch(Codex, true).unwrap();
    b.codex.hangs();
    b.codex.open();
    new.wait();
    slow.wait();
    assert_eq!(b.shown(Codex), snapshot("no_reset"));
    let slow_answer = snapshot("weekly_only");
    let events = b.events();
    let shown = |e: &Subscriptions| e.subscriptions.first().and_then(|s| s.snapshot.clone());
    assert!(
        events
            .iter()
            .all(|e| shown(e).as_ref() != Some(&slow_answer))
    );
    assert!(events.windows(2).all(|w| w[0].revision < w[1].revision));
}

#[test]
fn a_start_does_not_queue_behind_slow_readings() {
    let b = bench();
    b.on(OpenCode);
    let pool = b.shown(OpenCode).confirmed_pool(0).unwrap();
    let mut slow = Vec::new();
    for (provider, gated) in [(Codex, &b.codex), (ClaudeCode, &b.claude)] {
        gated.close();
        slow.push(b.refresher.switch(provider, true).unwrap());
        gated.hangs();
    }
    // Already in the queue, or asked for by the start itself.
    let queued = b.refresher.refresh(OpenCode).unwrap();
    for _ in 0..2 {
        let calls = b.open_code.calls();
        let read = b
            .refresher
            .preflight(OpenCode, pool, Duration::from_secs(MINUTE));
        assert!(read.is_ok());
        assert_eq!(b.open_code.calls(), calls + 1);
    }
    queued.wait();
    b.codex.open();
    b.claude.open();
    slow.into_iter().for_each(Pending::wait);
}

#[test]
fn preflight_reads_again_and_wants_recent_limits() {
    let b = bench();
    let pool = snapshot("multi_pool").confirmed_pool(0).unwrap();
    let minute = Duration::from_secs(MINUTE);
    let ask = || b.refresher.preflight(Codex, pool, minute);
    assert_eq!(ask(), Err(NotReady::Off));
    b.on(Codex);
    let calls = b.codex.calls();
    assert_eq!(ask().unwrap(), snapshot("multi_pool"));
    assert_eq!(b.codex.calls(), calls + 1);
    // The provider still answers, with limits from two minutes ago.
    b.sleep(2 * MINUTE);
    assert_eq!(b.freshness(Codex), vec![Freshness::Fresh; 3]);
    assert_eq!(ask(), Err(NotReady::NoRecentLimits));
    b.codex.fail(AdapterError::Timeout);
    let timeout = Problem::Provider(AdapterError::Timeout);
    assert_eq!(ask(), Err(NotReady::Failed(timeout)));
}

#[test]
fn preflight_accepts_a_limit_that_does_not_exist_but_not_an_unknown_one() {
    let b = bench();
    let pool = snapshot("multi_pool").confirmed_pool(0).unwrap();
    b.on(Codex);
    let weekly = |reason| {
        let mut next = snapshot("multi_pool");
        let Field::Known(meters) = &mut pools(&mut next)[0].meters else {
            panic!()
        };
        meters[1].reading = Field::Missing(reason);
        b.codex.show(next);
        let minute = Duration::from_secs(MINUTE);
        b.refresher.preflight(Codex, pool, minute)
    };
    assert!(weekly(Missing::NotApplicable).is_ok());
    assert_eq!(weekly(Missing::NotReported), Err(NotReady::NoRecentLimits));
}

#[test]
fn an_unresolved_allowance_waits_for_the_user_and_for_new_consent() {
    let b = bench();
    let link = |allowance, to| {
        b.refresher
            .link(ClaudeCode, AllowanceId(uuid(allowance)), to)
    };
    let schedule_of = |pool| b.store(|s| s.schedule(pool)).unwrap();
    b.on(ClaudeCode);
    let held = b.view(ClaudeCode).held;
    assert_eq!(held[0].allowance, AllowanceId(uuid(0x40)));
    assert!(held[0].possible_duplicates.is_empty());
    assert_eq!(link(0x99, None), Err(NotLinked::NotPossible));

    let first = link(0x40, None).unwrap();
    assert!(b.view(ClaudeCode).held.is_empty());
    let shown = b.shown(ClaudeCode);
    assert_eq!(shown.confirmed_pool(0), Some(first));
    let Field::Known(pools) = &shown.pools else {
        panic!()
    };
    assert_eq!(pools[0].identity, Identity::UserLinked);
    assert_eq!(b.store(|s| s.recent(first, 9)).unwrap().len(), 2);
    b.store(|s| s.save_schedule(first, &schedule(), Some("hello")))
        .unwrap();
    // The link holds for later readings and keeps the user's consent.
    b.refresh(ClaudeCode);
    assert_eq!(b.shown(ClaudeCode).confirmed_pool(0), Some(first));
    assert!(schedule_of(first).is_some());
    // The same sample is stored once.
    assert_eq!(b.store(|s| s.recent(first, 9)).unwrap().len(), 2);

    // After a new sign-in it could be the same subscription or another one.
    b.claude.show(unresolved(0x41));
    b.refresh(ClaudeCode);
    let held = b.view(ClaudeCode).held;
    assert_eq!(held[0].possible_duplicates, vec![first]);
    assert_eq!(b.shown(ClaudeCode).confirmed_pool(0), None);
    let hour = Duration::from_secs(60 * MINUTE);
    let gone = b.refresher.preflight(ClaudeCode, first, hour);
    assert_eq!(gone, Err(NotReady::OtherPool));

    // As a new one it starts empty.
    let second = link(0x41, None).unwrap();
    assert_ne!(second.account, first.account);
    assert_eq!(schedule_of(second), None);
    // As the known one it needs consent again, and no samples move.
    let before = b.store(|s| s.recent(second, 9)).unwrap();
    assert_eq!(link(0x41, Some(first)), Ok(first));
    assert_eq!(schedule_of(first), None);
    assert_eq!(b.store(|s| s.message(first)).unwrap(), None);
    assert_eq!(b.store(|s| s.recent(second, 9)).unwrap(), before);
    assert!(b.refresher.preflight(ClaudeCode, first, hour).is_ok());

    b.refresher
        .unlink(ClaudeCode, AllowanceId(uuid(0x41)))
        .unwrap();
    assert_eq!(b.shown(ClaudeCode).confirmed_pool(0), None);
    let made_up = PoolId {
        allowance: AllowanceId(uuid(0x77)),
        ..first
    };
    assert_eq!(link(0x41, Some(made_up)), Err(NotLinked::NotPossible));

    // A provider whose local ID survives an account change cannot be linked.
    let mut nameless = snapshot("multi_pool");
    nameless.account = Field::Missing(Missing::NotReported);
    self::pools(&mut nameless)[0].identity = Identity::Unresolved;
    let allowance = self::pools(&mut nameless)[0].allowance;
    b.codex.show(nameless);
    b.on(Codex);
    let refused = b.refresher.link(Codex, allowance, None);
    assert_eq!(refused, Err(NotLinked::NotPossible));
}

#[test]
fn a_result_is_shown_only_when_it_is_saved() {
    let b = bench();
    b.on(Codex);
    let store = std::mem::replace(&mut *b.ledger.lock().unwrap(), Err(Unavailable::Locked));
    b.codex.show(snapshot("weekly_only"));
    b.refresh(Codex);
    let view = b.view(Codex);
    assert_eq!(view.problem, Some(Problem::NotSaved));
    let Some(Field::Known(pools)) = view.snapshot.map(|s| s.pools) else {
        panic!()
    };
    assert_eq!(pools.len(), 2);
    let pool = snapshot("multi_pool").confirmed_pool(0).unwrap();
    let minute = Duration::from_secs(MINUTE);
    let refused = b.refresher.preflight(Codex, pool, minute);
    assert_eq!(refused, Err(NotReady::Failed(Problem::NotSaved)));
    // Another account's limits are gone at once, saved or not.
    b.codex.show(signed_out());
    b.refresh(Codex);
    assert_eq!(b.view(Codex).snapshot, None);

    *b.ledger.lock().unwrap() = store;
    b.codex.show(snapshot("weekly_only"));
    b.refresh(Codex);
    assert_eq!(b.view(Codex).problem, None);
    assert_eq!(b.shown(Codex), snapshot("weekly_only"));
    // The event follows the commit: another connection sees the samples.
    let other = Store::open(b.dir.path()).unwrap();
    assert!(!other.recent(pool, 9).unwrap().is_empty());
}

#[test]
fn a_failed_first_check_leaves_the_source_off() {
    let b = bench();
    let failed = || ("shown", Err(AdapterError::IncompatibleCli));
    assert_eq!(b.refresher.check(Codex, failed), Ok("shown"));
    assert!(b.refresher.subscriptions().subscriptions.is_empty());
    assert!(b.events().is_empty());
    // A panic does not leave the source busy.
    b.on(Codex);
    let refresher = b.refresher.clone();
    let crash = move || refresher.check(Codex, || -> ((), _) { panic!("test") });
    assert!(std::thread::spawn(crash).join().is_err());
    b.refresh(Codex);
    assert_eq!(b.view(Codex).problem, None);
}

/// The UI tests parse the same file.
#[test]
fn the_window_gets_the_documented_payload() {
    let b = bench();
    b.on(Codex);
    b.claude.show(unresolved(0x40));
    b.on(ClaudeCode);
    b.codex.fail(AdapterError::Throttled { retry_after: None });
    b.refresh(Codex);
    b.refresher
        .check(OpenCode, || {
            let problem = None;
            (
                (),
                Ok(Inspection {
                    snapshot: signed_out_open_code(),
                    problem,
                }),
            )
        })
        .unwrap();
    let mut sent = to_value(b.refresher.subscriptions()).unwrap();
    let last = to_value(b.events().last().unwrap()).unwrap();
    assert_eq!(sent, last);
    if std::env::var_os("MMS_WRITE_FIXTURE").is_some() {
        let text = serde_json::to_string_pretty(&sent).unwrap() + "\n";
        std::fs::write("../../fixtures/subscriptions-v1.json", text).unwrap();
    }
    let file = include_str!("../../../fixtures/subscriptions-v1.json");
    let expected: Value = serde_json::from_str(file).unwrap();
    assert_eq!(sent, expected);
    assert_eq!(sent["version"].take(), json!("v1"));
}

fn signed_out_open_code() -> Snapshot {
    let mut out = signed_out();
    out.installation.provider = OpenCode;
    out.installation.id = InstallationId(uuid(0x50));
    out
}

#[test]
fn a_provider_that_asks_for_a_pause_says_until_when() {
    let b = bench();
    let pause = Duration::from_secs(90);
    let retry_after = Some(pause);
    // Also the first check, which leaves the source off.
    let asked = || ("shown", Err(AdapterError::Throttled { retry_after }));
    assert_eq!(b.refresher.check(Codex, asked), Ok("shown"));
    let until = b.clock.now().after(pause);
    let early = || -> ((), _) { panic!("too early") };
    assert_eq!(b.refresher.check(Codex, early), Err(until));
    b.clock.advance_timer(Duration::from_secs(30));
    b.clock
        .set_wall(b.clock.now().after(Duration::from_secs(30)));
    assert_eq!(b.refresher.check(Codex, early), Err(until));
    b.clock.advance_timer(Duration::from_secs(60));
    let read = || ((), Ok(snapshot("multi_pool").into()));
    assert_eq!(b.refresher.check(Codex, read), Ok(()));
}

#[test]
fn a_first_check_that_still_runs_cannot_undo_a_disconnect() {
    let b = bench();
    let read = || {
        assert!(b.refresher.switch(Codex, false).is_none());
        ((), Ok(snapshot("multi_pool").into()))
    };
    b.refresher.check(Codex, read).unwrap();
    assert!(!b.refresher.is_on(Codex));
    assert!(b.refresher.subscriptions().subscriptions.is_empty());
}
