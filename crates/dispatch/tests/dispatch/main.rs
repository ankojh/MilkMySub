//! Fake CLIs and a fake clock. Nothing here waits for time to pass.
mod queue;
mod remind;
mod run;
mod schedules;
mod suggest;

use mms_dispatch::{Change, Dispatcher, Event, Host, Schedules, Setup, Sources};
use mms_domain::{adapter::*, testing::FakeClock, *};
use mms_refresh::{Ledger, Refresher};
use mms_scheduler::{
    ActiveMinutes, Start,
    decide::{Reason as Why, Reserve},
};
use mms_storage::{Reason, State, Store, Unavailable};
use serde_json::{Value, from_value, json, to_value};
use std::{
    num::NonZeroU16,
    path::Path,
    sync::{
        Arc, Barrier, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst},
        mpsc,
    },
    time::Duration,
};
use tempfile::TempDir;
use time::macros::date;

const CODEX: ProviderId = ProviderId::Codex;
const ALL: [ProviderId; 3] = [CODEX, ProviderId::ClaudeCode, ProviderId::OpenCode];
const SHORT: &str = "/pools/known/0/meters/known/0";
const WEEKLY: &str = "/pools/known/0/meters/known/1";
const MESSAGE: &str = "synthetic private words";

/// The window's tests read what is kept here, so that both sides agree on the
/// shape. Set `MMS_WRITE_FIXTURE` to write it after a change.
fn fixture(name: &str, value: &Value) {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures");
    let path = folder.join(name).with_extension("json");
    if std::env::var_os("MMS_WRITE_FIXTURE").is_some() {
        std::fs::write(&path, format!("{value}\n")).unwrap();
    }
    let kept = std::fs::read_to_string(&path).unwrap_or_default();
    let kept: Value = serde_json::from_str(&kept).unwrap_or_default();
    assert!(kept == *value, "run this test with MMS_WRITE_FIXTURE");
}

fn instant(text: &str) -> UtcInstant {
    text.to_owned().try_into().unwrap()
}

/// `06:00` on the workday, or a full time.
fn clock_time(text: &str) -> UtcInstant {
    match text.len() {
        5 => instant(&format!("2026-01-01T{text}:00Z")),
        _ => instant(text),
    }
}

/// Everything a start needs. Each `account` is a subscription of its own.
fn ready(provider: ProviderId, account: usize) -> Value {
    let mut all: Value =
        serde_json::from_str(include_str!("../../../../fixtures/snapshots-v1.json")).unwrap();
    let mut snapshot = all["multi_pool"].take();
    let mut set = |path: &str, value| *snapshot.pointer_mut(path).unwrap() = value;
    let usage = |used: f64, window| {
        json!({"usage": {"percentage": {"used": used, "native": {"missing": "not_reported"}}},
            "window": window})
    };
    set(&format!("{SHORT}/reading/known"), usage(0.0, "inactive"));
    set(&format!("{SHORT}/scope"), json!({"known": "account"}));
    set(
        &format!("{SHORT}/reset_at"),
        json!({"missing": "not_reported"}),
    );
    set(&format!("{WEEKLY}/reading/known"), usage(10.0, "active"));
    set("/installation/provider", to_value(provider).unwrap());
    let installation = ALL.iter().position(|p| *p == provider).unwrap();
    let id = |n: usize| json!(format!("00000000-0000-4000-9000-{n:012}"));
    set("/installation/id", id(installation));
    set("/account/known/billing_account", id(10 + account));
    snapshot
}

type Hook = Box<dyn Fn() + Send + Sync>;

/// A fake CLI that counts, and that can do something while it "runs".
pub struct Cli {
    answer: Mutex<Value>,
    clock: Arc<FakeClock>,
    error: Mutex<Option<AdapterError>>,
    receipt: Mutex<Outcome<Receipt>>,
    execute: bool,
    reads: AtomicUsize,
    /// Requests that went out.
    requests: AtomicUsize,
    /// The fake clock time for each request that reached the adapter.
    invoked_at: Mutex<Vec<UtcInstant>>,
    messages: Mutex<Vec<String>>,
    /// What a queued task gets back, and the texts that went out.
    answered: Mutex<Outcome<JobAnswer>>,
    jobs: Mutex<Vec<String>>,
    reading: Mutex<Option<Hook>>,
    sending: Mutex<Option<Hook>>,
    sent: Mutex<Option<Hook>>,
    ledger: Mutex<Option<Ledger>>,
}

