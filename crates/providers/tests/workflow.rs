//! A clean profile through the production Codex adapter and local SQLite.
mod common;

use common::Home;
use mms_dispatch::{
    Change, Dispatcher, Event, Form, Host, Queue, Runner, Schedules, Signals, Sources, TaskForm,
};
use mms_domain::{
    AccountRef, Field, Installation, InstallationId, JobPermission, Period, Permission, ProviderId,
    StartEvidence, UtcInstant, Window,
    adapter::{
        Adapter, Capabilities, Inspection, JobAnswer, Outcome as AdapterOutcome, Receipt, Request,
    },
    testing::FakeClock,
};
use mms_providers::Codex;
use mms_refresh::{Ledger, Refresher};
use mms_storage::{Filter, Outcome, Reason, State, Store, TaskKind, TaskOutcome};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};
use time::macros::date;

const CODEX: ProviderId = ProviderId::Codex;
const VERSION: &str = "0.180.0";
const RESET: i64 = 1_798_297_200; // 2026-12-26T15:00:00Z
const MESSAGE: &str = "synthetic workflow check";

/// The Codex fixture does not report whether its primary window is active.
/// Add only that missing evidence at the adapter boundary in this test.
struct Synthetic(Codex, Window);

impl Synthetic {
    fn add_evidence(&self, result: AdapterOutcome<Inspection>) -> AdapterOutcome<Inspection> {
        let mut inspection = result?;
        if let Field::Known(pools) = &mut inspection.snapshot.pools
            && let Some(pool) = pools.first_mut()
            && let Field::Known(meters) = &mut pool.meters
            && let Some(meter) = meters
                .iter_mut()
                .find(|meter| meter.period == Field::Known(Period::Short))
            && let Field::Known(reading) = &mut meter.reading
            && reading.window == Window::Unknown
        {
            reading.window = self.1;
        }
        Ok(inspection)
    }
}

impl Adapter for Synthetic {
    fn capabilities(&self) -> Capabilities {
        self.0.capabilities()
    }
    fn discover(&self) -> AdapterOutcome<Vec<Installation>> {
        self.0.discover()
    }
    fn inspect(&self, installation: InstallationId) -> AdapterOutcome<Inspection> {
        self.add_evidence(self.0.inspect(installation))
    }
    fn refresh(
        &self,
        installation: InstallationId,
        account: AccountRef,
    ) -> AdapterOutcome<Inspection> {
        self.add_evidence(self.0.refresh(installation, account))
    }
    fn execute(&self, request: Request<'_>) -> AdapterOutcome<Receipt> {
        self.0.execute(request)
    }
    fn run_job(&self, request: Request<'_>) -> AdapterOutcome<JobAnswer> {
        self.0.run_job(request)
    }
}

fn at(text: &str) -> UtcInstant {
    text.to_owned().try_into().unwrap()
}

fn ok(result: Value) -> Value {
    json!({"id": "$id", "result": result})
}

fn account() -> Value {
    ok(json!({
        "account": {
            "type": "chatgpt", "email": "synthetic@example.test",
            "planType": "plus", "workspaceName": null,
        },
        "requiresOpenaiAuth": true,
        "userId": "synthetic-user",
        "workspaceRouting": {"chatgptAccountId": "synthetic-account"},
    }))
}

fn limits(short_reset: Value) -> Value {
    let window = |used, minutes, resets_at| json!({"usedPercent": used, "windowDurationMins": minutes, "resetsAt": resets_at});
    ok(json!({
        "accountId": "synthetic-account",
        "rateLimits": {
            "limitId": "codex", "limitName": null,
            "primary": window(0, 300, short_reset),
            "secondary": window(20, 10_080, json!(1_798_588_800_i64)),
            "credits": {"hasCredits": false, "unlimited": false, "balance": null},
        }
    }))
}

fn server(home: &str, reset: Value) -> Value {
    json!({
        "initialize": [[ok(json!({"codexHome": home}))]],
        "account/read": [[account()]],
        "account/rateLimits/read": [[limits(reset)]],
        "config/read": [[ok(json!({
            "config": {
                "model_provider": null, "openai_base_url": null, "profile": null,
                "forced_login_method": null, "cli_auth_credentials_store": "file",
                "chatgpt_base_url": "https://chatgpt.com/backend-api/",
            },
            "origins": {},
            "layers": [
                {"name": {"type": "user", "file": "synthetic", "profile": null},
                 "version": "1", "config": {"model": "x", "mcp_servers": {}}},
                {"name": {"type": "system", "file": "synthetic"},
                 "version": "1", "config": {}},
            ],
        }))]],
        "configRequirements/read": [[ok(json!({"requirements": null}))]],
    })
}

