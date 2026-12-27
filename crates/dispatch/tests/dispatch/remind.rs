//! Reminders, Activity and the report. No test shows a real notification.
use super::schedules::{Desk, desk_with};
use super::*;
use mms_dispatch::{Access, Chosen, Form, Notifier, Reminders};
use mms_storage::{Filter, Outcome as Became, Remind};
use std::panic::{AssertUnwindSafe, catch_unwind};

struct Screen {
    access: Access,
    crash: bool,
    asked: AtomicUsize,
    shown: Mutex<Vec<String>>,
}

impl Notifier for Screen {
    fn access(&self) -> Access {
        self.access
    }
    fn ask(&self) {
        self.asked.fetch_add(1, SeqCst);
    }
    fn show(&self, title: &str, body: &str) -> bool {
        assert!(!self.crash, "crash after the claim");
        let taken = matches!(self.access, Access::Granted | Access::Unknown);
        if taken {
            self.shown.lock().unwrap().push(format!("{title}: {body}"));
        }
        taken
    }
}

/// The reminders of one running app.
struct Desktop {
    screen: Arc<Screen>,
    reminders: Arc<Reminders>,
    changed: Arc<AtomicUsize>,
}

fn desktop_with(app: &App, access: Access, crash: bool) -> Desktop {
    let screen = Arc::new(Screen {
        access,
        crash,
        asked: AtomicUsize::new(0),
        shown: Mutex::default(),
    });
    let changed = Arc::new(AtomicUsize::new(0));
    let count = changed.clone();
    let reminders = Reminders::new(app.schedules.clone(), screen.clone(), move || {
        count.fetch_add(1, SeqCst);
    });
    Desktop {
        screen,
        reminders,
        changed,
    }
}

fn desktop(app: &App) -> Desktop {
    desktop_with(app, Access::Unknown, false)
}

impl Desktop {
    fn tick(&self) -> usize {
        self.reminders.tick();
        self.count()
    }
    fn count(&self) -> usize {
        self.screen.shown.lock().unwrap().len()
    }
    fn events(&self) -> Vec<Remind> {
        self.reminders.notices().iter().map(|n| n.event).collect()
    }
}

impl Desk {
    /// Looks at every minute until `end`, and says when a reminder came.
    fn minutes_until(&self, desktop: &Desktop, end: &str) -> Vec<String> {
        let mut times = vec![];
        while self.clock.now().value() < clock_time(end).value() {
            let before = desktop.count();
            if desktop.tick() > before {
                times.push(String::from(self.clock.now()));
            }
            let minute = Duration::from_secs(60);
            self.clock.advance_timer(minute);
            self.clock.set_wall(self.clock.now().after(minute));
        }
        times
    }
    fn quiet(&self, desktop: &Desktop, start: &str, end: &str) {
        let quiet = Some((start.to_owned(), end.to_owned()));
        let details = false;
        assert!(desktop.reminders.choose(&Chosen { quiet, details }));
    }
    fn reminder_at(&self) -> Option<UtcInstant> {
        let reminder = self.current().reminder.unwrap();
        assert_eq!(reminder.next.is_some(), reminder.why.is_none());
        reminder.next.map(|next| next.at)
    }
    fn read(&self) {
        self.app.refresher.refresh(CODEX).unwrap().wait();
    }
}

/// As a release build is today: the lock is closed, and everything is paused.
fn by_hand(now: &str, edit: impl Fn(&mut Form)) -> Desk {
    let desk = desk_with(now, Permission::of);
    desk.save(|form| {
        form.request = Some("07:00".into());
        form.reminder = true;
        edit(form);
    });
    desk.app.pause();
    desk.app.store(|store| {
        let mut preferences = store.preferences().unwrap();
        preferences.scheduling = false;
        store.set_preferences(&preferences).unwrap();
    });
    desk
}

#[test]
fn reminds_once_while_nothing_can_be_sent() {
    let desk = by_hand("05:50", |_| ());
    let reads = desk.codex.reads();
    let desktop = desktop(&desk.app);
    assert_eq!(desk.reminder_at(), Some(clock_time("07:00")));
    assert_eq!(desktop.tick(), 0);
    let times = desk.minutes_until(&desktop, "2026-01-02T00:00:00Z");
    assert_eq!(times, ["2026-01-01T07:00:00Z"]);
    let next = Some(clock_time("2026-01-02T07:00:00Z"));
    assert_eq!(desk.reminder_at(), next);

    // Nothing was read, sent, claimed or listed for it.
    assert_eq!((desk.codex.reads(), desk.codex.requests()), (reads, 0));
    assert!(desk.app.history(desk.pool()).is_empty());
    let rows = desk.app.schedules.activity(&Filter::default(), 50).unwrap();
    assert!(rows.rows.is_empty());
    assert_eq!(desktop.screen.asked.load(SeqCst), 0);
}

