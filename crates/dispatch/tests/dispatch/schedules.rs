//! The schedules behind the window, together with the loop that runs them.
use super::*;
use mms_dispatch::{Current, Form, Free, Pause as Break, Refused, Subscription};

const HI: &str = "synthetic hello";

pub struct Desk {
    pub dir: TempDir,
    pub clock: Arc<FakeClock>,
    pub codex: Arc<Cli>,
    pub app: App,
}

pub fn desk_with(now: &str, permission: fn(ProviderId) -> Permission) -> Desk {
    let dir = tempfile::tempdir().unwrap();
    let clock = Arc::new(FakeClock::new(clock_time(now)));
    let codex = Cli::new(CODEX, 0, &clock);
    let app = app_with(dir.path(), &clock, &[&codex], permission);
    app.saved.store(true, SeqCst);
    Desk {
        dir,
        clock,
        codex,
        app,
    }
}

/// Thursday, with what an app before this one has saved.
fn desk() -> Desk {
    desk_with("05:50", Permission::fake)
}

fn at(text: &str) -> Option<UtcInstant> {
    Some(clock_time(text))
}

impl App {
    fn subscription(&self, pool: PoolId) -> Subscription {
        let mut all = self.schedules.view().subscriptions.into_iter();
        all.find(|subscription| subscription.pool == pool).unwrap()
    }
    fn current(&self, pool: PoolId) -> Current {
        self.subscription(pool).saved.unwrap()
    }
    fn revision(&self, pool: PoolId) -> u32 {
        self.subscription(pool).saved.map_or(0, |s| s.revision)
    }
    fn save(&self, pool: PoolId, form: &Form) -> u32 {
        let base = self.revision(pool);
        self.schedules.save(pool, base, form).ok().unwrap()
    }
    /// Confirms what is shown, as a user does.
    fn enable(&self, pool: PoolId) -> Result<u32, Refused> {
        let shown = self.current(pool);
        let first = shown.next.map_or(self.clock.now(), |next| next.request.at);
        self.schedules.enable(pool, shown.revision, first)
    }
    pub fn skip(&self, pool: PoolId) -> Result<u32, Refused> {
        let shown = self.current(pool);
        let day = shown.next.unwrap().work_date;
        self.schedules.skip(pool, shown.revision, &day)
    }
    /// The first start that the loop announced.
    fn planned(&self) -> Option<UtcInstant> {
        let changes = self.changes().into_iter();
        let starts = changes.filter_map(|change| match change {
            Change::Planned { start } => start,
            _ => None,
        });
        starts.min_by_key(|start| start.value())
    }
}

impl Desk {
    pub fn pool(&self) -> PoolId {
        self.codex.pool()
    }
    /// Monday to Friday, 09:00 to 18:00, with three hours to the limit.
    fn form(&self) -> Form {
        let mut form = self.app.subscription(self.pool()).form;
        form.weekdays = [true, true, true, true, true, false, false];
        form.end = "18:00".into();
        form.active_minutes = "180".into();
        form.message = HI.into();
        form
    }
    pub fn save(&self, change: impl Fn(&mut Form)) -> u32 {
        let mut form = self.form();
        change(&mut form);
        self.app.save(self.pool(), &form)
    }
    /// A confirmed schedule with its first start at 07:00.
    fn on(self) -> Self {
        self.save(|_| ());
        self.confirmed()
    }
    pub fn confirmed(self) -> Self {
        self.app.enable(self.pool()).unwrap();
        self.app.tick();
        self
    }
    pub fn current(&self) -> Current {
        self.app.current(self.pool())
    }
    pub fn sql(&self, sql: &str) {
        let db = rusqlite::Connection::open(self.dir.path().join(DATABASE)).unwrap();
        db.execute_batch(sql).unwrap();
    }
}

fn fields(refused: Refused) -> Vec<String> {
    let Refused::Problems(problems) = refused else {
        panic!("{refused:?}");
    };
    problems.into_iter().map(|problem| problem.field).collect()
}

/// A five-hour period with observations every five minutes from first use.
fn session(desk: &Desk, date: &str, minutes: u64, edit: impl Fn(u64, &mut Meter)) {
    let mut snapshot = desk.codex.snapshot();
    let first = instant(&format!("{date}T09:00:00Z"));
    desk.app.store(|store| {
        for minute in (0..=minutes).step_by(5) {
            let at = first.after(Duration::from_secs(minute * 60));
            snapshot.observed_at = Field::Known(at);
            let Field::Known(pools) = &mut snapshot.pools else {
                panic!()
            };
            pools.truncate(1);
            let Field::Known(meters) = &mut pools[0].meters else {
                panic!()
            };
            meters.truncate(1);
            let meter = &mut meters[0];
            meter.observed_at = Field::Known(at);
            meter.reset_at = Field::Known(first.after(Duration::from_secs(5 * 3600)));
            meter.reading = Field::Known(Reading {
                usage: Usage::Percentage {
                    used: (100.0 * minute as f64 / minutes as f64).try_into().unwrap(),
                    native: Field::Missing(Missing::NotReported),
                },
                window: if minute == minutes {
                    Window::Exhausted
                } else {
                    Window::Active
                },
            });
            edit(minute, meter);
            store.record(&snapshot).unwrap();
        }
    });
}

