//! The optional queue: its tasks, their input and the approval.
use super::*;
use mms_dispatch::{Access, LimitsForm, Queue, QueueView, Refused, Runner, Signals, TaskForm};
use mms_storage::{Filter, TaskChange, TaskKind};
use std::{cell::Cell, fs, path::PathBuf};

pub const DIFF: &str = "synthetic marker diff";

pub struct Line {
    pub dir: TempDir,
    pub clock: Arc<FakeClock>,
    pub app: App,
    pub codex: Arc<Cli>,
    pub queue: Arc<Queue>,
    pub runner: Arc<Runner>,
    /// How long the user is away.
    pub idle: Arc<Mutex<Option<Duration>>>,
}

/// The permissions of the app that is released.
pub const SHIPPED: Permissions = (Permission::of, JobPermission::of);
pub type Permissions = (
    fn(ProviderId) -> Permission,
    fn(ProviderId) -> JobPermission,
);

/// Codex with half of a period left that ends in 30 minutes, and signals that
/// allow a task.
pub fn line() -> Line {
    let clock = Arc::new(FakeClock::new(clock_time("05:50")));
    let dir = tempfile::tempdir().unwrap();
    line_in(dir, clock, (Permission::fake, JobPermission::fake), |_| {
        true
    })
}

pub fn line_in(
    dir: TempDir,
    clock: Arc<FakeClock>,
    (permission, job_permission): Permissions,
    bounded: fn(ProviderId) -> bool,
) -> Line {
    let codex = Cli::new(CODEX, 0, &clock);
    codex.set(
        &format!("{SHORT}/reading/known"),
        json!({"usage": {"percentage": {"used": 50.0, "native": {"missing": "not_reported"}}},
            "window": "active"}),
    );
    codex.set(
        &format!("{SHORT}/reset_at"),
        json!({"known": "2026-01-01T06:20:00Z"}),
    );
    let app = app_with(dir.path(), &clock, &[&codex], permission);
    let idle = Arc::new(Mutex::new(Some(Duration::from_secs(20 * 60))));
    let signals = Signals {
        idle: Box::new({
            let idle = idle.clone();
            move || *idle.lock().unwrap()
        }),
        bounded,
        job_permission,
        next_start: Box::new({
            let dispatcher = app.dispatcher.clone();
            move |pool| dispatcher.next_start(pool)
        }),
    };
    let queue = Arc::new(Queue::new(app.schedules.clone(), signals, None));
    let events = app.events.clone();
    let runner = Runner::new(queue.clone(), app.dispatcher.clone(), move |event| {
        events.lock().unwrap().push(event)
    });
    Line {
        dir,
        clock,
        app,
        codex,
        queue,
        runner,
        idle,
    }
}

/// A queue that no idle time and no limit of a CLI ever lets run.
fn no_signals(app: &App) -> Queue {
    let signals = Signals {
        idle: Box::new(|| None),
        bounded: |_| false,
        job_permission: JobPermission::fake,
        next_start: Box::new(|_| None),
    };
    Queue::new(app.schedules.clone(), signals, None)
}

impl Line {
    fn form(&self, kind: TaskKind) -> TaskForm {
        TaskForm {
            kind,
            provider: CODEX,
            pool: self.codex.pool(),
            minutes: "10".into(),
        }
    }
    pub fn file(&self, name: &str, text: &str) -> PathBuf {
        let path = self.dir.path().join(name);
        fs::write(&path, text).unwrap();
        path
    }
    pub fn view(&self) -> QueueView {
        self.queue.view().unwrap()
    }
    /// Adds a task and approves what its preview shows.
    pub fn add(&self, kind: TaskKind, name: &str) -> i64 {
        let path = self.file(name, DIFF);
        let form = self.form(kind);
        self.queue.add(&form, &|| Some(path.clone())).unwrap();
        let id = self.view().tasks.last().unwrap().id;
        self.approve(id);
        id
    }
    fn approve(&self, id: i64) {
        let shown = self.queue.preview(id).ok().unwrap();
        self.queue.approve(id, &shown.digest).unwrap();
    }
    /// No scheduled start is planned, and the last run of the app is recovered.
    pub fn free(&self) {
        self.app.setups.lock().unwrap().clear();
        self.app.tick();
    }
    pub fn reasons(&self, index: usize) -> Vec<&'static str> {
        let task = &self.view().tasks[index];
        task.blocked.iter().map(|why| why.reason).collect()
    }
}