#[test]
fn the_message_in_the_app_goes_when_it_is_of_no_use() {
    let desk = by_hand("07:00", |_| ());
    let desktop = desktop(&desk.app);
    desktop.tick();
    let notice = desktop.reminders.notices().remove(0);
    assert_eq!((notice.event, &*notice.at.time), (Remind::Start, "07:00"));
    assert!(notice.handed);
    assert_eq!(desktop.changed.load(SeqCst), 1);
    let choices = desktop.reminders.choices().unwrap();
    let kept = json!({ "notices": [notice], "choices": choices });
    fixture("reminders-v1", &kept);
    desk.clock.set_wall(clock_time("09:00"));
    desktop.tick();
    assert!(desktop.reminders.notices().is_empty());
    assert_eq!(desktop.changed.load(SeqCst), 2);
}

#[test]
fn a_restart_or_a_crash_before_display_never_repeats_it() {
    let desk = by_hand("07:00", |_| ());
    let crashing = desktop_with(&desk.app, Access::Granted, true);
    let crashed = catch_unwind(AssertUnwindSafe(|| crashing.reminders.tick()));
    assert!(crashed.is_err());
    // The next launch, with a new store and later on the same day.
    let next = app_with(desk.dir.path(), &desk.clock, &[&desk.codex], Permission::of);
    let desktop = desktop(&next);
    assert_eq!(desktop.tick(), 0);
    // The clock is set back.
    desk.clock.set_wall(clock_time("06:59"));
    assert_eq!(desktop.tick(), 0);
    desk.clock.set_wall(clock_time("07:01"));
    assert_eq!(desktop.tick(), 0);
    // A changed schedule does not bring it back either.
    desk.save(|form| {
        form.request = Some("07:30".into());
        form.reminder = true;
    });
    desk.clock.set_wall(clock_time("07:30"));
    assert_eq!(desktop.tick(), 0);
    desk.clock.set_wall(clock_time("2026-01-02T07:30:00Z"));
    assert_eq!(desktop.tick(), 1);
}

#[test]
fn two_copies_of_the_app_show_one() {
    let desk = by_hand("07:00", |_| ());
    let other = app_with(desk.dir.path(), &desk.clock, &[&desk.codex], Permission::of);
    let all = [desktop(&desk.app), desktop(&other)];
    let barrier = Barrier::new(2);
    std::thread::scope(|scope| {
        for desktop in &all {
            scope.spawn(|| {
                barrier.wait();
                desktop.tick();
            });
        }
    });
    assert_eq!(all[0].tick() + all[1].tick(), 1);
}

#[test]
fn a_claim_that_cannot_be_saved_shows_nothing_yet() {
    let desk = by_hand("07:00", |_| ());
    let desktop = desktop(&desk.app);
    desk.sql("CREATE TRIGGER no BEFORE INSERT ON reminders BEGIN SELECT RAISE(ABORT,'full'); END");
    assert_eq!(desktop.tick(), 0);
    assert!(desktop.reminders.notices().is_empty());
    desk.sql("DROP TRIGGER no");
    assert_eq!(desktop.tick(), 1);
}

#[test]
fn after_sleep_there_is_one_at_most_and_only_if_it_helps() {
    // Three days asleep, awake early enough.
    let desk = by_hand("05:50", |form| form.weekdays = [true; 7]);
    let desktop = desktop(&desk.app);
    desktop.tick();
    desk.clock.set_wall(clock_time("2026-01-04T07:40:00Z"));
    assert_eq!(desktop.tick(), 1);
    assert_eq!(desktop.tick(), 1);
    // Awake after work has started.
    desk.clock.set_wall(clock_time("2026-01-06T09:00:00Z"));
    assert_eq!(desktop.tick(), 1);
}