#[test]
fn learning_compares_the_same_workweek_without_a_read_or_a_change() {
    let desk = desk();
    let reads = desk.codex.reads();
    let pool = desk.pool();
    let mut form = desk.form();
    form.active_minutes = "300".into();
    let schedules = &desk.app.schedules;
    let learn = |form: &Form| {
        schedules
            .preview_edit(pool, form, true)
            .unwrap()
            .learning
            .unwrap()
    };
    for day in [22, 23, 24, 25] {
        session(&desk, &format!("2025-12-{day}"), 180, |_, _| {});
    }
    // A later week cannot turn four sessions into five.
    session(&desk, "2026-01-05", 60, |_, _| {});
    let sparse = learn(&form);
    assert_eq!(sparse.sessions, 4);
    assert!(sparse.recommendation.is_none());
    session(&desk, "2025-12-26", 180, |_, _| {});
    let regular = learn(&form).recommendation.unwrap();
    assert_eq!(
        (regular.request.time.as_str(), regular.saved, regular.range),
        ("07:00", 60, (60, 60))
    );
    form.days_off.push("2025-12-23".into());
    assert_eq!(learn(&form).sessions, 4);
    form.days_off.clear();
    form.breaks.push(Break {
        start: "10:00".into(),
        end: "10:15".into(),
    });
    assert_eq!(learn(&form).sessions, 0);
    form.breaks.clear();
    // One heavy day and a slower one widen the range, not the median.
    session(&desk, "2025-12-29", 30, |_, _| {});
    session(&desk, "2025-12-30", 210, |_, _| {});
    let evidence = learn(&form);
    assert_eq!(evidence.sessions, 7);
    assert_eq!(
        evidence.dates,
        Some(("2025-12-22".into(), "2025-12-30".into()))
    );
    assert_eq!(evidence.spread, Some((30, 210)));
    let best = evidence.recommendation.unwrap();
    assert_eq!(best.minutes, 180);
    assert!(best.range.0 < best.range.1);
    assert!(schedules.preview(pool, &form).unwrap().learning.is_none());
    assert!(
        learn(&desk.form()).recommendation.is_none(),
        "already optimal"
    );
    form.active_minutes.clear();
    assert_eq!(learn(&form).recommendation.unwrap().minutes, 180);
    assert!(schedules.save(pool, 1, &form).is_err());
    form.end = "11:00".into();
    assert!(learn(&form).recommendation.is_none(), "no waiting");
    desk.app.store(|store| store.clear_history(CODEX).unwrap());
    form.end = "18:00".into();
    assert_eq!(learn(&form), mms_dispatch::Learning::default());
    assert_eq!((desk.codex.reads(), desk.codex.requests()), (reads, 0));
    assert!(!desk.current().enabled);
}

#[test]
fn learning_rejects_interruptions_other_groups_and_auxiliary_work() {
    let desk = desk();
    for day in [15, 16, 17, 18, 19, 22, 23, 24, 25, 26] {
        session(
            &desk,
            &format!("2025-12-{day}"),
            60,
            |minute, meter| match day {
                15 if minute == 20 => meter.observed_at = Field::Missing(Missing::Offline),
                16 if minute == 20 => {
                    meter.reset_at = Field::Known(instant("2025-12-16T14:20:00Z"))
                }
                17 if minute == 5 => {
                    let Field::Known(reading) = &mut meter.reading else {
                        panic!()
                    };
                    let Usage::Percentage { used, .. } = &mut reading.usage else {
                        panic!()
                    };
                    *used = 0.5.try_into().unwrap();
                }
                18 if minute == 60 => meter.freshness = Freshness::Stale(Missing::Expired),
                19 => meter.scope = Field::Known(Scope::ModelGroup("other".into())),
                _ => (),
            },
        );
    }
    let pool = desk.pool();
    let form = desk.form();
    let learn = || {
        desk.app
            .schedules
            .preview_edit(pool, &form, true)
            .unwrap()
            .learning
            .unwrap()
    };
    assert_eq!(learn().sessions, 5);
    let at = instant("2025-12-22T09:20:00Z");
    desk.app.store(|store| {
        let slot = mms_storage::Slot {
            kind: mms_storage::Action::Start,
            pool,
            start: at,
            until: at.after(Duration::from_secs(60)),
            revision: 1,
            work_date: date!(2025 - 12 - 22),
        };
        let id = store.claim(slot, at).unwrap().unwrap();
        store
            .transition(id, State::Dispatching, at, Reason::Approved)
            .unwrap();
    });
    // A future job uses the same ledger. Its action name must not matter.
    desk.sql("UPDATE attempts SET kind='\"auxiliary\"'");
    let evidence = learn();
    assert_eq!(evidence.sessions, 4);
    assert!(evidence.excluded >= 6 && evidence.recommendation.is_none());
    desk.app.store(|store| store.set_retention(7).unwrap());
    assert_eq!(learn().sessions, 2);
    desk.app.store(|store| store.set_retention(0).unwrap());
    assert_eq!(learn().sessions, 0);
}