fn fake_permission(provider: ProviderId) -> Permission {
    Permission::fake(provider)
}

fn production_permission(provider: ProviderId) -> Permission {
    Permission::of(provider)
}

fn test_evidence(_: ProviderId, _: Option<&str>) -> StartEvidence {
    StartEvidence::Verified
}

fn sent_count(cli: &Path) -> usize {
    fs::read_to_string(cli.with_extension("sent")).map_or(0, |sent| sent.lines().count())
}

#[test]
fn clean_profile_refreshes_previews_and_dispatches_once_but_production_stays_locked() {
    if common::ran_in_child() {
        return;
    }

    let home = Home::new();
    let cli = home.install(".local/bin/codex");
    fs::write(cli.with_extension("mode"), format!("codex-cli {VERSION}\n")).unwrap();
    let catalog = Arc::new(home.catalog());
    let found = catalog.discover(CODEX, &|| false);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].version.as_deref(), Some(VERSION));
    let selected = catalog.select(CODEX, found[0].id).unwrap();

    let path = home.path.join("profile");
    fs::create_dir_all(&path).unwrap();
    let clock = Arc::new(FakeClock::new(at("2026-12-26T09:50:00Z")));
    fs::write(
        cli.with_extension("server"),
        json!([
            server(home.path.to_str().unwrap(), Value::Null),
            server(home.path.to_str().unwrap(), Value::Null),
            server(home.path.to_str().unwrap(), Value::Null),
            server(home.path.to_str().unwrap(), json!(RESET)),
        ])
        .to_string(),
    )
    .unwrap();
    fs::write(
        cli.with_extension("answer"),
        "0\n{\"type\":\"thread.started\",\"thread_id\":\"synthetic\"}\n{\"type\":\"turn.completed\"}\n",
    )
    .unwrap();

    let store = Store::open(&path).unwrap();
    let ledger: Ledger = Arc::new(Mutex::new(Ok(store)));
    let adapter: Arc<dyn Adapter> = Arc::new(Synthetic(
        Codex::new(catalog.clone(), clock.clone()).with_permission(Permission::fake(CODEX)),
        Window::Inactive,
    ));
    let adapters: Vec<(ProviderId, Arc<dyn Adapter>)> = vec![(CODEX, adapter.clone())];
    let refresher = Refresher::new(adapters.clone(), ledger.clone(), clock.clone(), |_| {});
    refresher.switch(CODEX, true).unwrap().wait();
    {
        let mut ledger = ledger.lock().unwrap();
        let store = ledger.as_mut().unwrap();
        store
            .save_chosen(
                CODEX,
                &mms_storage::Chosen {
                    path: selected.path.to_string_lossy().into_owned(),
                    confirmed: selected
                        .confirmed
                        .map(|path| path.to_string_lossy().into_owned()),
                },
            )
            .unwrap();
        store.save_connected(CODEX, true).unwrap();
        store.finish_setup().unwrap();
        let mut preferences = store.preferences().unwrap();
        preferences.scheduling = true;
        store.set_preferences(&preferences).unwrap();
    }
    assert!(
        ledger
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .setup()
            .unwrap()
            .finished
    );

    let paused = Arc::new(Mutex::new(false));
    let build_schedules = |adapters: Vec<(ProviderId, Arc<dyn Adapter>)>, permission| {
        Arc::new(Schedules::new(Sources {
            refresher: refresher.clone(),
            adapters,
            ledger: ledger.clone(),
            clock: clock.clone(),
            paused: Box::new({
                let paused = paused.clone();
                move || Some(*paused.lock().unwrap())
            }),
            zone: Box::new(|| Some("UTC".into())),
            permission,
            evidence: test_evidence,
        }))
    };
    let schedules = build_schedules(adapters.clone(), fake_permission);
    let view = schedules.view();
    assert_eq!(view.subscriptions.len(), 1);
    let pool = view.subscriptions[0].pool;
    let mut form: Form = view.subscriptions[0].form.clone();
    form.weekdays = [true; 7];
    form.start = "12:00".into();
    form.end = "18:00".into();
    form.request = Some("10:00".into());
    form.active_minutes = "120".into();
    form.reserve = "10".into();
    form.message = MESSAGE.into();
    let preview = schedules.preview(pool, &form).unwrap();
    assert_eq!(preview.days[0].request.as_ref().unwrap().time, "10:00");
    let revision = schedules.save(pool, 0, &form).unwrap();
    schedules
        .enable(pool, revision, at("2026-12-26T10:00:00Z"))
        .unwrap();

    let events = Arc::new(Mutex::new(Vec::<Event>::new()));
    let dispatcher = Dispatcher::new(Host {
        refresher: refresher.clone(),
        adapters: adapters.clone(),
        ledger: ledger.clone(),
        clock: clock.clone(),
        plans: Box::new({
            let schedules = schedules.clone();
            move |_, _| schedules.plans()
        }),
        paused: Box::new(|| Some(false)),
        zone: Box::new(|| Some("UTC".into())),
        permission: fake_permission,
        evidence: test_evidence,
        publish: Box::new({
            let events = events.clone();
            move |event| events.lock().unwrap().push(event)
        }),
    });
    for _ in 0..3 {
        dispatcher.tick();
        dispatcher.settle();
    }
    clock.advance_timer(Duration::from_secs(10 * 60));
    clock.set_wall(at("2026-12-26T10:00:00Z"));
    for _ in 0..3 {
        dispatcher.tick();
        dispatcher.settle();
    }

    assert_eq!(sent_count(&cli), 1, "events: {:?}", *events.lock().unwrap());
    let day = date!(2026 - 12 - 26);
    let attempts = ledger
        .lock()
        .unwrap()
        .as_ref()
        .unwrap()
        .attempts(pool, day)
        .unwrap();
    assert_eq!(attempts.len(), 1);
    let attempt = attempts[0];
    {
        let guard = ledger.lock().unwrap();
        let store = guard.as_ref().unwrap();
        assert_eq!(
            store.history(attempt).unwrap().last().unwrap().state,
            State::Accepted
        );
        assert_eq!(
            store.confirmed_reset(attempt).unwrap(),
            Some(at("2026-12-26T15:00:00Z"))
        );
    }
    let activity = schedules
        .activity(
            &Filter {
                provider: Some(CODEX),
                from: Some("2026-12-26".into()),
                until: Some("2026-12-26".into()),
                outcome: Some(Outcome::Confirmed),
            },
            10,
        )
        .unwrap();
    assert_eq!(activity.rows.len(), 1);
    assert_eq!(
        activity.rows[0].reset.as_ref().unwrap().at,
        at("2026-12-26T15:00:00Z")
    );
    assert!(events.lock().unwrap().iter().any(|event| {
        matches!(
            event.change,
            Change::Saved {
                state: State::Accepted,
                reason: Reason::ProviderAccepted
            }
        )
    }));

    // The same saved schedule and fake CLI stay blocked by the real permission.
    schedules.disable(Some(pool));
    let production = build_schedules(
        vec![(CODEX, Arc::new(Codex::new(catalog.clone(), clock.clone())))],
        production_permission,
    );
    let production_view = production.view();
    let current = production_view.subscriptions[0].saved.as_ref().unwrap();
    assert!(!current.obstacles.is_empty());
    let before = sent_count(&cli);
    let first = current.next.as_ref().unwrap().request.at;
    assert!(production.enable(pool, current.revision, first).is_err());
    assert_eq!(sent_count(&cli), before);
    assert!(
        !Codex::new(catalog.clone(), clock.clone())
            .capabilities()
            .execute
    );
    catalog.shut_down();
}