#[test]
fn a_fresh_install_has_no_task_and_scheduled_starts_do_not_switch_the_queue_on() {
    let desk = schedules::desk_with("05:50", Permission::fake);
    desk.save(|form| {
        form.weekdays = [true; 7];
        form.end = "18:00".into();
        form.active_minutes = "180".into();
    });
    let desk = desk.confirmed();
    assert!(desk.current().enabled);
    let queue = no_signals(&desk.app);
    let view = queue.view().unwrap();
    assert!(!view.on && view.tasks.is_empty() && view.first.is_none());
    // No dialog opens, so no file is read.
    let opened = Cell::new(false);
    let pick = || {
        opened.set(true);
        None
    };
    let form = TaskForm {
        kind: TaskKind::ReviewDiff,
        provider: CODEX,
        pool: desk.pool(),
        minutes: "10".into(),
    };
    assert!(matches!(
        queue.add(&form, &pick),
        Err(Refused::NotPossible(_))
    ));
    assert!(!opened.get());
}

#[test]
fn the_order_decides_and_revoked_access_takes_a_task_out() {
    let line = line();
    line.queue.switch(true).unwrap();
    let one = line.add(TaskKind::ReviewDiff, "one.diff");
    let two = line.add(TaskKind::SummarizeReport, "two.txt");
    assert_eq!(line.view().first, Some(one));
    line.queue.change(two, TaskChange::Up).unwrap();
    assert_eq!(line.view().first, Some(two));
    line.queue.change(two, TaskChange::Pause).unwrap();
    assert_eq!(line.view().first, Some(one));
    line.queue.change(two, TaskChange::Resume).unwrap();
    assert_eq!(line.view().first, Some(two));
    line.queue.change(two, TaskChange::Cancel).unwrap();
    assert_eq!(line.view().first, Some(one));
    assert!(line.view().tasks[0].cancelled);
    line.approve(two);
    assert_eq!(line.view().first, Some(two));

    // Another account signs in, and the first one comes back.
    let account = "/account/known/billing_account";
    let other = json!("00000000-0000-4000-9000-000000000099");
    line.codex.set(account, other);
    line.app.refresher.refresh(CODEX).unwrap().wait();
    assert_eq!(line.view().first, None);
    line.codex
        .set(account, json!("00000000-0000-4000-9000-000000000010"));
    line.app.refresher.refresh(CODEX).unwrap().wait();
    assert_eq!(
        line.reasons(0),
        ["You have not approved this task as it is now."]
    );
    line.approve(two);
    assert_eq!(line.view().first, Some(two));

    // Without the CLI, and without the switch.
    line.app.refresher.switch(CODEX, false);
    assert_eq!(line.reasons(0), ["The CLI is not connected."]);
    line.app.refresher.switch(CODEX, true).unwrap().wait();
    line.queue.switch(false).unwrap();
    line.queue.switch(true).unwrap();
    assert_eq!(line.view().first, None);
}

#[test]
fn an_approval_is_for_exactly_what_was_shown() {
    let line = line();
    line.queue.switch(true).unwrap();
    let id = line.add(TaskKind::ReviewDiff, "one.diff");
    let first = line.queue.preview(id).ok().unwrap();
    assert!(first.text.ends_with(DIFF));
    assert!(!first.text.contains("one.diff"), "not even the file name");
    // The selected file is copied, so a later change on the disk is not sent.
    line.file("one.diff", "something else");
    assert!(line.queue.preview(id).ok().unwrap() == first);

    let path = line.file("next.diff", "+const PATH: &str = \"/Users/marker/next\";");
    line.queue
        .replace_input(id, &|| Some(path.clone()))
        .unwrap();
    assert!(!line.view().tasks[0].approved);
    // The window still shows the old text.
    let refused = line.queue.approve(id, &first.digest);
    assert_eq!(refused, Err(Refused::Outdated));
    let next = line.queue.preview(id).ok().unwrap();
    assert!(next.replaced == 1 && !next.text.contains("marker"));
    line.approve(id);
    let mut form = line.form(TaskKind::ReviewDiff);
    form.minutes = "11".into();
    line.queue.edit(id, &form).unwrap();
    assert!(!line.view().tasks[0].approved);
    assert_ne!(line.queue.preview(id).ok().unwrap().digest, next.digest);

    let secret = line.file("secret.txt", "PASSWORD=synthetic-value");
    let refused = line.queue.replace_input(id, &|| Some(secret.clone()));
    assert!(matches!(refused, Err(Refused::Problems(p)) if p[0].field == "input"));
    form.minutes = "31".into();
    assert!(line.queue.edit(id, &form).is_err());
}

