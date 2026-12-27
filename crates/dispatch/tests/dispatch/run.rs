//! A queued task from the approval to its result. Every provider is a fake CLI,
//! and the permission is one that no release build has.
use super::queue::{DIFF, Line, Permissions, SHIPPED, line, line_in};
use super::*;
use mms_dispatch::Access;
use mms_storage::{Filter, TaskChange, TaskKind, TaskOutcome};

impl Line {
    fn jobs(&self) -> usize {
        self.codex.jobs.lock().unwrap().len()
    }
    fn away(&self, minutes: u64) {
        *self.idle.lock().unwrap() = Some(Duration::from_secs(minutes * 60));
    }
    /// As time passes while the computer is awake.
    fn pass(&self, time: &str) {
        let time = clock_time(time);
        let passed = time.value() - self.clock.now().value();
        self.clock.advance_timer(passed.try_into().unwrap());
        self.clock.set_wall(time);
    }
    /// The saved states of every task that was claimed.
    fn runs(&self) -> Vec<(State, Reason)> {
        let changes = self.app.changes().into_iter();
        let saved = changes.filter_map(|change| match change {
            Change::Saved { state, reason } => Some((state, reason)),
            _ => None,
        });
        saved.collect()
    }
    fn window(&self, state: &str, reset: Value) {
        self.codex
            .set(&format!("{SHORT}/reading/known/window"), json!(state));
        self.codex.set(&format!("{SHORT}/reset_at"), reset);
    }
}

/// A queue with approved tasks that nothing blocks.
fn ready(names: &[&str]) -> (Line, Vec<i64>) {
    ready_in(line(), names)
}

fn ready_in(line: Line, names: &[&str]) -> (Line, Vec<i64>) {
    line.queue.switch(true).unwrap();
    line.free();
    let tasks = names
        .iter()
        .map(|name| line.add(TaskKind::ReviewDiff, name))
        .collect();
    (line, tasks)
}

/// Acceptance test (a). Every minute of six hours, with three tasks that wait.
#[test]
fn one_task_runs_in_each_active_period_and_only_while_the_user_is_away() {
    let clock = Arc::new(FakeClock::new(clock_time("05:20")));
    let dir = tempfile::tempdir().unwrap();
    let all: Permissions = (Permission::fake, JobPermission::fake);
    let (line, tasks) = ready_in(line_in(dir, clock, all, |_| true), &["one", "two", "three"]);
    let mut ran = vec![];
    for minute in 5 * 60 + 20..=12 * 60_u64 {
        let now = format!("{:02}:{:02}", minute / 60, minute % 60);
        // The period ends at 06:20, and the user's own next one is from 06:30
        // to 11:30.
        match &*now {
            "06:20" => line.window("inactive", json!({"missing": "not_reported"})),
            "06:30" => line.window("active", json!({"known": "2026-01-01T11:30:00Z"})),
            "11:30" => line.window("inactive", json!({"missing": "not_reported"})),
            _ => {}
        }
        line.pass(&now);
        // Away from 05:30.
        line.away(minute.saturating_sub(5 * 60 + 30));
        let before = line.jobs();
        line.runner.tick();
        if line.jobs() > before {
            ran.push(now);
        }
    }
    // At 05:50 the user was away for 20 minutes. Exactly 45 minutes before the
    // reset is not near enough.
    assert_eq!(ran, ["05:50", "10:46"]);
    let outcomes: Vec<_> = line.view().tasks.iter().map(|t| t.outcome).collect();
    let done = Some(TaskOutcome::Accepted);
    assert_eq!(outcomes, [done, done, None]);
    assert!(line.queue.result(tasks[2]).is_err());
    assert_eq!(line.codex.requests(), 0, "no period was started");
}

/// The release has no permission. Everything else is met, so only that is
/// between an approved task and a request.
#[test]
fn without_its_own_permission_no_task_is_read_for_claimed_or_run() {
    let cases: [(Permissions, &str); 3] = [
        (SHIPPED, "Automatic sending isn't available yet."),
        // One unlocked start does not unlock a task.
        (
            (Permission::fake, JobPermission::of),
            "This app is not cleared to run tasks with this provider.",
        ),
        (
            (Permission::of, JobPermission::fake),
            "Automatic sending isn't available yet.",
        ),
    ];
    for (permissions, reason) in cases {
        let clock = Arc::new(FakeClock::new(clock_time("05:50")));
        let dir = tempfile::tempdir().unwrap();
        let (line, _) = ready_in(line_in(dir, clock, permissions, |_| true), &["one"]);
        assert!(line.view().tasks[0].approved);
        assert_eq!(line.reasons(0), [reason]);
        let reads = line.codex.reads();
        for time in ["05:50", "05:55", "06:00", "06:05"] {
            line.pass(time);
            // It does not even wait for a time.
            assert_eq!(line.runner.tick(), None);
        }
        assert_eq!((line.codex.reads(), line.jobs()), (reads, 0));
        assert!(line.runs().is_empty());
    }
}