#[test]
fn learning_keeps_the_manual_estimate_after_a_plan_or_identity_change() {
    let dir = tempfile::tempdir().unwrap();
    let clock = Arc::new(FakeClock::new(clock_time("05:50")));
    let codex = Cli::new(CODEX, 0, &clock);
    let open = Cli::new(ProviderId::OpenCode, 0, &clock);
    let app = app(dir.path(), &clock, &[&codex, &open]);
    let desk = Desk {
        dir,
        app,
        clock,
        codex,
    };
    for day in 22..=26 {
        session(&desk, &format!("2025-12-{day}"), 60, |_, _| {});
    }
    let form = desk.form();
    let preview = || {
        desk.app
            .schedules
            .preview_edit(desk.pool(), &form, true)
            .unwrap()
    };
    assert_eq!(preview().learning.unwrap().sessions, 5);
    let other = Form {
        provider: ProviderId::OpenCode,
        ..form.clone()
    };
    let shown = desk
        .app
        .schedules
        .preview_edit(desk.pool(), &other, true)
        .unwrap();
    assert_eq!(shown.learning.unwrap().sessions, 0, "new CLI, same pool");
    desk.codex.set("/plan", json!({"known":"New plan"}));
    desk.app.refresher.refresh(CODEX).unwrap().wait();
    let shown = preview();
    assert_eq!(shown.learning.unwrap().sessions, 0);
    assert_eq!(shown.days[0].request.as_ref().unwrap().time, "07:00");
    desk.codex.set("/plan", json!({"known":"Sample"}));
    desk.codex
        .set("/account", ready(CODEX, 1)["account"].clone());
    desk.app.refresher.refresh(CODEX).unwrap().wait();
    assert_eq!(preview().learning.unwrap().sessions, 0);
}

#[test]
fn a_three_hour_estimate_gives_seven_and_saves_an_hour() {
    let desk = desk();
    let reads = desk.codex.reads();
    let shown = desk.app.schedules.preview(desk.pool(), &desk.form());
    let shown = shown.ok().unwrap();
    let day = &shown.days[0];
    assert_eq!(day.request.as_ref().unwrap().time, "07:00");
    assert_eq!(day.first_reset.as_ref().unwrap().time, "12:00");
    let estimate = day.estimate.as_ref().unwrap();
    assert_eq!(estimate.regular.wait_minutes, 180);
    assert_eq!(estimate.scheduled.wait_minutes, 120);
    assert_eq!(estimate.saved_minutes, 60);
    let dates: Vec<_> = shown.days.iter().map(|day| &day.date[5..]).collect();
    let work = [
        "01-01", "01-02", "01-05", "01-06", "01-07", "01-08", "01-09",
    ];
    assert_eq!(dates, work);
    assert_eq!(shown.read_at, at("05:50"));
    assert_eq!(shown.period_minutes, Some(300));

    // Neither the preview nor what is saved reads or sends anything.
    desk.save(|_| ());
    let check = desk.current().preview.unwrap().check.unwrap();
    assert_eq!(check.permission, None);
    assert!(check.limitation.is_empty() && check.changeable.is_empty());
    desk.app.at("06:30").at("07:00").at("07:05").at("09:30");
    assert_eq!((desk.codex.reads(), desk.codex.requests()), (reads, 0));
    assert!(desk.app.changes().is_empty());
}