#[test]
fn a_free_a_skipped_and_a_finished_day_have_none() {
    let desk = by_hand("05:50", |form| {
        form.days_off = vec!["2026-01-01".into()];
    });
    let screen = desktop(&desk.app);
    let next = "2026-01-02T07:00:00Z";
    assert_eq!(desk.reminder_at(), Some(clock_time(next)));
    assert_eq!(desk.minutes_until(&screen, "12:00"), [""; 0]);

    let desk = by_hand("05:50", |_| ());
    desk.app.skip(desk.pool()).unwrap();
    let screen = desktop(&desk.app);
    assert_eq!(desk.reminder_at(), Some(clock_time(next)));
    assert_eq!(desk.minutes_until(&screen, "12:00"), [""; 0]);

    // The app sent it, and was paused afterwards.
    let desk = desk_with("06:50", Permission::fake);
    desk.save(|form| form.reminder = true);
    let desk = desk.confirmed();
    let screen = desktop(&desk.app);
    let told = desk.current().reminder.unwrap();
    assert!(told.next.is_none() && told.why.is_some());
    desk.app.at("07:00");
    assert_eq!(desk.codex.requests(), 1);
    desk.app.pause();
    assert_eq!(desk.minutes_until(&screen, "09:00"), [""; 0]);
}

#[test]
fn a_time_that_was_chosen_needs_no_limits() {
    for automatic in [false, true] {
        let desk = by_hand("05:50", |form| {
            if automatic {
                form.request = None;
            }
        });
        desk.codex.set(
            &format!("{SHORT}/period"),
            json!({"missing": "not_reported"}),
        );
        desk.read();
        let desktop = desktop(&desk.app);
        let shown = desk.current().reminder.unwrap();
        let times = desk.minutes_until(&desktop, "09:30");
        if automatic {
            assert!(shown.why.unwrap().instead.contains("Choose a time"));
            assert_eq!(times, [""; 0]);
        } else {
            assert_eq!(shown.next.unwrap().time, "07:00");
            assert_eq!(times, ["2026-01-01T07:00:00Z"]);
        }
    }
}

/// The page, the preview and the reminder say the same time.
#[test]
fn a_time_that_the_app_finds_is_the_one_of_the_preview() {
    let desk = by_hand("05:50", |form| form.request = None);
    let preview = desk.current().preview.unwrap().days.remove(0);
    assert_eq!(desk.reminder_at(), Some(preview.request.unwrap().at));
    let desktop = desktop(&desk.app);
    let times = desk.minutes_until(&desktop, "09:30");
    assert_eq!(times, ["2026-01-01T07:00:00Z"]);
}

#[test]
fn quiet_hours_hold_a_reminder_until_they_end_or_drop_it() {
    let cases = [
        // Over midnight. The end is still useful.
        ("22:00", "07:30", Some("07:30")),
        // Work has started by then.
        ("22:00", "09:00", None),
        ("06:59", "07:01", Some("07:01")),
        // The end itself is not quiet any more.
        ("22:00", "07:00", Some("07:00")),
        ("07:01", "06:59", Some("07:00")),
    ];
    for (start, end, expected) in cases {
        let desk = by_hand("05:50", |_| ());
        let desktop = desktop(&desk.app);
        desk.quiet(&desktop, start, end);
        let expected = expected.map(clock_time);
        let shown = desk.current().reminder.unwrap();
        assert_eq!(shown.next.map(|next| next.at), expected, "{start} {end}");
        let times = desk.minutes_until(&desktop, "10:00");
        let expected: Vec<_> = expected.map(String::from).into_iter().collect();
        assert_eq!(times, expected, "{start} {end}");
    }
}

#[test]
fn quiet_hours_follow_the_clock_of_the_schedule() {
    // The clock goes from 02:00 to 03:00, and back from 03:00 to 02:00.
    let cases = [
        ("2026-03-28T20:00:00Z", "2026-03-29T04:30:00Z"),
        ("2026-10-24T20:00:00Z", "2026-10-25T05:30:00Z"),
    ];
    for (now, expected) in cases {
        let desk = by_hand(now, |form| {
            form.weekdays = [true; 7];
            form.zone = "Europe/Berlin".into();
            form.request = Some("02:30".into());
            (form.start, form.end) = ("08:00".into(), "17:00".into());
        });
        desk.codex.set(
            &format!("{SHORT}/period"),
            json!({"missing": "not_reported"}),
        );
        desk.read();
        let desktop = desktop(&desk.app);
        desk.quiet(&desktop, "22:00", "06:30");
        assert_eq!(desk.reminder_at(), Some(clock_time(expected)));
        let end = &expected.replace(":30:", ":59:");
        assert_eq!(desk.minutes_until(&desktop, end), [expected]);
    }
}

