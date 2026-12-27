use super::*;

fn job(pool: PoolId) -> TaskJob {
    TaskJob {
        kind: TaskKind::ReviewDiff,
        provider: ProviderId::Codex,
        pool,
        minutes: 10,
    }
}
fn input(body: &str) -> TaskInput {
    TaskInput {
        file: "change.diff".into(),
        body: body.into(),
    }
}
/// The queue switched on, with two approved tasks.
fn queue(root: &Path) -> (Store, Slot, [i64; 2]) {
    let (mut db, slot) = setup(root);
    db.switch_queue(true).unwrap();
    let ids = ["one", "two"].map(|text| {
        let id = db.add_task(&job(slot.pool), &input(text)).unwrap();
        db.approve_task(id, text).unwrap();
        id
    });
    (db, slot, ids)
}
fn approved(db: &Store) -> Vec<bool> {
    let tasks = db.queue_tasks().unwrap();
    tasks.iter().map(|task| task.approved.is_some()).collect()
}
fn count(db: &Store, table: &str) -> i64 {
    let sql = format!("SELECT count(*) FROM {table}");
    db.0.query_row(&sql, [], |r| r.get(0)).unwrap()
}

/// They were given while the app said that no task runs.
#[test]
fn an_upgrade_ends_the_approvals_of_the_preview() {
    let mut db = Connection::open_in_memory().unwrap();
    migrate(&mut db, &MIGRATIONS[..10]).unwrap();
    db.execute_batch(
        "INSERT INTO accounts VALUES('a','w','{}','{}'); INSERT INTO pools VALUES('p','a','w','l');
         INSERT INTO queue_tasks(place,kind,provider,pool,minutes,approved)
            VALUES(1,'\"review_diff\"','\"codex\"','p',10,'digest')",
    )
    .unwrap();
    migrate(&mut db, MIGRATIONS).unwrap();
    let sql = "SELECT count(*) FROM queue_tasks WHERE approved IS NULL AND outcome IS NULL";
    let ended: i64 = db.query_row(sql, [], |r| r.get(0)).unwrap();
    assert_eq!(ended, 1);
}

#[test]
fn an_upgrade_has_an_empty_queue_that_is_off_whatever_a_schedule_allows() {
    let dir = tempdir().unwrap();
    let (mut db, slot) = setup(dir.path());
    let hours = db.schedule(slot.pool).unwrap().unwrap();
    let base = db.save_plan(slot.pool, 1, &hours, &message("hi"), &chosen());
    db.confirm_plan(slot.pool, base.unwrap()).unwrap();
    before_activity(&db);
    drop(db);
    let mut db = Store::open(dir.path()).unwrap();
    assert!(saved(&db, slot.pool).enabled());
    assert!(db.preferences().unwrap().scheduling);
    let (on, thresholds) = db.queue_settings().unwrap();
    assert!(!on && db.queue_tasks().unwrap().is_empty());
    let defaults = Thresholds {
        reset_minutes: 45,
        short_left: 40,
        idle_minutes: 20,
        long_left: 30,
        result_days: 7,
    };
    assert_eq!(thresholds, defaults);
    // Without the switch nothing can be approved.
    let id = db.add_task(&job(slot.pool), &input("text")).unwrap();
    assert!(db.approve_task(id, "text").is_err());
}