#[test]
fn a_virtual_workweek_keeps_healthy_providers_running_when_one_cli_fails() {
    let dir = tempfile::tempdir().unwrap();
    let clock = Arc::new(FakeClock::new(instant("2026-01-05T05:50:00Z")));
    let codex = Cli::new(CODEX, 0, &clock);
    let claude = Cli::new(ProviderId::ClaudeCode, 1, &clock);
    for cli in [&codex, &claude] {
        cli.set(
            &format!("{WEEKLY}/reset_at"),
            json!({"known": "2026-01-12T00:00:00Z"}),
        );
    }
    let app = app(dir.path(), &clock, &[&codex, &claude]);
    app.saved.store(true, SeqCst);
    for cli in [&codex, &claude] {
        let pool = cli.pool();
        let mut form = app.subscription(pool).form;
        form.weekdays = [true, true, true, true, true, false, false];
        form.end = "18:00".into();
        form.active_minutes = "180".into();
        app.save(pool, &form);
        app.enable(pool).unwrap();
    }
    let preview = app.current(codex.pool()).preview.unwrap();
    *claude.error.lock().unwrap() = Some(AdapterError::Offline);
    app.tick();
    let mut expected = vec![];
    for (offset, day) in preview.days.iter().take(5).enumerate() {
        let date = date!(2026 - 01 - 05) + time::Duration::days(offset as i64);
        assert_eq!(day.date, date.to_string());
        let estimate = day.estimate.as_ref().unwrap();
        assert_eq!(estimate.regular.wait_minutes, 180);
        assert_eq!(estimate.scheduled.wait_minutes, 120);
        assert_eq!(estimate.saved_minutes, 60);
        let start = format!("{date}T07:00:00Z");
        assert_eq!(day.request.as_ref().unwrap().at, instant(&start));
        expected.push(instant(&start));
        let reset = instant(&format!("{date}T12:00:00Z"));
        *codex.receipt.lock().unwrap() = Ok(Receipt::Accepted {
            reset_at: Some(reset),
        });
        let reads = claude.reads();
        app.at(&start).at(&format!("{date}T07:11:00Z"));
        assert!(claude.reads() > reads, "no offline check on {date}");
        app.store(|store| {
            for (cli, state) in [(&codex, State::Accepted), (&claude, State::Skipped)] {
                let attempts = store.attempts(cli.pool(), date).unwrap();
                assert_eq!(attempts.len(), 1);
                let history = store.history(attempts[0]).unwrap();
                assert_eq!(history.last().unwrap().state, state);
                let observed = store.confirmed_reset(attempts[0]).unwrap();
                if state == State::Accepted {
                    assert_eq!(observed, Some(reset));
                } else {
                    assert_eq!(observed, None);
                    assert!(history.iter().all(|step| step.state != State::Dispatching));
                }
            }
        });
    }
    assert_eq!(expected.len(), 5);
    assert_eq!(*codex.invoked_at.lock().unwrap(), expected);
    assert_eq!((codex.requests(), claude.requests()), (5, 0));
}

#[test]
fn a_schedule_from_before_is_incomplete_and_starts_nothing() {
    let desk = desk();
    let shown = desk.current();
    assert!(!shown.complete && !shown.enabled && shown.preview.is_none());
    let refused = desk.app.enable(desk.pool());
    assert!(
        matches!(refused, Err(Refused::NotPossible(_))),
        "{refused:?}"
    );
    desk.app.at("06:00").at("07:00");
    assert!(desk.app.changes().is_empty());
    // Its hours are offered for the new one.
    let form = desk.app.subscription(desk.pool()).form;
    assert_eq!((&*form.end, &*form.message), ("17:00", MESSAGE));
}

#[test]
fn only_a_confirmed_schedule_starts_and_an_edit_takes_that_back() {
    let desk = desk();
    let pool = desk.pool();
    let revision = desk.save(|_| ());
    desk.app.tick();
    assert_eq!(desk.app.planned(), None);

    // What was shown has to be what comes next.
    let other = clock_time("07:30");
    let refused = desk.app.schedules.enable(pool, revision, other);
    assert_eq!(refused, Err(Refused::Moved));
    let refused = desk
        .app
        .schedules
        .enable(pool, revision - 1, clock_time("07:00"));
    assert_eq!(refused, Err(Refused::Outdated));

    desk.app.enable(pool).unwrap();
    assert!(desk.current().enabled);
    desk.app.tick();
    assert_eq!(desk.app.planned(), at("07:00"));

    // The reminder is apart from it, anything else is not.
    desk.save(|form| form.reminder = true);
    assert!(desk.current().enabled);
    desk.save(|form| form.message = "synthetic other".into());
    let shown = desk.current();
    assert!(!shown.enabled && shown.outdated);
    desk.app.at("07:00");
    assert_eq!(desk.codex.requests(), 0);

    desk.app.enable(pool).unwrap();
    desk.app.at("07:01");
    assert_eq!(*desk.codex.messages.lock().unwrap(), ["synthetic other"]);
    // This day is done.
    let next = desk.current().next.unwrap();
    assert_eq!(next.work_date, "2026-01-02");
}