#[test]
fn quiet_hours_that_are_not_possible_are_refused() {
    let desk = by_hand("05:50", |_| ());
    let desktop = desktop(&desk.app);
    for (start, end) in [("22:00", "22:00"), ("24:00", "07:00"), ("", "7:00")] {
        let quiet = Some((start.into(), end.into()));
        let details = true;
        assert!(!desktop.reminders.choose(&Chosen { quiet, details }));
    }
    let choices = desktop.reminders.choices().unwrap();
    assert!(choices.quiet.is_none() && !choices.details);
}

#[test]
fn without_notifications_the_app_still_says_it() {
    for access in [Access::Denied, Access::NoService] {
        let desk = by_hand("07:00", |_| ());
        let desktop = desktop_with(&desk.app, access, false);
        assert_eq!(desktop.tick(), 0);
        let notices = desktop.reminders.notices();
        assert_eq!(notices.len(), 1);
        assert!(!notices[0].handed);
        assert_eq!(desktop.reminders.choices().unwrap().access, access);
        assert!(desktop.reminders.dismiss(notices[0].number).is_empty());
        desktop.tick();
        assert!(desktop.reminders.notices().is_empty());
    }
}

#[test]
fn denied_over_midnight_in_quiet_hours_and_after_a_restart_there_is_one() {
    let desk = by_hand("2025-12-31T21:00:00Z", |_| ());
    let first = desktop_with(&desk.app, Access::Denied, false);
    desk.quiet(&first, "22:00", "07:30");
    for time in ["2025-12-31T23:59:00Z", "00:01", "07:00"] {
        desk.clock.set_wall(clock_time(time));
        first.tick();
        assert!(first.events().is_empty(), "{time}");
    }
    desk.clock.set_wall(clock_time("07:30"));
    first.tick();
    first.tick();
    assert_eq!(first.events(), [Remind::Start]);
    // Allowed since then, and launched again.
    let next = app_with(desk.dir.path(), &desk.clock, &[&desk.codex], Permission::of);
    let again = desktop(&next);
    assert_eq!(again.tick(), 0);
    assert!(again.events().is_empty());
}

/// With reminders off, the rest goes on.
#[test]
fn schedules_run_without_reminders() {
    let desk = desk_with("06:50", Permission::fake);
    desk.save(|_| ());
    let desk = desk.confirmed();
    let desktop = desktop_with(&desk.app, Access::Denied, false);
    desk.app.at("07:00");
    desktop.tick();
    assert_eq!(desk.codex.requests(), 1);
    assert!(desktop.reminders.notices().is_empty());
    let rows = desk.app.schedules.activity(&Filter::default(), 50).unwrap();
    assert_eq!(rows.rows.len(), 1);
}

#[test]
fn a_request_that_is_blocked_reminds_once_and_is_listed() {
    let desk = desk_with("06:50", Permission::fake);
    desk.save(|form| form.reminder = true);
    let desk = desk.confirmed();
    let desktop = desktop(&desk.app);
    let used = format!("{WEEKLY}/reading/known/usage/percentage/used");
    desk.codex.set(&used, json!(95.0));
    assert_eq!(desktop.tick(), 0);
    desk.app.at("07:00").at("07:05");
    assert_eq!(desk.codex.requests(), 0);
    desktop.tick();
    assert_eq!(desktop.tick(), 1);
    assert_eq!(desktop.events(), [Remind::Blocked]);

    let rows = desk.app.schedules.activity(&Filter::default(), 50).unwrap();
    assert_eq!(rows.rows.len(), 1);
    let row = &rows.rows[0];
    assert_eq!(
        (row.outcome, &*row.planned.time),
        (Became::Skipped, "07:00")
    );
    assert_eq!(row.why.reason, "A usage limit has reached your reserve.");
    assert!(row.sent.is_none() && row.reset.is_none());
}

#[test]
fn an_expired_sign_in_is_told_until_it_is_solved() {
    let desk = by_hand("05:50", |_| ());
    let desktop = desktop(&desk.app);
    *desk.codex.error.lock().unwrap() = Some(AdapterError::ExpiredLogin);
    desk.read();
    let times = desk.minutes_until(&desktop, "07:30");
    assert_eq!(times, ["2026-01-01T07:00:00Z"]);
    assert_eq!(desktop.events(), [Remind::SignIn]);
    *desk.codex.error.lock().unwrap() = None;
    desk.clock.advance_timer(Duration::from_secs(3600));
    desk.read();
    // Signed in again, there is still time for the first message.
    desktop.tick();
    assert_eq!(desktop.events(), [Remind::Start]);
}