#[test]
fn every_change_of_the_job_the_input_or_the_account_ends_the_approval() {
    type Change = fn(&mut Store, i64, PoolId);
    let changes: [(&str, Change, [bool; 2]); 9] = [
        (
            "job",
            |db, id, pool| db.edit_task(id, &job(pool)).unwrap(),
            [false, true],
        ),
        (
            "input",
            |db, id, _| db.replace_input(id, &input("one")).unwrap(),
            [false, true],
        ),
        (
            "cancel",
            |db, id, _| db.change_task(id, TaskChange::Cancel).unwrap(),
            [false, true],
        ),
        (
            "off",
            |db, _, _| db.switch_queue(false).unwrap(),
            [false, false],
        ),
        (
            "disconnect",
            |db, _, _| db.save_connected(ProviderId::Codex, false).unwrap(),
            [false, false],
        ),
        (
            "another CLI",
            |db, _, _| {
                let chosen = Chosen {
                    path: "/synthetic/codex".into(),
                    confirmed: None,
                };
                db.save_chosen(ProviderId::Codex, &chosen).unwrap();
            },
            [false, false],
        ),
        (
            "account",
            |db, _, _| {
                let mut other = fixture();
                let Field::Known(account) = &mut other.account else {
                    panic!()
                };
                account.billing_account =
                    decode(r#""00000000-0000-4000-8000-000000000099""#.into()).unwrap();
                db.record(&other).unwrap();
                // The return of the first account does not bring it back.
                db.record(&fixture()).unwrap();
            },
            [false, false],
        ),
        (
            "same account",
            |db, _, _| db.record(&fixture()).unwrap(),
            [true, true],
        ),
        (
            "history",
            |db, _, _| {
                db.clear_history(ProviderId::Codex).unwrap();
            },
            [true, true],
        ),
    ];
    for (name, change, expected) in changes {
        let dir = tempdir().unwrap();
        let (mut db, slot, [first, _]) = queue(dir.path());
        change(&mut db, first, slot.pool);
        assert_eq!(approved(&db), expected, "{name}");
        assert_eq!(count(&db, "queue_inputs"), 2, "{name}");
    }
}

#[test]
fn the_order_changes_and_removal_and_reset_leave_no_input() {
    let dir = tempdir().unwrap();
    let (mut db, slot, [one, two]) = queue(dir.path());
    let order = |db: &Store| -> Vec<i64> {
        let tasks = db.queue_tasks().unwrap();
        tasks.iter().map(|task| task.id).collect()
    };
    db.change_task(two, TaskChange::Up).unwrap();
    db.change_task(two, TaskChange::Up).unwrap();
    assert_eq!(order(&db), [two, one]);
    db.change_task(two, TaskChange::Down).unwrap();
    assert_eq!(order(&db), [one, two]);
    assert_eq!(approved(&db), [true, true]);

    let add = "INSERT INTO queue_results(task,at,cut,body) VALUES(?,'2026-01-01T00:00:00.000000000Z',0,'SYNTHETIC')";
    db.0.execute(add, [one]).unwrap();
    assert!(db.queue_tasks().unwrap()[0].has_result);
    db.change_task(one, TaskChange::DeleteResult).unwrap();
    assert!(!db.queue_tasks().unwrap()[0].has_result);
    db.0.execute(add, [two]).unwrap();
    db.change_task(two, TaskChange::Remove).unwrap();
    assert!(db.change_task(two, TaskChange::Pause).is_err());
    assert_eq!(
        (count(&db, "queue_inputs"), count(&db, "queue_results")),
        (1, 0)
    );
    // An ID is never used again.
    assert!(db.add_task(&job(slot.pool), &input("three")).unwrap() > two);

    db.reset().unwrap();
    assert!(!db.queue_settings().unwrap().0);
    assert_eq!(
        (count(&db, "queue_tasks"), count(&db, "queue_inputs")),
        (0, 0)
    );
}

fn run(slot: Slot, task: i64, digest: &str, reset: u8) -> Run<'_> {
    Run {
        task,
        digest,
        job: job(slot.pool),
        reset: at(reset),
        until: at(reset),
        work_date: slot.work_date,
        zone: "UTC",
    }
}