#[test]
fn the_second_edit_of_one_revision_is_refused() {
    let desk = desk().on();
    let base = desk.current().revision;
    let mut form = desk.form();
    form.end = "19:00".into();
    let schedules = &desk.app.schedules;
    schedules.save(desk.pool(), base, &form).unwrap();
    form.end = "20:00".into();
    let refused = schedules.save(desk.pool(), base, &form);
    assert_eq!(refused, Err(Refused::Outdated));
    let refused = schedules.skip(desk.pool(), base, "2026-01-01");
    assert_eq!(refused, Err(Refused::Outdated));
    assert_eq!(desk.app.subscription(desk.pool()).form.end, "19:00");
}

/// The time that is shown is the time that the loop plans.
#[test]
fn the_preview_and_the_loop_agree() {
    type Edit = fn(&mut Form);
    let every_day: Edit = |form| form.weekdays = [true; 7];
    let night: Edit = |form| {
        form.weekdays = [true; 7];
        (form.start, form.end) = ("22:00".into(), "07:00".into());
        let (start, end) = ("23:30".into(), "00:30".into());
        form.breaks = vec![Break { start, end }];
    };
    let early: Edit = |form| {
        form.weekdays = [true; 7];
        (form.start, form.end) = ("01:00".into(), "10:00".into());
    };
    let half_past_two: Edit = |form| {
        form.weekdays = [true; 7];
        form.request = Some("02:30".into());
        (form.start, form.end) = ("05:00".into(), "14:00".into());
    };
    let day_off: Edit = |form| {
        form.weekdays = [true; 7];
        (form.start, form.end) = ("01:00".into(), "10:00".into());
        form.days_off = vec!["2026-01-02".into()];
    };
    let cases = [
        (
            "05:50",
            "Asia/Tokyo",
            every_day,
            "2026-01-01T22:00:00Z",
            "2026-01-02",
        ),
        ("05:50", "UTC", night, "2026-01-01T18:15:00Z", "2026-01-01"),
        // On the day before work starts.
        ("05:50", "UTC", early, "2026-01-01T23:00:00Z", "2026-01-02"),
        (
            "05:50",
            "UTC",
            day_off,
            "2026-01-02T23:00:00Z",
            "2026-01-03",
        ),
        // The clock goes from 02:00 to 03:00, and back from 03:00 to 02:00.
        (
            "2026-03-28T12:00:00Z",
            "Europe/Berlin",
            every_day,
            "2026-03-29T05:00:00Z",
            "2026-03-29",
        ),
        (
            "2026-10-24T12:00:00Z",
            "Europe/Berlin",
            every_day,
            "2026-10-25T06:00:00Z",
            "2026-10-25",
        ),
        (
            "2026-03-28T12:00:00Z",
            "Europe/Berlin",
            half_past_two,
            "2026-03-29T01:00:00Z",
            "2026-03-29",
        ),
        (
            "2026-10-24T12:00:00Z",
            "Europe/Berlin",
            half_past_two,
            "2026-10-25T00:30:00Z",
            "2026-10-25",
        ),
    ];
    for (now, zone, edit, start, day) in cases {
        // The computer is somewhere else.
        let desk = desk_with(now, Permission::fake);
        let reset = clock_time(start).after(Duration::from_secs(24 * 60 * 60));
        let reset = json!({"known": String::from(reset)});
        for meter in [WEEKLY, "/pools/known/1/meters/known/0"] {
            desk.codex.set(&format!("{meter}/reset_at"), reset.clone());
        }
        desk.save(|form| {
            edit(form);
            form.zone = zone.into();
        });
        let next = desk.current().next.unwrap();
        assert_eq!(
            (next.request.at, &*next.work_date),
            (clock_time(start), day)
        );
        desk.app.enable(desk.pool()).unwrap();
        // It plans two days ahead at most.
        let before = clock_time(start).before(Duration::from_secs(60 * 60));
        desk.app.at(&String::from(before));
        assert_eq!(desk.app.planned(), at(start), "{zone} {now}");
        desk.app.at(start);
        let changes = desk.app.changes();
        assert_eq!(desk.codex.requests(), 1, "{zone} {now} {changes:?}");
    }
}

#[test]
fn the_day_of_a_clock_change_says_so() {
    let desk = desk_with("2026-03-28T12:00:00Z", Permission::fake);
    desk.save(|form| {
        form.weekdays = [true; 7];
        form.zone = "Europe/Berlin".into();
        form.request = Some("02:30".into());
        (form.start, form.end) = ("05:00".into(), "14:00".into());
    });
    let day = desk.current().preview.unwrap().days.remove(0);
    assert_eq!(day.request.unwrap().time, "03:00");
    assert!(
        day.adjustments[0].contains("skips 02:30"),
        "{:?}",
        day.adjustments
    );
}