#[test]
fn a_reset_during_work_is_told_shortly_before() {
    let desk = by_hand("08:00", |_| ());
    let set = |path: &str, value| desk.codex.set(&format!("{SHORT}/{path}"), value);
    set("reading/known/window", json!("active"));
    set("reset_at", json!({"known": "2026-01-01T12:00:00Z"}));
    desk.read();
    let desktop = desktop(&desk.app);
    desk.minutes_until(&desktop, "11:49");
    let before = desktop.count();
    let times = desk.minutes_until(&desktop, "13:00");
    assert_eq!(times, ["2026-01-01T11:50:00Z"]);
    assert_eq!(desktop.count(), before + 1);
    let shown = desktop.screen.shown.lock().unwrap();
    assert!(shown.last().unwrap().contains("resets soon"));
}

/// A task that ran at 08:00 in Tokyo on the next day until the user came back.
fn queued_task(desk: &Desk) -> mms_dispatch::Row {
    use mms_storage::{Run, TaskInput, TaskJob, TaskKind};
    let job = TaskJob {
        kind: TaskKind::SummarizeReport,
        provider: CODEX,
        pool: desk.pool(),
        minutes: 10,
    };
    let input = TaskInput {
        file: "synthetic.txt".into(),
        body: "synthetic".into(),
    };
    let now = clock_time("2026-01-03T23:00:00Z");
    desk.app.store(|store| {
        store.switch_queue(true).unwrap();
        let task = store.add_task(&job, &input).unwrap();
        store.approve_task(task, "digest").unwrap();
        let run = Run {
            task,
            digest: "digest",
            job,
            reset: clock_time("2026-01-03T23:30:00Z"),
            until: clock_time("2026-01-03T23:10:00Z"),
            work_date: date!(2026 - 01 - 04),
            zone: "Asia/Tokyo",
        };
        let id = store.claim_job(&run, now).unwrap().unwrap();
        store.dispatch_job(id, &run, now).unwrap();
        let (state, reason) = (State::Uncertain, Reason::UserReturned);
        store
            .finish_job(id, task, state, reason, now, None)
            .unwrap();
    });
    let one = desk.app.schedules.activity(&Filter::default(), 1).unwrap();
    assert!(one.rows[0].why.reason.starts_with("The computer was used"));
    one.rows[0].clone()
}