impl Cli {
    fn new(provider: ProviderId, account: usize, clock: &Arc<FakeClock>) -> Arc<Self> {
        Arc::new(Self {
            answer: Mutex::new(ready(provider, account)),
            clock: clock.clone(),
            error: Mutex::default(),
            receipt: Mutex::new(Ok(Receipt::Accepted { reset_at: None })),
            execute: true,
            reads: AtomicUsize::new(0),
            requests: AtomicUsize::new(0),
            invoked_at: Mutex::default(),
            messages: Mutex::default(),
            answered: Mutex::new(Ok(JobAnswer::Text("synthetic answer".into()))),
            jobs: Mutex::default(),
            reading: Mutex::default(),
            sending: Mutex::default(),
            sent: Mutex::default(),
            ledger: Mutex::default(),
        })
    }
    fn set(&self, path: &str, value: Value) {
        *self.answer.lock().unwrap().pointer_mut(path).unwrap() = value;
    }
    fn snapshot(&self) -> Snapshot {
        let mut answer = self.answer.lock().unwrap().clone();
        let now = json!({"known": String::from(self.clock.now())});
        for path in ["", SHORT, WEEKLY, "/pools/known/1/meters/known/0"] {
            // A CLI that reports no limits has none to date.
            if let Some(at) = answer.pointer_mut(&format!("{path}/observed_at")) {
                *at = now.clone();
            }
        }
        from_value(answer).unwrap()
    }
    fn pool(&self) -> PoolId {
        self.snapshot().confirmed_pool(0).unwrap()
    }
    fn requests(&self) -> usize {
        self.requests.load(SeqCst)
    }
    fn reads(&self) -> usize {
        self.reads.load(SeqCst)
    }
    /// Would hang if the ledger were locked while a CLI runs.
    fn ledger_is_free(&self) {
        if let Some(ledger) = &*self.ledger.lock().unwrap() {
            drop(ledger.lock());
        }
    }
    fn read(&self) -> Outcome<Inspection> {
        self.reads.fetch_add(1, SeqCst);
        self.ledger_is_free();
        call(&self.reading);
        match *self.error.lock().unwrap() {
            Some(error) => Err(error),
            None => Ok(self.snapshot().into()),
        }
    }
}

fn call(hook: &Mutex<Option<Hook>>) {
    // Only once, so that a hook never meets itself.
    let hook = hook.lock().unwrap().take();
    if let Some(hook) = hook {
        hook();
    }
}

fn hook(at: &Mutex<Option<Hook>>, hook: impl Fn() + Send + Sync + 'static) {
    *at.lock().unwrap() = Some(Box::new(hook));
}

impl Adapter for Cli {
    fn capabilities(&self) -> Capabilities {
        Capabilities {
            discover: true,
            inspect: true,
            refresh: true,
            execute: self.execute,
            link: false,
        }
    }
    fn discover(&self) -> Outcome<Vec<Installation>> {
        Ok(vec![self.snapshot().installation])
    }
    fn inspect(&self, _: InstallationId) -> Outcome<Inspection> {
        self.read()
    }
    fn refresh(&self, _: InstallationId, _: AccountRef) -> Outcome<Inspection> {
        self.read()
    }
    fn execute(&self, request: Request<'_>) -> Outcome<Receipt> {
        self.ledger_is_free();
        call(&self.sending);
        let late = self.clock.now().value() >= request.until.value();
        if late || (request.cancelled)() {
            return Err(AdapterError::Cancelled);
        }
        assert_eq!(request.pool, self.pool());
        let receipt = (*self.receipt.lock().unwrap())?;
        self.requests.fetch_add(1, SeqCst);
        self.invoked_at.lock().unwrap().push(self.clock.now());
        self.messages.lock().unwrap().push(request.message.into());
        call(&self.sent);
        Ok(receipt)
    }
    fn run_job(&self, request: Request<'_>) -> Outcome<JobAnswer> {
        self.ledger_is_free();
        call(&self.sending);
        let stopped = || {
            let late = self.clock.now().value() >= request.until.value();
            late || (request.cancelled)()
        };
        if stopped() {
            return Err(AdapterError::Cancelled);
        }
        assert_eq!(request.pool, self.pool());
        let answered = self.answered.lock().unwrap().clone()?;
        self.jobs.lock().unwrap().push(request.message.into());
        call(&self.sent);
        // A CLI that is stopped now has sent something already.
        Ok(if stopped() {
            JobAnswer::Uncertain
        } else {
            answered
        })
    }
}

type Ask<T> = Arc<Mutex<Box<dyn FnMut() -> T + Send>>>;

/// One running app.
pub struct App {
    clock: Arc<FakeClock>,
    ledger: Ledger,
    refresher: Arc<Refresher>,
    dispatcher: Arc<Dispatcher>,
    setups: Arc<Mutex<Vec<Setup>>>,
    schedules: Arc<Schedules>,
    /// Whether the loop plans `schedules`, as in the real app, not `setups`.
    saved: Arc<AtomicBool>,
    zone: Arc<Mutex<Option<String>>>,
    paused: Ask<Option<bool>>,
    events: Arc<Mutex<Vec<Event>>>,
}