#[test]
fn a_preview_reads_only_the_selected_file_and_sends_nothing() {
    let line = line();
    line.queue.switch(true).unwrap();
    line.file("unselected.txt", "UNSELECTED");
    let id = line.add(TaskKind::DraftTestPlan, "marker-file.txt");
    let files = || {
        let mut all: Vec<_> = fs::read_dir(line.dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.is_file())
            .map(|path| (path.clone(), fs::read(path).unwrap()))
            .collect();
        all.sort();
        all
    };
    let (reads, before) = (line.codex.reads(), files());
    assert_eq!(line.view().first, Some(id));
    let shown = line.queue.preview(id).ok().unwrap();
    assert!(!shown.text.contains("UNSELECTED"));
    line.app.tick();
    assert_eq!((line.codex.reads(), line.codex.requests()), (reads, 0));
    assert_eq!(files(), before);

    // The input is in no log and not in the report. History does not hold it.
    let mut logs = vec![line.app.schedules.report(Access::Unknown)];
    let rows = line.app.schedules.activity(&Filter::default(), 50).unwrap();
    logs.push(serde_json::to_string(&rows).unwrap());
    logs.push(serde_json::to_string(&*line.app.events.lock().unwrap()).unwrap());
    logs.push(serde_json::to_string(&line.view()).unwrap());
    assert!(logs.iter().all(|log| !log.contains(DIFF)));
    assert!(logs[..3].iter().all(|log| !log.contains("marker")));
    assert!(line.app.schedules.clear());
    assert_eq!(line.view().tasks.len(), 1);
}

#[test]
fn thresholds_are_checked_and_used() {
    let line = line();
    line.queue.switch(true).unwrap();
    line.add(TaskKind::ReviewDiff, "one.diff");
    let defaults = line.view().limits;
    let edit = |change: &dyn Fn(&mut LimitsForm)| {
        let mut form = defaults.clone();
        change(&mut form);
        line.queue.set_limits(&form)
    };
    edit(&|form| form.reset_minutes = "30".into()).unwrap();
    let far = "The reset of the short limit is not near enough.";
    assert_eq!(line.reasons(0), [far]);
    for wrong in ["0", "1441", "", "4.5", "-1"] {
        assert!(edit(&|form| form.idle_minutes = wrong.into()).is_err());
    }
    assert!(edit(&|form| form.long_left = "100".into()).is_err());
    assert_eq!(line.view().limits.reset_minutes, "30");
}

/// What the window's tests read.
#[test]
fn the_window_tests_use_real_queues() {
    let line = line();
    let off = to_value(line.view()).unwrap();
    line.queue.switch(true).unwrap();
    let id = line.add(TaskKind::ReviewDiff, "one.diff");
    line.add(TaskKind::SummarizeReport, "two.txt");
    let ready = to_value(line.view()).unwrap();
    let package = to_value(line.queue.preview(id).ok().unwrap()).unwrap();
    // The same queue without a signal.
    let shipped = no_signals(&line.app);
    let shipped = shipped.view().unwrap();
    assert_eq!(shipped.first, None);
    let missing: Vec<_> = shipped.tasks[0].blocked.iter().map(|w| w.reason).collect();
    assert_eq!(
        missing,
        [
            "The app cannot tell whether you are away from the computer.",
            "The CLI has no confirmed limit for how much one task can use.",
        ]
    );
    // While the first one runs, and after that.
    line.free();
    let running = Arc::new(Mutex::new(Value::Null));
    hook(&line.codex.sent, {
        let (queue, running) = (line.queue.clone(), running.clone());
        move || *running.lock().unwrap() = to_value(queue.view().unwrap()).unwrap()
    });
    line.runner.tick();
    let running = running.lock().unwrap().take();
    let result = to_value(line.queue.result(id).ok().unwrap()).unwrap();
    let all = json!({"off": off, "ready": ready, "shipped": to_value(shipped).unwrap(),
        "package": package, "running": running, "ended": to_value(line.view()).unwrap(),
        "result": result});
    fixture("queue-v1", &all);
}