/// Acceptance test (d), the part of the app: exactly what was approved.
#[test]
fn the_approved_text_goes_out_once_and_only_the_result_view_has_the_answer() {
    let (line, tasks) = ready(&["one", "two"]);
    let approved = line.queue.preview(tasks[0]).ok().unwrap();
    // The file on the disk does not matter any more.
    std::fs::remove_file(line.dir.path().join("one")).unwrap();
    let answer = "ANSWER <b>x</b> [link](https://example.invalid)\n\u{1b}[31m\u{202e}\tend";
    *line.codex.answered.lock().unwrap() = Ok(JobAnswer::Text(answer.into()));
    line.runner.tick();
    line.runner.tick();
    assert_eq!(*line.codex.jobs.lock().unwrap(), [approved.text]);
    assert_eq!(
        line.runs(),
        [
            (State::Claimed, Reason::Reserved),
            (State::Dispatching, Reason::Approved),
            SENT
        ]
    );
    let result = line.queue.result(tasks[0]).ok().unwrap();
    // Without what could hide or change text, and otherwise as it is.
    let shown = "ANSWER <b>x</b> [link](https://example.invalid)\n[31m\tend";
    assert_eq!((&*result.text, result.cut), (shown, false));

    let rows = line.app.schedules.activity(&Filter::default(), 50).unwrap();
    assert_eq!(rows.rows[0].task, Some(TaskKind::ReviewDiff));
    let logs = [
        line.app.schedules.report(Access::Unknown),
        serde_json::to_string(&rows).unwrap(),
        serde_json::to_string(&*line.app.events.lock().unwrap()).unwrap(),
        serde_json::to_string(&line.view()).unwrap(),
    ];
    for log in logs {
        assert!(!log.contains("ANSWER") && !log.contains(DIFF), "{log}");
    }
    line.queue
        .change(tasks[0], TaskChange::DeleteResult)
        .unwrap();
    assert!(line.queue.result(tasks[0]).is_err());

    // A very long answer is cut, not refused.
    let (line, tasks) = ready(&["one"]);
    *line.codex.answered.lock().unwrap() = Ok(JobAnswer::Text("é".repeat(100_000)));
    line.runner.tick();
    let result = line.queue.result(tasks[0]).ok().unwrap();
    assert!(result.cut && result.text.len() == mms_storage::MAX_RESULT);
}

/// Acceptance test (b), and everything else that has to stop a run.
#[test]
fn a_run_stops_when_the_user_returns_or_a_check_fails_and_is_not_repeated() {
    type Event = fn(&Line, i64);
    let ineligible = Reason::Ineligible;
    let cases: [(&str, Event, Reason); 14] = [
        ("return", |line, _| line.away(0), Reason::UserReturned),
        (
            "idle time lost",
            |line, _| *line.idle.lock().unwrap() = None,
            Reason::UserReturned,
        ),
        ("pause", |line, _| line.app.pause(), Reason::Paused),
        (
            "saved pause",
            |line, _| {
                line.app.store(|store| {
                    let mut preferences = store.preferences().unwrap();
                    preferences.scheduling = false;
                    store.set_preferences(&preferences).unwrap();
                })
            },
            Reason::Paused,
        ),
        (
            "queue off",
            |line, _| line.queue.switch(false).unwrap(),
            Reason::Paused,
        ),
        (
            "task paused",
            |line, id| line.queue.change(id, TaskChange::Pause).unwrap(),
            Reason::Paused,
        ),
        (
            "approval taken back",
            |line, id| line.queue.change(id, TaskChange::Cancel).unwrap(),
            ineligible,
        ),
        (
            "task removed",
            |line, id| line.queue.change(id, TaskChange::Remove).unwrap(),
            ineligible,
        ),
        ("deadline", |line, _| line.pass("06:00"), Reason::Expired),
        (
            "clock set back",
            |line, _| {
                line.clock.advance_timer(Duration::from_secs(600));
                line.clock.set_wall(clock_time("05:49"));
            },
            Reason::Expired,
        ),
        (
            "disconnect",
            |line, _| drop(line.app.refresher.switch(CODEX, false)),
            ineligible,
        ),
        (
            "another account",
            |line, _| {
                let other = json!("00000000-0000-4000-9000-000000000099");
                line.codex.set("/account/known/billing_account", other);
                line.app.refresher.refresh(CODEX).unwrap().wait();
            },
            ineligible,
        ),
        (
            "too little left",
            |line, _| {
                let used = format!("{SHORT}/reading/known/usage/percentage/used");
                line.codex.set(&used, json!(60.0));
                line.app.refresher.refresh(CODEX).unwrap().wait();
            },
            ineligible,
        ),
        ("quit", |line, _| line.runner.stop(), Reason::Interrupted),
    ];
    for (name, event, reason) in cases {
        let (line, tasks) = ready(&["one", "two"]);
        let line = Arc::new(line);
        let first = tasks[0];
        // The CLI has sent the text and waits for the answer.
        hook(&line.codex.sent, {
            let line = Arc::downgrade(&line);
            move || {
                let line = line.upgrade().unwrap();
                // Longer than the time between two complete checks.
                line.clock.advance_timer(Duration::from_secs(1));
                event(&line, first);
            }
        });
        line.runner.tick();
        assert_eq!(line.jobs(), 1, "{name}");
        let last = line.runs().last().copied();
        assert_eq!(last, Some((State::Uncertain, reason)), "{name}");
        assert!(line.queue.result(first).is_err(), "{name}");

        // The user goes away again. Neither task runs in this period.
        line.away(60);
        for _ in 0..3 {
            line.clock.advance_timer(Duration::from_secs(600));
            line.runner.tick();
        }
        assert_eq!(line.jobs(), 1, "{name}");
        let view = line.view();
        if let Some(task) = view.tasks.iter().find(|task| task.id == first) {
            assert_eq!(task.outcome, Some(TaskOutcome::Uncertain), "{name}");
            assert!(line.queue.approve(first, "").is_err());
        }
    }
}