fn setup(cli: &Cli) -> Setup {
    let snapshot = cli.snapshot();
    Setup {
        provider: snapshot.installation.provider,
        pool: snapshot.confirmed_pool(0).unwrap(),
        schedule: Schedule {
            revision: 1,
            zone: "UTC".into(),
            weekdays: 0b111_1111,
            start_minute: 9 * 60,
            end_minute: 17 * 60,
        },
        breaks: vec![],
        days_off: vec![],
        start: Start::Manual { minute: 6 * 60 },
        active_minutes: NonZeroU16::new(120).map(ActiveMinutes),
        reserve: Reserve::new(10).unwrap(),
    }
}

/// Opens the app on `dir` with these CLIs connected. Schedules that the
/// database has already are kept.
fn app_with(
    dir: &Path,
    clock: &Arc<FakeClock>,
    clis: &[&Arc<Cli>],
    permission: fn(ProviderId) -> Permission,
) -> App {
    let store = Store::open(dir).unwrap();
    let ledger: Ledger = Arc::new(Mutex::new(Ok(store)));
    let adapters: Vec<(ProviderId, Arc<dyn Adapter>)> = clis
        .iter()
        .map(|cli| {
            *cli.ledger.lock().unwrap() = Some(ledger.clone());
            let provider = cli.snapshot().installation.provider;
            (provider, (*cli).clone() as Arc<dyn Adapter>)
        })
        .collect();
    let refresher = Refresher::new(adapters.clone(), ledger.clone(), clock.clone(), |_| ());
    for (provider, _) in &adapters {
        refresher.switch(*provider, true).unwrap().wait();
    }
    let setups: Vec<_> = clis.iter().map(|cli| setup(cli)).collect();
    {
        let mut ledger = ledger.lock().unwrap();
        let store = ledger.as_mut().unwrap();
        let mut preferences = store.preferences().unwrap();
        preferences.scheduling = true;
        store.set_preferences(&preferences).unwrap();
        for setup in &setups {
            if store.schedule(setup.pool).unwrap().is_none() {
                let saved = store.save_schedule(setup.pool, &setup.schedule, Some(MESSAGE));
                saved.unwrap();
            }
        }
    }
    let setups = Arc::new(Mutex::new(setups));
    let zone = Arc::new(Mutex::new(Some("UTC".to_owned())));
    let paused: Ask<_> = Arc::new(Mutex::new(Box::new(|| Some(false))));
    let events = Arc::new(Mutex::new(vec![]));
    let evidence = |_, _: Option<&str>| StartEvidence::Verified;
    let schedules = Arc::new(Schedules::new(Sources {
        refresher: refresher.clone(),
        adapters: adapters.clone(),
        ledger: ledger.clone(),
        clock: clock.clone(),
        paused: Box::new({
            let paused = paused.clone();
            move || (paused.lock().unwrap())()
        }),
        zone: Box::new({
            let zone = zone.clone();
            move || zone.lock().unwrap().clone()
        }),
        permission,
        evidence,
    }));
    let saved = Arc::new(AtomicBool::new(false));
    let dispatcher = Dispatcher::new(Host {
        refresher: refresher.clone(),
        adapters,
        ledger: ledger.clone(),
        clock: clock.clone(),
        plans: Box::new({
            let (setups, schedules, saved) = (setups.clone(), schedules.clone(), saved.clone());
            move |_, _| match saved.load(SeqCst) {
                true => schedules.plans(),
                false => setups.lock().unwrap().clone(),
            }
        }),
        paused: Box::new({
            let paused = paused.clone();
            move || (paused.lock().unwrap())()
        }),
        zone: Box::new({
            let zone = zone.clone();
            move || zone.lock().unwrap().clone()
        }),
        permission,
        evidence,
        publish: Box::new({
            let events = events.clone();
            move |event| events.lock().unwrap().push(event)
        }),
    });
    App {
        clock: clock.clone(),
        ledger,
        refresher,
        dispatcher,
        setups,
        schedules,
        saved,
        zone,
        paused,
        events,
    }
}

fn app(dir: &Path, clock: &Arc<FakeClock>, clis: &[&Arc<Cli>]) -> App {
    app_with(dir, clock, clis, Permission::fake)
}