/// One day of each kind, compared with the ledger.
#[test]
fn activity_is_what_the_ledger_says_in_local_time() {
    let zone = "Asia/Tokyo";
    let desk = desk_with("2025-12-31T21:50:00Z", Permission::fake);
    *desk.codex.receipt.lock().unwrap() = Ok(Receipt::Accepted {
        reset_at: Some(clock_time("2026-01-01T03:00:00Z")),
    });
    desk.save(|form| {
        form.zone = zone.into();
        form.weekdays = [true; 7];
        form.request = Some("07:00".into());
    });
    let desk = desk.confirmed();
    // 07:00 in Tokyo.
    desk.app.at("2025-12-31T22:00:00Z");
    // The app crashes while the CLI works, and before that it was read.
    let crash = |state: State, start: &str, day| {
        let slot = mms_storage::Slot {
            pool: desk.pool(),
            kind: mms_storage::Action::Start,
            start: clock_time(start),
            until: clock_time(start).after(Duration::from_secs(7200)),
            revision: desk.current().revision,
            work_date: day,
        };
        desk.app.store(|store| {
            let id = store.claim(slot, clock_time(start)).unwrap().unwrap();
            if state == State::Dispatching {
                let reason = Reason::Approved;
                store
                    .transition(id, state, clock_time(start), reason)
                    .unwrap();
            }
        });
    };
    crash(
        State::Dispatching,
        "2026-01-01T22:00:00Z",
        date!(2026 - 01 - 02),
    );
    crash(
        State::Claimed,
        "2026-01-02T22:00:00Z",
        date!(2026 - 01 - 03),
    );
    desk.app
        .store(|store| store.reconcile(clock_time("2026-01-02T23:00:00Z")))
        .unwrap();

    let all = desk.app.schedules.activity(&Filter::default(), 50).unwrap();
    let rows: Vec<_> = all
        .rows
        .iter()
        .map(|row| {
            assert_eq!((&*row.zone, &*row.planned.time), (zone, "07:00"));
            let time = |moment: &Option<mms_dispatch::Moment>| {
                moment.as_ref().map(|m| format!("{} {}", m.date, m.time))
            };
            (
                &*row.work_date,
                row.outcome,
                time(&row.sent),
                time(&row.reset),
            )
        })
        .collect();
    let some = |text: &str| Some(text.to_owned());
    assert_eq!(
        rows,
        [
            ("2026-01-03", Became::Skipped, None, None),
            (
                "2026-01-02",
                Became::Uncertain,
                some("2026-01-02 07:00"),
                None
            ),
            (
                "2026-01-01",
                Became::Confirmed,
                some("2026-01-01 07:00"),
                some("2026-01-01 12:00")
            ),
        ]
    );
    // Each row is one attempt, and says what its last entry says.
    for (row, day) in all.rows.iter().zip([
        date!(2026 - 01 - 03),
        date!(2026 - 01 - 02),
        date!(2026 - 01 - 01),
    ]) {
        desk.app.store(|store| {
            let attempts = store.attempts(desk.pool(), day).unwrap();
            assert_eq!(attempts.len(), 1);
            let history = store.history(attempts[0]).unwrap();
            let sent = history.iter().find(|t| t.state == State::Dispatching);
            assert_eq!(row.sent.as_ref().map(|m| m.at), sent.map(|t| t.at));
            let state = history.last().unwrap().state;
            let same = match row.outcome {
                Became::Skipped => State::Skipped,
                Became::Uncertain => State::Uncertain,
                _ => State::Accepted,
            };
            assert_eq!(state, same);
        });
    }
    // Filters and "load more" work in Rust.
    let filter = |outcome, from: Option<&str>| Filter {
        outcome,
        from: from.map(Into::into),
        ..Filter::default()
    };
    let list = |filter: &Filter, limit| desk.app.schedules.activity(filter, limit);
    let uncertain = list(&filter(Some(Became::Uncertain), None), 50).unwrap();
    assert_eq!(uncertain.rows, [all.rows[1].clone()]);
    assert_eq!(
        list(&filter(None, Some("2026-01-02")), 50)
            .unwrap()
            .rows
            .len(),
        2
    );
    let first = list(&Filter::default(), 1).unwrap();
    assert!(first.more && first.rows == all.rows[..1]);
    assert_eq!(list(&filter(None, Some("yesterday")), 50), None);

    // The window's tests also have a queued task, in a list of its own.
    let task = queued_task(&desk);
    let rows = desk.app.schedules.activity(&Filter::default(), 50).unwrap();
    assert!(rows.rows[1..] == all.rows && rows.rows[0] == task);
    fixture("activity-v1", &json!({"starts": all, "tasks": [task]}));

    // Clearing history leaves what prevents a second request.
    assert!(desk.app.schedules.clear());
    assert_eq!(list(&Filter::default(), 50).unwrap().rows.len(), 4);
}