/// Acceptance test (c).
#[test]
fn what_is_unknown_or_gone_before_a_run_lets_nothing_out() {
    type Event = fn(&Line, i64);
    // Before the app looks at all.
    let before: [(&str, Event); 3] = [
        ("no idle time", |line, _| *line.idle.lock().unwrap() = None),
        ("user is back", |line, _| line.away(19)),
        ("paused", |line, _| line.app.pause()),
    ];
    for (name, event) in before {
        let (line, tasks) = ready(&["one"]);
        event(&line, tasks[0]);
        let reads = line.codex.reads();
        line.runner.tick();
        assert_eq!((line.jobs(), line.codex.reads()), (0, reads), "{name}");
        assert!(line.runs().is_empty(), "{name}");
    }

    // During the reading that comes right before a run.
    let during: [(&str, Event); 7] = [
        ("input gone", |line, id| {
            line.queue.change(id, TaskChange::Remove).unwrap()
        }),
        ("input changed", |line, id| {
            let path = line.file("other", "another synthetic text");
            let pick = || Some(path.clone());
            line.queue.replace_input(id, &pick).unwrap();
        }),
        ("user is back", |line, _| line.away(0)),
        ("reserve reached", |line, _| {
            let used = format!("{WEEKLY}/reading/known/usage/percentage/used");
            line.codex.set(&used, json!(70.0));
        }),
        ("another account", |line, _| {
            let other = json!("00000000-0000-4000-9000-000000000099");
            line.codex.set("/account/known/billing_account", other);
        }),
        ("period over", |line, _| {
            line.window("inactive", json!({"missing": "not_reported"}))
        }),
        ("no answer", |line, _| {
            *line.codex.error.lock().unwrap() = Some(AdapterError::Timeout)
        }),
    ];
    for (name, event) in during {
        let (line, tasks) = ready(&["one"]);
        let line = Arc::new(line);
        hook(&line.codex.reading, {
            let (line, task) = (Arc::downgrade(&line), tasks[0]);
            move || event(&line.upgrade().unwrap(), task)
        });
        let reads = line.codex.reads();
        line.runner.tick();
        assert_eq!(line.jobs(), 0, "{name}");
        assert_eq!(line.codex.reads(), reads + 1, "{name}");
        assert!(line.runs().is_empty(), "{name}");
    }

    // A CLI without a limit for what one task can use.
    let clock = Arc::new(FakeClock::new(clock_time("05:50")));
    let dir = tempfile::tempdir().unwrap();
    let all: Permissions = (Permission::fake, JobPermission::fake);
    let (line, _) = ready_in(line_in(dir, clock, all, |_| false), &["one"]);
    assert_eq!((line.runner.tick(), line.jobs()), (None, 0));
    let reason = "The CLI has no confirmed limit for how much one task can use.";
    assert_eq!(line.reasons(0), [reason]);

    // A timeout that does not say what went out.
    let (line, tasks) = ready(&["one", "two"]);
    *line.codex.answered.lock().unwrap() = Ok(JobAnswer::Uncertain);
    line.runner.tick();
    line.clock.advance_timer(Duration::from_secs(600));
    line.runner.tick();
    assert_eq!(line.jobs(), 1);
    let last = line.runs().last().copied();
    assert_eq!(last, Some((State::Uncertain, Reason::UnknownDelivery)));
    let view = line.view();
    assert_eq!(view.tasks[0].id, tasks[0]);
    assert_eq!(view.tasks[0].outcome, Some(TaskOutcome::Uncertain));
}