impl App {
    /// Looks at the clock, as the loop does, until nothing more comes of it.
    fn tick(&self) {
        let mut before = None;
        while before != Some(self.changes().len()) {
            before = Some(self.changes().len());
            self.dispatcher.tick();
            self.dispatcher.settle();
        }
    }
    /// The computer was awake until `time`.
    fn at(&self, time: &str) -> &Self {
        let time = clock_time(time);
        let passed = time.value() - self.clock.now().value();
        self.clock.advance_timer(passed.try_into().unwrap());
        self.clock.set_wall(time);
        self.tick();
        self
    }
    /// The timer stood still until `time`.
    fn slept_until(&self, time: &str) -> &Self {
        self.clock.set_wall(clock_time(time));
        self.tick();
        self
    }
    fn store<T>(&self, work: impl FnOnce(&mut Store) -> T) -> T {
        work(self.ledger.lock().unwrap().as_mut().unwrap())
    }
    /// Every state of every attempt for the workday.
    fn history(&self, pool: PoolId) -> Vec<Vec<(State, Reason)>> {
        self.store(|store| {
            let attempts = store.attempts(pool, date!(2026 - 01 - 01)).unwrap();
            let history = |id| store.history(id).unwrap();
            attempts
                .into_iter()
                .map(|id| history(id).iter().map(|t| (t.state, t.reason)).collect())
                .collect()
        })
    }
    /// How the only attempt ended.
    fn outcome(&self, pool: PoolId) -> (State, Reason) {
        let history = self.history(pool);
        assert_eq!(history.len(), 1, "{history:?}");
        *history[0].last().unwrap()
    }
    fn changes(&self) -> Vec<Change> {
        let events = self.events.lock().unwrap();
        events.iter().map(|event| event.change.clone()).collect()
    }
    fn blocked(&self) -> Vec<Why> {
        let mut blocked = self
            .changes()
            .into_iter()
            .filter_map(|change| match change {
                Change::Blocked(blocked) => Some(blocked.reasons),
                _ => None,
            });
        blocked.next_back().unwrap_or_default()
    }
    fn pause(&self) {
        *self.paused.lock().unwrap() = Box::new(|| Some(true));
    }
}

struct Bench {
    dir: TempDir,
    clock: Arc<FakeClock>,
    codex: Arc<Cli>,
    app: App,
}

/// The app at 05:50, with a start planned for 06:00 and work from 09:00.
fn bench() -> Bench {
    let dir = tempfile::tempdir().unwrap();
    let clock = Arc::new(FakeClock::new(clock_time("05:50")));
    let codex = Cli::new(CODEX, 0, &clock);
    let app = app(dir.path(), &clock, &[&codex]);
    app.tick();
    Bench {
        dir,
        clock,
        codex,
        app,
    }
}

impl Bench {
    fn outcome(&self) -> (State, Reason) {
        self.app.outcome(self.codex.pool())
    }
    fn history(&self) -> Vec<Vec<(State, Reason)>> {
        self.app.history(self.codex.pool())
    }
    fn sql(&self, sql: &str) {
        let db = rusqlite::Connection::open(self.dir.path().join(DATABASE)).unwrap();
        db.execute_batch(sql).unwrap();
    }
}

const DATABASE: &str = "storage/usage.sqlite3";
const SENT: (State, Reason) = (State::Accepted, Reason::ProviderAccepted);

#[test]
fn sends_once_at_the_planned_time() {
    let bench = bench();
    let start = Some(clock_time("06:00"));
    assert!(bench.app.changes().contains(&Change::Planned { start }));
    bench.app.at("05:59");
    assert_eq!((bench.codex.requests(), bench.history().len()), (0, 0));

    let reset_at = Some(clock_time("11:00"));
    *bench.codex.receipt.lock().unwrap() = Ok(Receipt::Accepted { reset_at });
    bench.app.at("06:00").at("06:01").at("06:09").at("08:00");
    assert_eq!(bench.codex.requests(), 1);
    assert_eq!(*bench.codex.messages.lock().unwrap(), [MESSAGE]);
    let states = [
        (State::Claimed, Reason::Reserved),
        (State::Dispatching, Reason::Approved),
        SENT,
    ];
    assert_eq!(bench.history(), [states]);
    let id = bench.app.store(|store| {
        let day = date!(2026 - 01 - 01);
        store.attempts(bench.codex.pool(), day).unwrap()[0]
    });
    let confirmed = bench.app.store(|store| store.confirmed_reset(id).unwrap());
    assert_eq!(confirmed, reset_at);

    // The next workday has its own start.
    bench.app.at("2026-01-02T06:00:00Z");
    assert_eq!(bench.codex.requests(), 2);

    // Events never hold the message, a label or an account.
    let events = serde_json::to_string(&*bench.app.events.lock().unwrap()).unwrap();
    assert!(!events.contains("private") && !events.contains("Example"));
}

/// The loop itself, on its own thread, woken and stopped.
#[test]
fn the_loop_wakes_and_stops() {
    let bench = bench();
    let (sent, wait) = mpsc::channel();
    let sent = Mutex::new(sent);
    hook(&bench.codex.sent, move || {
        sent.lock().unwrap().send(()).unwrap()
    });
    bench.app.dispatcher.start().unwrap();
    bench.clock.set_wall(clock_time("06:00"));
    bench.app.dispatcher.wake();
    wait.recv_timeout(Duration::from_secs(10)).unwrap();
    bench.app.dispatcher.stop();
    bench.app.dispatcher.settle();
    bench.app.at("2026-01-02T06:00:00Z");
    assert_eq!(bench.codex.requests(), 1);
}