#[test]
fn nothing_private_leaves_the_app() {
    let markers = [
        "person@example.test",
        "/home/marker",
        "marker-secret",
        "marker words",
    ];
    let seeded = markers.join(" ");
    let desk = by_hand("05:50", |form| form.message = seeded.clone());
    for path in ["/label", "/plan", "/installation/cli_version"] {
        desk.codex.set(path, json!({"known": seeded}));
    }
    desk.codex.set(
        &format!("{WEEKLY}/scope"),
        json!({"known": {"model_group": seeded}}),
    );
    desk.read();
    desk.app.store(|store| {
        let block = mms_storage::Block {
            pool: desk.pool(),
            work_date: date!(2025 - 12 - 30),
            provider: CODEX,
            zone: "Asia/Tokyo".into(),
            planned: clock_time("05:00"),
            at: clock_time("05:00"),
            reason: seeded.clone(),
        };
        store.block(&block).unwrap();
    });
    let desktop = desktop(&desk.app);
    let private = desk.app.schedules.report(Access::Unknown);
    let details = true;
    let mut texts = vec![private.clone()];
    desk.clock.set_wall(clock_time("07:00"));
    desktop.tick();
    let first = desktop.screen.shown.lock().unwrap()[0].clone();
    // The default does not even name the CLI.
    assert!(!first.contains("Codex") && !first.contains("07:00"));
    assert!(desktop.reminders.choose(&Chosen {
        quiet: None,
        details
    }));
    desk.clock.set_wall(clock_time("2026-01-02T07:00:00Z"));
    desktop.tick();
    let shown = desktop.screen.shown.lock().unwrap().clone();
    assert!(shown[1].contains("Codex") && shown[1].contains("07:00"));
    texts.extend(shown);
    let events = desk.app.events.lock().unwrap();
    texts.push(serde_json::to_string(&*events).unwrap());
    let rows = desk.app.schedules.activity(&Filter::default(), 50).unwrap();
    texts.extend(rows.rows.iter().map(|row| format!("{:?}", row.why)));
    let pool = desk.pool();
    let mut secrets: Vec<String> = markers.map(Into::into).into();
    secrets.push(pool.account.billing_account.0.to_string());
    secrets.push(pool.allowance.0.to_string());
    for text in &texts {
        for secret in &secrets {
            assert!(!text.contains(secret), "{secret} in {text}");
        }
    }
    // Neither the zone nor any time of the schedule is in the report.
    for word in ["UTC", "Tokyo", "07:00", "09:00", "2026", "2025"] {
        assert!(!private.contains(word), "{word} in {private}");
    }
    assert!(private.contains("CLI version: not recognized"));
    assert!(private.contains("blocked (unknown): 1"));
}

#[test]
fn the_report_has_only_these_lines() {
    let desk = by_hand("05:50", |_| ());
    desk.codex
        .set("/installation/cli_version", json!({"known": "1.20.3"}));
    desk.read();
    let report = desk.app.schedules.report(Access::Denied);
    let (os, arch) = (std::env::consts::OS, std::env::consts::ARCH);
    let version = env!("CARGO_PKG_VERSION");
    let expected = format!(
        "MilkMySub diagnostics
App version: {version}
System: {os} {arch}
Notifications: denied
Scheduling paused: yes

Codex
  Capabilities: discover yes, inspect yes, refresh yes, execute yes, link no
  Automatic sending allowed: no
  Connected: yes
  Last problem: none
  CLI version: 1.20.3
  Start evidence: verified
  Sign-in: subscription
  Limits 1: short, weekly
  Limits 2: monthly

Requests: 0
"
    );
    assert_eq!(report, expected);
}

#[test]
fn old_reasons_expire_while_the_app_runs() {
    let desk = by_hand("05:50", |_| ());
    let desktop = desktop(&desk.app);
    desktop.tick();
    desk.app.store(|store| {
        let block = mms_storage::Block {
            pool: desk.pool(),
            work_date: date!(2025 - 12 - 01),
            provider: CODEX,
            zone: "UTC".into(),
            planned: clock_time("2025-12-01T07:00:00Z"),
            at: clock_time("2025-12-01T07:00:00Z"),
            reason: "paused".into(),
        };
        store.block(&block).unwrap();
    });
    let count = || {
        let rows = desk.app.schedules.activity(&Filter::default(), 50);
        rows.unwrap().rows.len()
    };
    assert_eq!(count(), 1);
    assert!(desk.app.schedules.keep_for(90));
    assert_eq!(count(), 1);
    desktop.tick();
    assert_eq!(count(), 1);
    desk.clock.advance_timer(Duration::from_secs(3600));
    desk.clock.set_wall(clock_time("2026-04-01T06:00:00Z"));
    desktop.tick();
    assert_eq!(count(), 0);
}

/// Waits for the loop, not for time.
#[test]
fn the_reminder_loop_wakes_and_stops() {
    let desk = by_hand("06:59", |_| ());
    let (told, notified) = mpsc::channel();
    let screen = Arc::new(Screen {
        access: Access::Granted,
        crash: false,
        asked: AtomicUsize::new(0),
        shown: Mutex::default(),
    });
    let told = Mutex::new(told);
    let reminders = Reminders::new(desk.app.schedules.clone(), screen, move || {
        told.lock().unwrap().send(()).unwrap();
    });
    reminders.start().unwrap();
    desk.clock.set_wall(clock_time("07:00"));
    reminders.wake();
    notified.recv_timeout(Duration::from_secs(20)).unwrap();
    let weak = Arc::downgrade(&reminders);
    reminders.stop();
    drop(reminders);
    while weak.upgrade().is_some() {
        std::thread::yield_now();
    }
}