#[test]
fn a_run_is_claimed_once_per_period_and_never_again_after_a_restart() {
    let dir = tempdir().unwrap();
    let (mut db, slot, [one, two]) = queue(dir.path());
    let first = run(slot, one, "one", 11);
    let second = run(slot, two, "two", 11);
    let other = run(slot, one, "something else", 11);
    assert_eq!(db.claim_job(&other, at(7)).unwrap(), None);
    let id = db.claim_job(&first, at(7)).unwrap().unwrap();
    // The pool has one lock, for another connection too.
    let mut again = Store::open(dir.path()).unwrap();
    assert_eq!(again.claim_job(&second, at(7)).unwrap(), None);
    assert!(matches!(again.claim(slot, at(7)), Err(Error::Blocked)));
    // A schedule never lets a task out.
    let sent = db.transition(id, State::Dispatching, at(7), Reason::Approved);
    assert!(matches!(sent, Err(Error::Blocked)));
    db.dispatch_job(id, &first, at(7)).unwrap();
    assert!(db.job_is_open(slot.pool).unwrap());

    // The computer loses power while the CLI runs.
    drop((db, again));
    let mut db = Store::open(dir.path()).unwrap();
    let closed = db.reconcile(at(8)).unwrap();
    assert_eq!(closed, [(id, slot.pool, State::Uncertain)]);
    let task = &db.queue_tasks().unwrap()[0];
    assert_eq!(task.outcome, Some(TaskOutcome::Uncertain));
    assert!(task.approved.is_none());
    assert!(db.approve_task(one, "one").is_err());
    assert!(db.edit_task(one, &job(slot.pool)).is_err());
    for (run, now) in [(first, 8), (second, 8), (run(slot, one, "one", 16), 12)] {
        assert_eq!(db.claim_job(&run, at(now)).unwrap(), None);
    }
    // The task is over, but the pool is free for the user's start.
    let start = db.claim(slot, at(8)).unwrap().unwrap();
    // While that works, no task gets in, also in a later period.
    let second = run(slot, two, "two", 16);
    assert_eq!(db.claim_job(&second, at(12)).unwrap(), None);
    let ended = db.transition(start, State::Skipped, at(12), Reason::Expired);
    ended.unwrap();
    assert!(db.claim_job(&second, at(12)).unwrap().is_some());
}

#[test]
fn a_result_is_kept_only_as_long_as_the_user_says() {
    let dir = tempdir().unwrap();
    let (mut db, slot, [one, two]) = queue(dir.path());
    let result = TaskResult {
        at: at(7),
        cut: false,
        text: "SYNTHETIC".into(),
    };
    for (task, digest, now, reset) in [(one, "one", 7, 11), (two, "two", 12, 16)] {
        let run = run(slot, task, digest, reset);
        let id = db.claim_job(&run, at(now)).unwrap().unwrap();
        db.dispatch_job(id, &run, at(now)).unwrap();
        if task == two {
            // Removed while it ran. Nothing of it comes back.
            db.change_task(two, TaskChange::Remove).unwrap();
        }
        let (state, reason) = (State::Accepted, Reason::ProviderAccepted);
        db.finish_job(id, task, state, reason, at(now), Some(&result))
            .unwrap();
    }
    assert!(db.task_result(one).unwrap() == Some(result));
    assert_eq!(count(&db, "queue_results"), 1);
    let days = |days: u64| at(7).after(std::time::Duration::from_secs(days * 86_400));
    db.cleanup(days(7)).unwrap();
    assert_eq!(count(&db, "queue_results"), 1);
    db.cleanup(days(8)).unwrap();
    assert!(db.task_result(one).unwrap().is_none());
    let task = &db.queue_tasks().unwrap()[0];
    assert_eq!(task.outcome, Some(TaskOutcome::Accepted));
}

#[test]
fn a_task_that_was_only_claimed_is_over_after_a_restart_too() {
    let dir = tempdir().unwrap();
    let (mut db, slot, [one, _]) = queue(dir.path());
    let first = run(slot, one, "one", 11);
    let id = db.claim_job(&first, at(7)).unwrap().unwrap();
    drop(db);
    let mut db = Store::open(dir.path()).unwrap();
    let closed = db.reconcile(at(8)).unwrap();
    assert_eq!(closed, [(id, slot.pool, State::Skipped)]);
    let tasks = db.queue_tasks().unwrap();
    assert_eq!(tasks[0].outcome, Some(TaskOutcome::Failed));
    assert_eq!(approved(&db), [false, true]);
    let later = run(slot, one, "one", 16);
    assert!(db.approve_task(one, "one").is_err());
    assert_eq!(db.claim_job(&later, at(12)).unwrap(), None);
}