#[test]
fn a_paused_loop_waits_without_reads_then_wakes_and_stops() {
    let bench = bench();
    bench.app.pause();
    let reads = bench.codex.reads();
    let (sent, wait) = mpsc::channel();
    let sent = Mutex::new(sent);
    hook(&bench.codex.sent, move || {
        sent.lock().unwrap().send(()).unwrap()
    });
    bench.app.dispatcher.start().unwrap();
    assert!(wait.recv_timeout(Duration::from_millis(100)).is_err());
    assert_eq!((bench.codex.reads(), bench.codex.requests()), (reads, 0));

    *bench.app.paused.lock().unwrap() = Box::new(|| Some(false));
    bench.clock.set_wall(clock_time("06:00"));
    bench.app.dispatcher.wake();
    wait.recv_timeout(Duration::from_secs(10)).unwrap();
    bench.app.dispatcher.stop();
    bench.app.dispatcher.settle();
    assert_eq!(bench.codex.requests(), 1);
}

#[test]
fn without_permission_nothing_is_claimed_or_called() {
    let clock = Arc::new(FakeClock::new(clock_time("05:50")));
    let dir = tempfile::tempdir().unwrap();
    let codex = Cli::new(CODEX, 0, &clock);
    let app = app_with(dir.path(), &clock, &[&codex], Permission::of);
    let reads = codex.reads();
    app.tick();
    app.at("06:00").at("06:05").at("06:20");
    assert_eq!((codex.reads(), codex.requests()), (reads, 0));
    assert!(app.history(codex.pool()).is_empty());
    let changes = app.changes();
    let blocked = changes.iter().find_map(|change| match change {
        Change::Blocked(blocked) => Some(blocked),
        _ => None,
    });
    assert!(blocked.unwrap().permission.is_some());
}

/// Box 1.
#[test]
fn two_loops_and_two_aliases_send_once_and_another_pool_still_runs() {
    for _ in 0..10 {
        let dir = tempfile::tempdir().unwrap();
        let clock = Arc::new(FakeClock::new(clock_time("05:50")));
        // Two apps on one database. In each, two CLIs use one account and the
        // third has its own.
        let apps = [0, 1].map(|_| {
            let clis = [0, 0, 1].iter().zip(ALL);
            let clis: Vec<_> = clis.map(|(a, p)| Cli::new(p, *a, &clock)).collect();
            let app = app(dir.path(), &clock, &clis.iter().collect::<Vec<_>>());
            app.tick();
            (app, clis)
        });
        assert_eq!(apps[0].1[0].pool(), apps[0].1[1].pool());
        clock.set_wall(clock_time("06:00"));
        let barrier = Barrier::new(2);
        std::thread::scope(|scope| {
            for (app, _) in &apps {
                let barrier = &barrier;
                scope.spawn(move || {
                    barrier.wait();
                    app.tick();
                    app.tick();
                });
            }
        });
        let sent = |cli: usize| apps.iter().map(|(_, c)| c[cli].requests()).sum::<usize>();
        assert_eq!((sent(0) + sent(1), sent(2)), (1, 1));
    }
}

/// Box 2.
#[test]
fn a_late_wake_is_checked_again_or_skipped() {
    let late = bench();
    let reads = late.codex.reads();
    late.app.slept_until("06:05");
    assert_eq!(late.codex.requests(), 1);
    assert!(late.codex.reads() > reads, "read again before it was sent");

    for time in ["06:10", "06:11", "2026-01-02T05:00:00Z"] {
        let late = bench();
        let reads = late.codex.reads();
        late.app.slept_until(time);
        late.app.tick();
        assert_eq!((late.codex.requests(), late.codex.reads()), (0, reads));
        assert_eq!(late.app.blocked(), [Why::DeadlineMissed], "{time}");
    }
}

#[test]
fn an_older_day_is_never_caught_up() {
    let bench = bench();
    bench.app.slept_until("2026-01-02T08:00:00Z");
    assert_eq!(bench.codex.requests(), 0);
    bench.app.slept_until("2026-01-03T06:00:00Z");
    assert_eq!(bench.codex.requests(), 1);
    assert!(bench.history().is_empty(), "nothing for the first day");
}

/// A restart: the same database, everything else new.
fn restarted(database: &Path, bench: &Bench, time: &str) -> (App, Arc<Cli>) {
    bench.clock.set_wall(clock_time(time));
    let codex = Cli::new(CODEX, 0, &bench.clock);
    let app = app(database, &bench.clock, &[&codex]);
    app.tick();
    (app, codex)
}