#[test]
fn a_skip_is_for_one_workday_only() {
    let desk = desk().on();
    desk.app.skip(desk.pool()).unwrap();
    let shown = desk.current();
    assert!(shown.enabled);
    assert_eq!(shown.skipped.as_deref(), Some("2026-01-01"));
    assert_eq!(shown.next.unwrap().work_date, "2026-01-02");
    let days = shown.preview.unwrap().days;
    assert_eq!(days[0].free, Some(Free::Skipped));
    // One at a time.
    let revision = desk.current().revision;
    let refused = desk.app.schedules.skip(desk.pool(), revision, "2026-01-02");
    assert_eq!(refused, Err(Refused::Moved));

    // Other hours on the same day do not bring the request back.
    desk.save(|form| (form.start, form.end) = ("10:00".into(), "19:00".into()));
    desk.app.enable(desk.pool()).unwrap();
    desk.app.at("07:00").at("08:00");
    assert_eq!(desk.codex.requests(), 0);

    // Nor does a restart.
    desk.app.dispatcher.stop();
    let again = app(desk.dir.path(), &desk.clock, &[&desk.codex]);
    again.saved.store(true, SeqCst);
    again.at("08:05").at("09:55");
    assert_eq!(desk.codex.requests(), 0);
    again.at("2026-01-02T08:00:00Z");
    assert_eq!(desk.codex.requests(), 1);
    assert_eq!(again.current(desk.pool()).skipped, None);
}

#[test]
fn a_skip_can_be_undone() {
    let desk = desk().on();
    let revision = desk.app.skip(desk.pool()).unwrap();
    desk.app.tick();
    desk.app.schedules.undo_skip(desk.pool(), revision).unwrap();
    desk.app.at("07:00");
    assert_eq!(desk.codex.requests(), 1);
}

/// While the CLI is read before the request, and just before it goes out.
#[test]
fn every_change_stops_a_start_that_has_begun() {
    type Act = fn(&Schedules, PoolId, u32);
    let acts: [Act; 4] = [
        |schedules, pool, _| schedules.disable(Some(pool)),
        |schedules, _, _| schedules.disable(None),
        |schedules, pool, base| {
            schedules.skip(pool, base, "2026-01-01").unwrap();
        },
        |schedules, pool, base| {
            let mut form = schedules.view().subscriptions.remove(0).form;
            form.end = "19:00".into();
            schedules.save(pool, base, &form).unwrap();
        },
    ];
    for act in acts {
        for sending in [false, true] {
            let desk = desk().on();
            let (pool, base) = (desk.pool(), desk.current().revision);
            let (schedules, clock) = (desk.app.schedules.clone(), desk.clock.clone());
            let point = match sending {
                true => &desk.codex.sending,
                false => &desk.codex.reading,
            };
            hook(point, move || {
                act(&schedules, pool, base);
                clock.advance_timer(Duration::from_secs(1));
            });
            desk.app.at("07:00").at("07:02");
            assert_eq!(desk.codex.requests(), 0);
        }
    }
}

#[test]
fn switched_off_holds_without_the_store() {
    let desk = desk().on();
    desk.sql(
        "CREATE TRIGGER full BEFORE UPDATE ON plans
         BEGIN SELECT RAISE(ABORT, 'synthetic'); END",
    );
    desk.app.schedules.disable(Some(desk.pool()));
    let view = desk.app.schedules.view();
    assert!(view.readable && view.unsaved);
    assert!(!desk.current().enabled);
    // It can't be on in the window and off in the store, or the reverse.
    assert_eq!(desk.app.enable(desk.pool()), Err(Refused::NotSaved));
    desk.app.at("07:00");
    assert_eq!(desk.codex.requests(), 0);

    // The window stays closed and the dispatcher has no timer.
    desk.app.pause();
    desk.sql("DROP TRIGGER full");
    assert!(desk.app.store(|store| store.plans().unwrap()[0].enabled()));
    desk.app.schedules.retry_disables();
    assert!(!desk.app.store(|store| store.plans().unwrap()[0].enabled()));
    *desk.app.paused.lock().unwrap() = Box::new(|| Some(false));

    // Without any store at all.
    desk.app.enable(desk.pool()).unwrap();
    let store = std::mem::replace(
        &mut *desk.app.ledger.lock().unwrap(),
        Err(Unavailable::Damaged),
    );
    desk.app.schedules.disable(None);
    let view = desk.app.schedules.view();
    assert!(!view.readable && view.unsaved && view.subscriptions.is_empty());
    *desk.app.ledger.lock().unwrap() = store;
    desk.app.at("07:02");
    assert_eq!(desk.codex.requests(), 0);
    assert!(!desk.current().enabled);
}