/// Acceptance test (d), the reboot: the database as it is at each step, opened
/// by a new app.
#[test]
fn an_interrupted_task_does_not_run_again_after_a_reboot() {
    // Before the start of the CLI, and after its answer but before that is
    // saved.
    for step in 0..2 {
        let (line, _) = ready(&["one", "two"]);
        let copy = tempfile::tempdir().unwrap();
        let from = line.dir.path().join(DATABASE);
        let to = copy.path().join(DATABASE);
        std::fs::create_dir(to.parent().unwrap()).unwrap();
        let at = [&line.codex.sending, &line.codex.sent];
        hook(at[step], move || {
            let db = rusqlite::Connection::open(&from).unwrap();
            db.execute("VACUUM INTO ?", [to.to_str().unwrap()]).unwrap();
        });
        line.runner.tick();
        assert_eq!(line.jobs(), 1);

        let clock = Arc::new(FakeClock::new(clock_time("05:52")));
        let all: Permissions = (Permission::fake, JobPermission::fake);
        let next = line_in(copy, clock, all, |_| true);
        // Until the last run is closed, nothing starts.
        next.runner.tick();
        assert_eq!(next.view().tasks[0].outcome, Some(TaskOutcome::Uncertain));
        next.free();
        for time in ["05:53", "05:59", "06:04"] {
            next.pass(time);
            next.runner.tick();
        }
        assert_eq!(next.jobs(), 0, "step {step}");
        let rows = next.app.schedules.activity(&Filter::default(), 50).unwrap();
        let row = &rows.rows[0];
        assert_eq!(row.outcome, mms_storage::Outcome::Uncertain);
        assert!(row.why.reason.starts_with("The app closed"));
    }
}

#[test]
fn a_scheduled_start_goes_first_and_a_running_task_makes_room() {
    // A start is planned only for when no period runs. It is still planned for
    // 06:00 when the user starts one.
    let line = line();
    let plan = |line: &Line| {
        line.window("inactive", json!({"missing": "not_reported"}));
        line.app.refresher.refresh(CODEX).unwrap().wait();
        line.app.dispatcher.tick();
        line.window("active", json!({"known": "2026-01-01T06:20:00Z"}));
        line.app.refresher.refresh(CODEX).unwrap().wait();
    };
    line.queue.switch(true).unwrap();
    plan(&line);
    line.add(TaskKind::ReviewDiff, "one");
    let start = line.app.setups.lock().unwrap()[0].clone();
    line.runner.tick();
    assert_eq!(line.jobs(), 0);
    assert_eq!(line.reasons(0), ["A scheduled request comes first."]);

    // It is planned while the task runs, for now.
    line.free();
    let line = Arc::new(line);
    hook(&line.codex.sent, {
        let line = Arc::downgrade(&line);
        move || {
            let line = line.upgrade().unwrap();
            let mut start = start.clone();
            start.start = Start::Manual {
                minute: 5 * 60 + 50,
            };
            line.app.setups.lock().unwrap().push(start);
            // It is due, and waits on its own thread for the task.
            plan(&line);
            line.clock.advance_timer(Duration::from_secs(1));
        }
    });
    line.runner.tick();
    line.app.dispatcher.settle();
    line.app.tick();
    let stopped = (State::Uncertain, Reason::Ineligible);
    assert_eq!((line.jobs(), line.runs().contains(&stopped)), (1, true));
    // Then the start was judged. A period runs already, so it has no use.
    assert!(line.app.blocked().contains(&Why::WindowActive));
    assert_eq!(line.codex.requests(), 0);
}

/// The loop itself, on its own thread, woken and stopped.
#[test]
fn the_loop_of_the_queue_wakes_and_stops() {
    let (line, tasks) = ready(&["one"]);
    line.queue.change(tasks[0], TaskChange::Pause).unwrap();
    let (sent, wait) = mpsc::channel();
    let sent = Mutex::new(sent);
    hook(&line.codex.sent, move || {
        sent.lock().unwrap().send(()).unwrap()
    });
    line.runner.start().unwrap();
    line.queue.change(tasks[0], TaskChange::Resume).unwrap();
    line.runner.wake();
    wait.recv_timeout(Duration::from_secs(10)).unwrap();
    line.runner.stop();
    assert_eq!(line.jobs(), 1);
}