/// Box 3. The database as it is at each step, opened by a new app.
#[test]
fn a_crash_at_any_step_never_sends_twice() {
    use State::*;
    let interrupted = |state| (state, Reason::Interrupted);
    let cases = [
        // During the reading, before the start of the CLI, and after its
        // answer but before that is saved.
        (0, interrupted(Skipped)),
        (1, interrupted(Uncertain)),
        (2, interrupted(Uncertain)),
    ];
    for (step, expected) in cases {
        let bench = bench();
        let copy = tempfile::tempdir().unwrap();
        let from = bench.dir.path().join(DATABASE);
        let to = copy.path().join(DATABASE);
        std::fs::create_dir(to.parent().unwrap()).unwrap();
        let at = [
            &bench.codex.reading,
            &bench.codex.sending,
            &bench.codex.sent,
        ];
        hook(at[step], move || {
            let db = rusqlite::Connection::open(&from).unwrap();
            db.execute("VACUUM INTO ?", [to.to_str().unwrap()]).unwrap();
        });
        bench.app.at("06:00");
        assert_eq!(bench.codex.requests(), 1);

        let (app, codex) = restarted(copy.path(), &bench, "06:01");
        assert_eq!(app.outcome(codex.pool()), expected, "step {step}");
        app.at("06:02").at("06:09").at("06:30").at("08:00");
        assert_eq!(codex.requests(), 0, "step {step}");
    }

    // Before the claim nothing was reserved, so the start is still possible.
    let bench = bench();
    let (app, codex) = restarted(bench.dir.path(), &bench, "06:04");
    assert_eq!((codex.requests(), app.outcome(codex.pool())), (1, SENT));
    let (app, codex) = restarted(bench.dir.path(), &bench, "06:05");
    assert_eq!((codex.requests(), app.outcome(codex.pool())), (0, SENT));
}

/// Box 4. What changes while the provider is read.
#[test]
fn a_change_during_the_reading_stops_the_old_plan() {
    type Change = fn(&App, &Cli);
    let changes: [(&str, Change); 9] = [
        ("time zone", |app, _| {
            *app.zone.lock().unwrap() = Some("Asia/Tokyo".into());
        }),
        ("unknown time zone", |app, _| {
            *app.zone.lock().unwrap() = None;
        }),
        ("edited plan", |app, _| {
            app.setups.lock().unwrap()[0].start = Start::Manual { minute: 400 };
        }),
        ("edited schedule", |app, cli| {
            let mut schedule = setup(cli).schedule;
            schedule.revision = 2;
            let saved =
                app.store(|store| store.save_schedule(cli.pool(), &schedule, Some(MESSAGE)));
            saved.unwrap();
        }),
        ("pause", |app, _| app.pause()),
        ("saved pause", |app, _| {
            app.store(|store| {
                let mut preferences = store.preferences().unwrap();
                preferences.scheduling = false;
                store.set_preferences(&preferences).unwrap();
            });
        }),
        ("disconnect", |app, _| {
            app.refresher.switch(CODEX, false);
        }),
        ("manual session", |_, cli| {
            let used = json!({"usage": {"percentage": {"used": 3.0,
                "native": {"missing": "not_reported"}}}, "window": "active"});
            cli.set(&format!("{SHORT}/reading/known"), used);
            let reset = json!({"known": "2026-01-01T10:58:00Z"});
            cli.set(&format!("{SHORT}/reset_at"), reset);
        }),
        ("other account", |_, cli| {
            let id = json!("00000000-0000-4000-9000-000000000099");
            cli.set("/account/known/billing_account", id);
        }),
    ];
    for (name, change) in changes {
        let bench = Arc::new(bench());
        let pool = bench.codex.pool();
        let inside = Arc::downgrade(&bench);
        hook(&bench.codex.reading, move || {
            let bench = inside.upgrade().unwrap();
            change(&bench.app, &bench.codex);
        });
        bench.app.at("06:00").at("06:01").at("06:09").at("06:20");
        assert_eq!(bench.codex.requests(), 0, "{name}");
        let (state, reason) = bench.app.outcome(pool);
        assert_eq!(state, State::Skipped, "{name}: {reason:?}");
    }
}

/// The pause begins at each question the dispatcher asks, one run per question.
#[test]
fn a_pause_at_any_moment_before_the_send_stops_it() {
    let paused_from = |first: usize| {
        let bench = bench();
        let asked = Arc::new(AtomicUsize::new(0));
        let at_send = Arc::new(AtomicUsize::new(0));
        let count = asked.clone();
        *bench.app.paused.lock().unwrap() =
            Box::new(move || Some(count.fetch_add(1, SeqCst) >= first));
        let (from, to) = (asked.clone(), at_send.clone());
        hook(&bench.codex.sending, move || {
            to.store(from.load(SeqCst), SeqCst);
        });
        bench.app.at("06:00").at("06:05");
        (bench.codex.requests(), at_send.load(SeqCst))
    };
    let (requests, asked) = paused_from(usize::MAX);
    assert_eq!(requests, 1);
    // The question at index `asked` is the one of the CLI itself.
    assert!(asked > 3);
    for first in 0..=asked {
        assert_eq!(paused_from(first).0, 0, "paused from question {first}");
    }
}