/// The app that is released today.
#[test]
fn while_locked_everything_but_sending_can_be_set() {
    for provider in ALL {
        let dir = tempfile::tempdir().unwrap();
        let clock = Arc::new(FakeClock::new(clock_time("05:50")));
        let cli = Cli::new(provider, 0, &clock);
        let pool = cli.pool();
        let app = app_with(dir.path(), &clock, &[&cli], Permission::of);
        app.saved.store(true, SeqCst);
        let mut form = app.subscription(pool).form;
        form.active_minutes = "180".into();
        form.end = "18:00".into();
        form.reminder = true;
        app.save(pool, &form);
        let shown = app.current(pool);
        let locked = app.subscription(pool).uses[0].locked;
        assert_eq!(locked, Some(Why::NotCleared.explain()));
        assert_eq!(shown.obstacles, locked.into_iter().collect::<Vec<_>>());
        assert_eq!(shown.preview.unwrap().check.unwrap().permission, locked);
        let refused = app.enable(pool);
        assert_eq!(refused, Err(Refused::NotPossible(shown.obstacles)));
        app.skip(pool).unwrap();
        app.schedules.undo_skip(pool, app.revision(pool)).unwrap();

        // A later release is cleared. That alone starts nothing.
        app.dispatcher.stop();
        let later = app_with(dir.path(), &clock, &[&cli], Permission::fake);
        later.saved.store(true, SeqCst);
        assert!(later.current(pool).obstacles.is_empty());
        later.at("06:00").at("07:00").at("08:00");
        assert_eq!(cli.requests(), 0);
        assert!(later.changes().is_empty());
        assert!(later.subscription(pool).form.reminder);
    }
}

#[test]
fn without_a_five_hour_limit_there_is_only_the_reminder() {
    let desk = desk();
    desk.codex.set(
        "/pools/known/0/meters/known/0/period",
        json!({"known": "weekly"}),
    );
    desk.app.refresher.refresh(CODEX).unwrap().wait();
    desk.save(|form| form.reminder = true);
    let shown = desk.current();
    let preview = shown.preview.unwrap();
    assert!(preview.limits.is_some());
    assert!(preview.days.iter().all(|day| day.request.is_none()));
    assert!(shown.next.is_none());
    let refused = desk.app.enable(desk.pool());
    assert!(
        matches!(refused, Err(Refused::NotPossible(_))),
        "{refused:?}"
    );
    assert!(desk.app.subscription(desk.pool()).form.reminder);
}

#[test]
fn a_pool_that_is_not_seen_any_more_keeps_its_schedule() {
    let desk = desk().on();
    let pool = desk.pool();
    let other = json!("00000000-0000-4000-9000-000000000077");
    desk.codex.set("/account/known/billing_account", other);
    desk.app.refresher.refresh(CODEX).unwrap().wait();
    let kept = desk.app.subscription(pool);
    assert!(kept.uses.iter().all(|user| !user.seen) && !kept.uses.is_empty());
    let saved = kept.saved.unwrap();
    assert!(saved.preview.unwrap().limits.is_some() && !saved.obstacles.is_empty());
    // The new account has none.
    assert!(desk.app.subscription(desk.pool()).saved.is_none());
    desk.app.at("07:00");
    assert_eq!(desk.codex.requests(), 0);
}

#[test]
fn a_shared_pool_has_one_schedule() {
    let dir = tempfile::tempdir().unwrap();
    let clock = Arc::new(FakeClock::new(clock_time("05:50")));
    let codex = Cli::new(CODEX, 0, &clock);
    let open = Cli::new(ProviderId::OpenCode, 0, &clock);
    assert_eq!(codex.pool(), open.pool());
    let app = app(dir.path(), &clock, &[&codex, &open]);
    app.saved.store(true, SeqCst);
    let mut all = app.schedules.view().subscriptions;
    all.retain(|subscription| subscription.pool == codex.pool());
    assert_eq!(all.len(), 1);
    let subscription = &all[0];
    let users: Vec<_> = subscription.uses.iter().map(|user| user.provider).collect();
    assert_eq!(users, [CODEX, ProviderId::OpenCode]);

    let mut form = subscription.form.clone();
    form.provider = ProviderId::ClaudeCode;
    form.active_minutes = "180".into();
    form.end = "18:00".into();
    let refused = app.schedules.save(codex.pool(), 1, &form).unwrap_err();
    assert_eq!(fields(refused), ["provider"]);
    // The other CLI can take over, and then it alone sends.
    form.provider = ProviderId::OpenCode;
    form.request = Some("07:00".into());
    app.save(codex.pool(), &form);
    app.enable(codex.pool()).unwrap();
    app.at("07:00");
    assert_eq!((codex.requests(), open.requests()), (0, 1));
}