/// Every file below a folder, with its content.
fn files(folder: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut all = BTreeMap::new();
    for entry in fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            all.extend(files(&path));
        } else {
            all.insert(path.clone(), fs::read(path).unwrap());
        }
    }
    all
}

/// From a selected file in a repository to the result, through the production
/// Codex adapter and process runner. Then the same queue as it is released.
#[test]
fn a_queued_task_gets_only_the_approved_text_and_the_release_runs_none() {
    if common::ran_in_child() {
        return;
    }
    let home = Home::new();
    let cli = home.install(".local/bin/codex");
    fs::write(cli.with_extension("mode"), format!("codex-cli {VERSION}\n")).unwrap();
    let reset = 1_798_280_400; // 2026-12-26T10:20:00Z
    let script = json!([server(home.path.to_str().unwrap(), json!(reset))]);
    fs::write(cli.with_extension("server"), script.to_string()).unwrap();
    let answer =
        json!({"type": "item.completed", "item": {"type": "agent_message", "text": "ANSWER"}});
    let answer = format!("0\n{answer}\n{{\"type\":\"turn.completed\"}}\n");
    fs::write(cli.with_extension("answer"), answer).unwrap();
    let repository = home.path.join("repository");
    fs::create_dir_all(repository.join(".git")).unwrap();
    fs::write(repository.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
    fs::write(repository.join("private.txt"), "UNSELECTED").unwrap();
    let input = repository.join("change.diff");
    fs::write(&input, "+ synthetic change").unwrap();
    let before = files(&repository);

    let catalog = Arc::new(home.catalog());
    let clock = Arc::new(FakeClock::new(at("2026-12-26T09:50:00Z")));
    let profile = home.path.join("profile");
    fs::create_dir_all(&profile).unwrap();
    let store = Store::open(&profile).unwrap();
    let ledger: Ledger = Arc::new(Mutex::new(Ok(store)));
    {
        let mut ledger = ledger.lock().unwrap();
        let store = ledger.as_mut().unwrap();
        let mut preferences = store.preferences().unwrap();
        preferences.scheduling = true;
        store.set_preferences(&preferences).unwrap();
    }
    type Bounded = fn(ProviderId) -> bool;
    let build = |codex: Codex, permission, job_permission, bounded: Bounded| {
        let adapter: Arc<dyn Adapter> = Arc::new(Synthetic(codex, Window::Active));
        let adapters = vec![(CODEX, adapter)];
        let refresher = Refresher::new(adapters.clone(), ledger.clone(), clock.clone(), |_| {});
        refresher.switch(CODEX, true).unwrap().wait();
        let schedules = Arc::new(Schedules::new(Sources {
            refresher: refresher.clone(),
            adapters: adapters.clone(),
            ledger: ledger.clone(),
            clock: clock.clone(),
            paused: Box::new(|| Some(false)),
            zone: Box::new(|| Some("UTC".into())),
            permission,
            evidence: test_evidence,
        }));
        let dispatcher = Dispatcher::new(Host {
            refresher,
            adapters,
            ledger: ledger.clone(),
            clock: clock.clone(),
            plans: Box::new(|_, _| vec![]),
            paused: Box::new(|| Some(false)),
            zone: Box::new(|| Some("UTC".into())),
            permission,
            evidence: test_evidence,
            publish: Box::new(|_| {}),
        });
        dispatcher.tick();
        let signals = Signals {
            idle: Box::new(|| Some(Duration::from_secs(3600))),
            bounded,
            job_permission,
            next_start: Box::new(|_| None),
        };
        let queue = Arc::new(Queue::new(schedules, signals, None));
        let runner = Runner::new(queue.clone(), dispatcher, |_| {});
        (queue, runner)
    };
    let approve = |queue: &Queue| {
        let form = TaskForm {
            kind: TaskKind::ReviewDiff,
            provider: CODEX,
            pool: queue.view().unwrap().accounts[0].pool,
            minutes: "10".into(),
        };
        queue.add(&form, &|| Some(input.clone())).unwrap();
        let id = queue.view().unwrap().tasks.last().unwrap().id;
        let shown = queue.preview(id).ok().unwrap();
        queue.approve(id, &shown.digest).unwrap();
        (id, shown.text)
    };

    // The release: everything is met except what only a review can change.
    let codex = Codex::new(catalog.clone(), clock.clone());
    let shipped = (
        production_permission as fn(_) -> _,
        JobPermission::of as fn(_) -> _,
    );
    let (queue, runner) = build(codex, shipped.0, shipped.1, mms_providers::job_bound);
    queue.switch(true).unwrap();
    let (task, text) = approve(&queue);
    let reasons: Vec<_> = queue.view().unwrap().tasks[0]
        .blocked
        .iter()
        .map(|w| w.reason)
        .collect();
    assert_eq!(
        reasons,
        [
            "Automatic sending isn't available yet.",
            "The CLI has no confirmed limit for how much one task can use.",
            "The CLI does not report everything a safe start needs.",
        ]
    );
    assert_eq!((runner.tick(), sent_count(&cli)), (None, 0));

    // The same task, with a permission that only a test can have.
    let codex = Codex::new(catalog.clone(), clock.clone())
        .with_permission(Permission::fake(CODEX))
        .with_job_permission(JobPermission::fake(CODEX));
    let (queue, runner) = build(codex, fake_permission, JobPermission::fake, |_| true);
    runner.tick();
    runner.tick();
    assert_eq!(sent_count(&cli), 1);
    let sent = fs::read_to_string(cli.with_extension("sent")).unwrap();
    let sent: Value = serde_json::from_str(&sent).unwrap();
    assert_eq!(sent["input"], text);
    assert!(!text.contains("UNSELECTED") && !text.contains("change.diff"));
    // It ran in an empty folder of its own, with every tool switched off.
    assert_eq!(sent["files"], 0);
    let folder = Path::new(sent["folder"].as_str().unwrap());
    assert!(!folder.starts_with(&home.path) && !folder.exists());
    for tool in ["shell_tool", "unified_exec"] {
        let off = json!(format!("--disable={tool}"));
        assert!(sent["args"].as_array().unwrap().contains(&off), "{tool}");
    }
    assert_eq!(files(&repository), before);
    assert_eq!(queue.result(task).ok().unwrap().text, "ANSWER");
    assert_eq!(
        queue.view().unwrap().tasks[0].outcome,
        Some(TaskOutcome::Accepted)
    );
    catalog.shut_down();
}