#[test]
fn a_change_right_before_the_cli_starts_stops_it() {
    // Without a saved pause or edit being noticed by the app itself.
    let edits = [
        "UPDATE preferences SET scheduling=0",
        "UPDATE schedules SET revision=revision+1",
    ];
    for edit in edits {
        let bench = Arc::new(bench());
        let inside = Arc::downgrade(&bench);
        hook(&bench.codex.sending, move || {
            let bench = inside.upgrade().unwrap();
            bench.sql(edit);
            bench.clock.advance_timer(Duration::from_secs(1));
        });
        bench.app.at("06:00").at("06:05");
        assert_eq!(bench.codex.requests(), 0, "{edit}");
        assert_eq!(bench.outcome(), (State::Failed, Reason::NotSent));
    }
}

#[test]
fn a_failing_ledger_write_never_leads_to_a_second_send() {
    // The state that can't be saved, and the requests that go out.
    for (state, requests) in [("claimed", 0), ("dispatching", 0), ("accepted", 1)] {
        let bench = bench();
        bench.sql(&format!(
            "CREATE TRIGGER broken BEFORE INSERT ON transitions WHEN NEW.state='{state}'
             BEGIN SELECT RAISE(ABORT,'synthetic'); END"
        ));
        bench.app.at("06:00").at("06:01").at("06:05");
        assert_eq!(bench.codex.requests(), requests, "{state}");
        assert!(bench.app.changes().contains(&Change::StorageError));

        // Also when the ledger works again, and after a restart.
        bench.sql("DROP TRIGGER broken");
        if state != "claimed" {
            bench.app.at("06:06");
            let (app, codex) = restarted(bench.dir.path(), &bench, "06:07");
            app.at("06:08");
            let sent = bench.codex.requests() + codex.requests();
            assert_eq!(sent, requests, "{state}");
        }
        if state == "accepted" {
            let unknown = (State::Uncertain, Reason::Interrupted);
            assert_eq!(bench.outcome(), unknown);
        }
    }

    // A send that can't be closed as skipped stays claimed, and blocks.
    let bench = bench();
    bench.sql(
        "CREATE TRIGGER broken BEFORE INSERT ON transitions WHEN NEW.state!='claimed'
         BEGIN SELECT RAISE(ABORT,'synthetic'); END",
    );
    bench.app.at("06:00").at("06:05");
    assert_eq!(bench.codex.requests(), 0);
    assert_eq!(bench.outcome(), (State::Claimed, Reason::Reserved));
}

#[test]
fn nothing_starts_before_the_last_run_is_closed() {
    let bench = bench();
    let again = app(bench.dir.path(), &bench.clock, &[&bench.codex]);
    let store = std::mem::replace(
        &mut *again.ledger.lock().unwrap(),
        Err(Unavailable::DiskFull),
    );
    again.at("06:00").at("06:01");
    let errors = again.changes();
    assert_eq!(errors, [Change::StorageError], "said once");
    assert_eq!(bench.codex.requests(), 0);
    *again.ledger.lock().unwrap() = store;
    again.at("06:02");
    assert_eq!(bench.codex.requests(), 1);
}

#[test]
fn only_a_failed_reading_is_tried_again_and_only_until_the_deadline() {
    let bench = bench();
    *bench.codex.error.lock().unwrap() = Some(AdapterError::Offline);
    bench.app.at("06:00");
    let changes = bench.app.changes();
    let at = clock_time("06:00").after(Duration::from_secs(5));
    assert_eq!(changes.last(), Some(&Change::Retry { at }));
    assert_eq!(bench.history(), [[(State::Claimed, Reason::Reserved)]]);
    let reads = bench.codex.reads();
    bench.app.tick();
    assert_eq!(bench.codex.reads(), reads, "not before its pause is over");
    *bench.codex.error.lock().unwrap() = None;
    bench.app.at("06:01");
    assert_eq!((bench.codex.requests(), bench.outcome()), (1, SENT));

    // It never comes back.
    let bench = self::bench();
    *bench.codex.error.lock().unwrap() = Some(AdapterError::Offline);
    for minute in 0..15 {
        bench.app.at(&format!("06:{minute:02}"));
    }
    *bench.codex.error.lock().unwrap() = None;
    bench.app.at("06:20").at("08:00");
    assert_eq!(bench.codex.requests(), 0);
    assert_eq!(bench.outcome(), (State::Skipped, Reason::Expired));
}