#[test]
fn go_without_reported_limits_does_not_ask_for_a_sign_in() {
    let dir = tempfile::tempdir().unwrap();
    let clock = Arc::new(FakeClock::new(clock_time("05:50")));
    let open = Cli::new(ProviderId::OpenCode, 0, &clock);
    let app = app(dir.path(), &clock, &[&open]);
    let why = |missing: &str| {
        for field in ["account", "label", "plan", "pools"] {
            open.set(&format!("/{field}"), json!({ "missing": missing }));
        }
        open.set("/auth", json!({"known": "other"}));
        app.refresher.refresh(ProviderId::OpenCode).unwrap().wait();
        let unplanned = app.schedules.view().unplanned;
        assert_eq!(unplanned.len(), 1);
        unplanned[0].why.reason
    };
    let go = why("unsupported");
    assert_eq!(go, "OpenCode does not report your Go plan or its limits.");
    // Only other providers are saved in OpenCode.
    let others = why("not_applicable");
    assert_eq!(others, "The CLI is not signed in with a subscription.");
}

#[test]
fn every_mistake_is_named_and_nothing_is_saved() {
    let desk = desk().on();
    let before = desk.app.subscription(desk.pool());
    let refused = |change: fn(&mut Form)| {
        let mut form = desk.form();
        change(&mut form);
        let base = desk.current().revision;
        let refused = desk.app.schedules.save(desk.pool(), base, &form);
        let shown = desk.app.schedules.preview(desk.pool(), &form);
        let refused = refused.unwrap_err();
        assert_eq!(shown.err().as_ref(), Some(&refused));
        assert!(!format!("{refused:?}").contains("private"));
        fields(refused)
    };
    assert_eq!(refused(|f| f.start = "9 am".into()), ["start"]);
    assert_eq!(refused(|f| f.end = "24:00".into()), ["end"]);
    assert_eq!(refused(|f| f.end = f.start.clone()), ["end"]);
    assert_eq!(refused(|f| f.zone = "Mars/Olympus".into()), ["zone"]);
    assert_eq!(refused(|f| f.weekdays = [false; 7]), ["weekdays"]);
    assert_eq!(
        refused(|f| f.active_minutes = String::new()),
        ["active_minutes"]
    );
    assert_eq!(
        refused(|f| f.active_minutes = "1.5".into()),
        ["active_minutes"]
    );
    assert_eq!(refused(|f| f.reserve = "101".into()), ["reserve"]);
    assert_eq!(refused(|f| f.request = Some(String::new())), ["request"]);
    assert_eq!(
        refused(|f| f.days_off = vec!["2026-02-30".into()]),
        ["days_off.0"]
    );
    assert_eq!(
        refused(|f| f.message = "private\nwords".into()),
        ["message"]
    );
    assert_eq!(refused(|f| f.message = "private".repeat(18)), ["message"]);
    // Overlapping, and outside the hours.
    let breaks = |f: &mut Form| {
        f.breaks = [("12:00", "13:00"), ("12:30", "14:00"), ("08:00", "09:30")]
            .map(|(start, end)| Break {
                start: start.into(),
                end: end.into(),
            })
            .into();
        f.reserve = "x".into();
    };
    assert_eq!(refused(breaks), ["breaks.1", "breaks.2", "reserve"]);

    let after = desk.app.subscription(desk.pool());
    assert_eq!(after.saved, before.saved);
    assert!(after.form == before.form);
}

#[test]
fn a_paused_app_can_be_set_up_but_sends_nothing() {
    let desk = desk().on();
    desk.app.pause();
    let shown = desk.current();
    assert!(shown.enabled && shown.obstacles.is_empty());
    assert!(!shown.preview.unwrap().check.unwrap().changeable.is_empty());
    desk.app.at("07:00");
    assert_eq!(desk.codex.requests(), 0);
}

#[test]
fn the_window_tests_use_real_views() {
    let locked = desk_with("05:50", Permission::of);
    let mut views = serde_json::Map::new();
    let mut keep = |name: &str, desk: &Desk| {
        let view = serde_json::to_value(desk.app.schedules.view()).unwrap();
        views.insert(name.into(), view);
    };
    keep("incomplete", &locked);
    locked.sql("DELETE FROM plans; DELETE FROM schedules");
    keep("new", &locked);
    locked.save(|form| {
        form.breaks = vec![Break {
            start: "12:00".into(),
            end: "12:30".into(),
        }]
    });
    keep("locked", &locked);

    let ready = desk();
    ready.save(|_| ());
    keep("ready", &ready);
    ready.app.enable(ready.pool()).unwrap();
    keep("on", &ready);
    ready.app.skip(ready.pool()).unwrap();
    keep("skipped", &ready);
    ready.save(|form| form.message = "another hello".into());
    keep("changed", &ready);

    let weekly = desk();
    let path = "/pools/known/0/meters/known/0/period";
    weekly.codex.set(path, json!({"known": "weekly"}));
    weekly.app.refresher.refresh(CODEX).unwrap().wait();
    weekly.save(|_| ());
    keep("weekly", &weekly);

    fixture("schedules-v1", &Value::Object(views));
}
