//! The optional queue. No test here ends with a request.
use super::*;
use mms_dispatch::{Access, LimitsForm, Queue, QueueView, Refused, Signals, TaskForm};
use mms_storage::{Filter, TaskChange, TaskKind};
use std::{cell::Cell, fs, path::PathBuf};

const DIFF: &str = "synthetic marker diff";

struct Line {
    dir: TempDir,
    app: App,
    codex: Arc<Cli>,
    queue: Queue,
}

/// Codex with half of a period left that ends in 30 minutes, and signals that
/// this version does not have yet.
fn line() -> Line {
    let dir = tempfile::tempdir().unwrap();
    let clock = Arc::new(FakeClock::new(clock_time("05:50")));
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
    let app = app(dir.path(), &clock, &[&codex]);
    let signals = Signals {
        idle: Box::new(|| Some(Duration::from_secs(20 * 60))),
        bounded: |_| true,
    };
    let queue = Queue::new(app.schedules.clone(), signals, None);
    Line {
        dir,
        app,
        codex,
        queue,
    }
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
    fn file(&self, name: &str, text: &str) -> PathBuf {
        let path = self.dir.path().join(name);
        fs::write(&path, text).unwrap();
        path
    }
    fn view(&self) -> QueueView {
        self.queue.view().unwrap()
    }
    /// Adds a task and approves what its preview shows.
    fn add(&self, kind: TaskKind, name: &str) -> i64 {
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
    fn reasons(&self, index: usize) -> Vec<&'static str> {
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
    let queue = Queue::new(desk.app.schedules.clone(), Signals::missing(), None);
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
    // The same queue in this version.
    let shipped = Queue::new(line.app.schedules.clone(), Signals::missing(), None);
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
    let all = json!({"off": off, "ready": ready, "shipped": to_value(shipped).unwrap(),
        "package": package});
    fixture("queue-v1", &all);
}