#[test]
fn an_answer_is_never_followed_by_a_second_request() {
    use State::*;
    let cases = [
        (Ok(Receipt::Rejected), 1, (Failed, Reason::ProviderRejected)),
        (
            Ok(Receipt::Uncertain),
            1,
            (Uncertain, Reason::UnknownDelivery),
        ),
        (Err(AdapterError::Timeout), 0, (Failed, Reason::NotSent)),
    ];
    for (receipt, requests, outcome) in cases {
        let bench = bench();
        *bench.codex.receipt.lock().unwrap() = receipt;
        bench.app.at("06:00");
        *bench.codex.receipt.lock().unwrap() = Ok(Receipt::Accepted { reset_at: None });
        bench.app.at("06:01").at("06:09").at("08:00");
        assert_eq!(
            (bench.codex.requests(), bench.outcome()),
            (requests, outcome)
        );
    }

    // A broken adapter may have sent.
    let bench = bench();
    hook(&bench.codex.sent, || panic!("synthetic"));
    bench.app.at("06:00").at("06:05");
    assert_eq!(bench.codex.requests(), 1);
    assert_eq!(bench.outcome(), (Uncertain, Reason::UnknownDelivery));
}

#[test]
fn a_clock_set_back_repeats_nothing() {
    let bench = bench();
    bench.app.at("06:00");
    bench.app.slept_until("05:30").slept_until("06:00");
    bench.app.slept_until("2025-12-31T06:00:00Z");
    bench.app.slept_until("06:00");
    assert_eq!(bench.history(), [bench.history()[0].clone()]);

    // Set back while the CLI is about to start: the reading is from the future.
    let bench = Arc::new(self::bench());
    let inside = Arc::downgrade(&bench);
    hook(&bench.codex.reading, move || {
        let bench = inside.upgrade().unwrap();
        bench.clock.set_wall(clock_time("06:12"));
    });
    bench.app.at("06:00").at("06:13");
    assert_eq!(bench.codex.requests(), 0);
    assert_eq!(bench.outcome(), (State::Skipped, Reason::Expired));
}

/// Two hanging CLIs, one more than the refresher reads at once.
#[test]
fn hanging_clis_delay_no_other_pool() {
    let dir = tempfile::tempdir().unwrap();
    let clock = Arc::new(FakeClock::new(clock_time("05:50")));
    let clis: Vec<_> = (0..3).map(|n| Cli::new(ALL[n], n, &clock)).collect();
    let app = app(dir.path(), &clock, &clis.iter().collect::<Vec<_>>());
    app.tick();
    let (entered, waiting) = mpsc::channel();
    let gates: Vec<_> = clis[1..]
        .iter()
        .map(|cli| {
            let (open, gate) = mpsc::channel::<()>();
            let (gate, entered) = (Mutex::new(gate), Mutex::new(entered.clone()));
            hook(&cli.reading, move || {
                entered.lock().unwrap().send(()).unwrap();
                let _ = gate.lock().unwrap().recv();
            });
            open
        })
        .collect();
    let (sent, wait) = mpsc::channel();
    let sent = Mutex::new(sent);
    hook(&clis[0].sent, move || {
        sent.lock().unwrap().send(()).unwrap()
    });
    // They hang before the third one is even asked.
    let hanging: Vec<_> = ALL[1..].iter().map(|p| app.refresher.refresh(*p)).collect();
    for _ in &gates {
        waiting.recv_timeout(Duration::from_secs(10)).unwrap();
    }
    clock.set_wall(clock_time("06:00"));
    app.dispatcher.tick();
    wait.recv_timeout(Duration::from_secs(10)).unwrap();
    assert_eq!(clis[1].requests() + clis[2].requests(), 0);
    drop(gates);
    app.dispatcher.settle();
    assert_eq!(hanging.len(), 2);
    let requests: Vec<_> = clis.iter().map(|cli| cli.requests()).collect();
    assert_eq!(requests, [1, 1, 1], "the slow ones follow in time");
}

#[test]
fn a_day_off_and_a_start_without_benefit_send_nothing() {
    let bench = bench();
    bench.app.setups.lock().unwrap()[0].days_off = vec![date!(2026 - 01 - 01)];
    bench.app.at("06:00");
    assert_eq!(bench.codex.requests(), 0);

    // A window that starts at 06:00 and one that starts at work both last
    // longer than this day needs.
    let bench = self::bench();
    bench.app.setups.lock().unwrap()[0].active_minutes = NonZeroU16::new(5 * 60).map(ActiveMinutes);
    bench.app.at("06:00");
    assert_eq!(bench.codex.requests(), 0);
    assert!(bench.app.changes().contains(&Change::NoBenefit));
}

#[test]
fn an_adapter_that_cannot_send_is_never_asked_to() {
    let clock = Arc::new(FakeClock::new(clock_time("05:50")));
    let dir = tempfile::tempdir().unwrap();
    let mut codex = Cli::new(CODEX, 0, &clock);
    Arc::get_mut(&mut codex).unwrap().execute = false;
    let app = app(dir.path(), &clock, &[&codex]);
    let reads = codex.reads();
    app.tick();
    app.at("06:00");
    assert_eq!((codex.reads(), codex.requests()), (reads, 0));
    assert!(app.history(codex.pool()).is_empty());
}
