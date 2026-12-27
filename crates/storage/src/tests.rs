use super::*;
use mms_domain::Message;
use rusqlite::ErrorCode;
use std::{sync::Barrier, time::Instant};
use tempfile::tempdir;
use time::macros::date;

fn at(hour: u8) -> UtcInstant {
    format!("2026-01-01T{hour:02}:00:00Z").try_into().unwrap()
}
fn fixture() -> Snapshot {
    let mut raw: serde_json::Value =
        serde_json::from_str(include_str!("../../../fixtures/snapshots-v1.json")).unwrap();
    let snapshot = &mut raw["multi_pool"];
    snapshot["transcript"] = serde_json::json!("TRANSCRIPT_MARKER");
    snapshot["installation"]["token"] = serde_json::json!("TOKEN_MARKER");
    snapshot["pools"]["known"][0]["meters"]["known"][0]["raw"] =
        serde_json::json!("CLI_OUTPUT_MARKER");
    serde_json::from_value(snapshot.take()).unwrap()
}
fn setup(root: &Path) -> (Store, Slot) {
    let mut db = Store::open(root).unwrap();
    let snapshot = fixture();
    db.record(&snapshot).unwrap();
    let pool = snapshot.confirmed_pool(0).unwrap();
    let slot = Slot {
        pool,
        kind: Action::Start,
        start: at(7),
        until: at(12),
        work_date: date!(2026 - 01 - 01),
        revision: 1,
    };
    db.save_schedule(
        pool,
        &Schedule {
            revision: 1,
            zone: "Asia/Kolkata".into(),
            weekdays: 31,
            start_minute: 540,
            end_minute: 1080,
        },
        Some("USER_MESSAGE"),
    )
    .unwrap();
    db.set_preferences(&Preferences {
        scheduling: true,
        retention_days: 30,
    })
    .unwrap();
    (db, slot)
}

#[test]
fn upgrade_reopens_identically_and_failed_ddl_rolls_back() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("storage");
    fs::create_dir(&path).unwrap();
    let file = path.join("usage.sqlite3");
    let mut db = Connection::open(&file).unwrap();
    migrate(&mut db, &MIGRATIONS[..1]).unwrap();
    db.execute("UPDATE preferences SET retention_days=18", [])
        .unwrap();
    assert!(
        migrate(
            &mut db,
            &[
                MIGRATIONS[0],
                MIGRATIONS[1],
                "DELETE FROM preferences; INVALID SQL"
            ]
        )
        .is_err()
    );
    assert_eq!(
        db.query_row("PRAGMA user_version", [], |r| r.get::<_, i32>(0))
            .unwrap(),
        1
    );
    assert!(db.prepare("SELECT * FROM attempts").is_err());
    // The pools of the version before stay, without a guess about who saw them.
    migrate(&mut db, &MIGRATIONS[..2]).unwrap();
    db.execute_batch(
        "INSERT INTO accounts VALUES('a','w','{}','{}'); INSERT INTO pools VALUES('p','a','w','l')",
    )
    .unwrap();
    drop(db);
    let inspect = || {
        let store = Store::open(dir.path()).unwrap();
        assert_eq!(store.preferences().unwrap().retention_days, 18);
        assert_eq!(
            store
                .0
                .query_row("PRAGMA foreign_keys", [], |r| r.get::<_, i32>(0))
                .unwrap(),
            1
        );
        assert!(store.0.prepare("SELECT * FROM attempts").is_ok());
        let old = "SELECT count(*) FROM pools WHERE id NOT IN (SELECT pool FROM sightings)";
        assert_eq!(
            store.0.query_row(old, [], |r| r.get::<_, i32>(0)).unwrap(),
            1
        );
        drop(store);
        fs::read(&file).unwrap()
    };
    assert_eq!(inspect(), inspect());
}

#[test]
fn a_covered_workday_is_reported_apart_from_the_own_claim() {
    let dir = tempdir().unwrap();
    let (mut db, slot) = setup(dir.path());
    let later = Slot {
        start: at(13),
        until: at(18),
        ..slot
    };
    let tomorrow = Slot {
        start: at(23),
        until: "2026-01-02T04:00:00Z".to_owned().try_into().unwrap(),
        work_date: date!(2026 - 01 - 02),
        ..slot
    };
    assert!(!db.taken(slot, None).unwrap());
    let id = db.claim(slot, at(7)).unwrap().unwrap();
    assert!(db.taken(slot, None).unwrap());
    assert!(!db.taken(slot, Some(id)).unwrap());
    assert!(db.taken(later, None).unwrap());
    assert!(!db.taken(tomorrow, None).unwrap());
    // Nobody knows whether it was sent, so it counts.
    db.transition(id, State::Dispatching, at(7), Reason::Approved)
        .unwrap();
    db.transition(id, State::Uncertain, at(8), Reason::UnknownDelivery)
        .unwrap();
    assert!(db.taken(later, None).unwrap());

    // Surely not sent: another time that day is free, the same one is not.
    let dir = tempdir().unwrap();
    let (mut db, _) = setup(dir.path());
    let id = db.claim(slot, at(7)).unwrap().unwrap();
    db.transition(id, State::Skipped, at(7), Reason::Paused)
        .unwrap();
    assert!(!db.taken(later, None).unwrap());
    assert!(db.taken(slot, None).unwrap());
    assert!(db.claim(slot, at(7)).unwrap().is_none());
}

/// On a slow disk the other connection can hold the lock for longer than the
/// store waits. Then nothing is claimed, and only that is tried again.
fn claim_unlocked(db: &mut Store, slot: Slot) -> Option<AttemptId> {
    let end = Instant::now() + Duration::from_secs(20);
    loop {
        match db.claim(slot, at(7)).map_err(Unavailable::from) {
            Err(Unavailable::Locked) if Instant::now() < end => {}
            claimed => return claimed.unwrap(),
        }
    }
}

#[test]
fn two_connections_one_durable_claim() {
    let dir = tempdir().unwrap();
    let (first, slot) = setup(dir.path());
    let second = Store::open(dir.path()).unwrap();
    let gate = Barrier::new(2);
    std::thread::scope(|scope| {
        let race = |mut db: Store| {
            gate.wait();
            claim_unlocked(&mut db, slot)
        };
        let a = scope.spawn(move || race(first));
        let b = scope.spawn(move || race(second));
        assert_ne!(a.join().unwrap().is_some(), b.join().unwrap().is_some());
    });
    let mut db = Store::open(dir.path()).unwrap();
    assert!(db.claim(slot, at(7)).unwrap().is_none());
    let revised = Slot {
        revision: 2,
        start: at(8),
        ..slot
    };
    assert!(db.overlaps_prior_revision(revised).unwrap());
    assert!(
        !db.overlaps_prior_revision(Slot {
            start: at(12),
            until: at(17),
            ..revised
        })
        .unwrap()
    );
    assert_eq!(
        db.schedule(slot.pool).unwrap().unwrap().zone,
        "Asia/Kolkata"
    );
    assert_eq!(db.message(slot.pool).unwrap().unwrap(), "USER_MESSAGE");
    assert!(db.preferences().unwrap().scheduling);
    let ids = db.attempts(slot.pool, slot.work_date).unwrap();
    assert_eq!(ids.len(), 1);
    let id = ids[0];
    assert!(
        db.transition(id, State::Accepted, at(7), Reason::ProviderAccepted)
            .is_err()
    );
    db.transition(id, State::Dispatching, at(7), Reason::Approved)
        .unwrap();
    drop(db);
    let mut db = Store::open(dir.path()).unwrap();
    assert!(
        db.transition(id, State::Dispatching, at(8), Reason::Approved)
            .is_err()
    );
    db.transition(id, State::Uncertain, at(8), Reason::Interrupted)
        .unwrap();
    assert!(
        db.transition(id, State::Failed, at(9), Reason::NotSent)
            .is_err()
    );
    let events = db.history(id).unwrap();
    assert_eq!(events.len(), 3);
    assert_eq!(
        events[2],
        Transition {
            state: State::Uncertain,
            at: at(8),
            reason: Reason::Interrupted
        }
    );
}

fn try_send(db: &mut Store, slot: Slot, sends: &mut usize) -> Result<()> {
    let id = db.claim(slot, at(7))?.ok_or(Error::Blocked)?;
    db.transition(id, State::Dispatching, at(7), Reason::Approved)?;
    *sends += 1;
    Ok(())
}

/// Two CLIs that report the same confirmed account and allowance.
#[test]
fn a_subscription_seen_by_two_providers_is_used_once() {
    let dir = tempdir().unwrap();
    let (mut db, slot) = setup(dir.path());
    let mut other = fixture();
    other.installation.id.0 =
        serde_json::from_str("\"00000000-0000-4000-8000-000000000077\"").unwrap();
    other.installation.provider = ProviderId::OpenCode;
    db.record(&other).unwrap();
    let shared = Slot {
        pool: other.confirmed_pool(0).unwrap(),
        ..slot
    };
    assert_eq!(shared.pool, slot.pool);

    let mut sends = 0;
    try_send(&mut db, slot, &mut sends).unwrap();
    // Neither the same slot nor a later one on that day, from any connection.
    let mut second = Store::open(dir.path()).unwrap();
    for start in [slot.start, at(8), at(12)] {
        let again = Slot {
            start,
            until: at(17),
            ..shared
        };
        assert!(try_send(&mut second, again, &mut sends).is_err());
    }
    assert_eq!(sends, 1);

    // Without a confirmed identity there is no pool to claim at all.
    let Field::Known(pools) = &mut other.pools else {
        panic!("pools expected")
    };
    pools[0].identity = mms_domain::Identity::Unresolved;
    assert_eq!(other.confirmed_pool(0), None);
}

#[test]
fn locked_full_and_future_ledgers_cannot_send() {
    let dir = tempdir().unwrap();
    let (mut db, slot) = setup(dir.path());
    let mut sends = 0;
    let other = Store::open(dir.path()).unwrap();
    other.0.execute_batch("BEGIN IMMEDIATE").unwrap();
    let Err(Error::Database(e)) = try_send(&mut db, slot, &mut sends) else {
        panic!("expected busy")
    };
    assert_eq!(e.sqlite_error_code(), Some(ErrorCode::DatabaseBusy));
    other.0.execute_batch("ROLLBACK").unwrap();
    // Force a real SQLITE_FULL during the second transition, after reservation.
    db.0.execute_batch(
        "CREATE TABLE pressure(data BLOB);
      CREATE TRIGGER fill AFTER INSERT ON transitions WHEN NEW.state='dispatching'
      BEGIN INSERT INTO pressure VALUES(zeroblob(1048576)); END;
      PRAGMA max_page_count=64;",
    )
    .unwrap();
    let Err(Error::Database(e)) = try_send(&mut db, slot, &mut sends) else {
        panic!("expected full")
    };
    assert_eq!(e.sqlite_error_code(), Some(ErrorCode::DiskFull));
    let id = db.attempts(slot.pool, slot.work_date).unwrap()[0];
    assert_eq!(db.history(id).unwrap().len(), 1);
    other.0.execute_batch("PRAGMA user_version=999").unwrap();
    assert!(matches!(
        try_send(&mut db, slot, &mut sends),
        Err(Error::NewerSchema)
    ));
    drop(other);
    drop(db);
    let file = dir.path().join("storage/usage.sqlite3");
    let before = fs::read(&file).unwrap();
    assert!(matches!(Store::open(dir.path()), Err(Error::NewerSchema)));
    assert_eq!(before, fs::read(file).unwrap());
    assert_eq!(sends, 0);
}

#[test]
fn provider_clear_preserves_other_samples_and_claims() {
    let dir = tempdir().unwrap();
    let (mut db, slot) = setup(dir.path());
    let id = db.claim(slot, at(7)).unwrap().unwrap();
    let mut other = fixture();
    other.installation.provider = ProviderId::OpenCode;
    other.installation.id = decode(r#""00000000-0000-4000-8000-000000000099""#.into()).unwrap();
    db.record(&other).unwrap();
    assert_eq!(db.recent(slot.pool, 20).unwrap().len(), 4);
    assert_eq!(db.clear_history(ProviderId::Codex).unwrap(), 3);
    assert_eq!(db.recent(slot.pool, 20).unwrap().len(), 2);
    assert_eq!(db.history(id).unwrap()[0].state, State::Claimed);
    assert!(db.claim(slot, at(7)).unwrap().is_none());
    drop(db);
    let file = dir.path().join("storage/usage.sqlite3");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(file.metadata().unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(
            file.parent()
                .unwrap()
                .metadata()
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o700
        );
    }
    let contents = fs::read(file).unwrap();
    let text = String::from_utf8_lossy(&contents);
    assert!(text.contains("USER_MESSAGE"));
    assert!(!text.contains("_MARKER"));
}

#[test]
fn bounded_retention_and_reset_pause_even_on_failure() {
    let dir = tempdir().unwrap();
    let (mut db, slot) = setup(dir.path());
    assert_eq!(db.preferences().unwrap().retention_days, 30);
    let id = db.claim(slot, at(7)).unwrap().unwrap();
    db.0.execute_batch("INSERT INTO observations(pool,installation,observed_at,meter)
        SELECT pool,installation,observed_at,meter FROM observations CROSS JOIN
        (WITH RECURSIVE n(x) AS (VALUES(1) UNION ALL SELECT x+1 FROM n WHERE x<170) SELECT * FROM n)").unwrap();
    assert_eq!(
        db.cleanup("2026-01-31T00:00:00Z".to_owned().try_into().unwrap())
            .unwrap(),
        0
    );
    let now = "2026-02-01T00:00:00Z".to_owned().try_into().unwrap();
    assert_eq!(db.cleanup(now).unwrap(), 500);
    assert_eq!(db.cleanup(now).unwrap(), 13);
    db.0.execute_batch("CREATE TRIGGER break_reset BEFORE DELETE ON accounts BEGIN SELECT RAISE(ABORT,'stop'); END").unwrap();
    assert!(db.reset().is_err());
    assert!(!db.preferences().unwrap().scheduling);
    assert!(
        db.transition(id, State::Dispatching, at(7), Reason::Approved)
            .is_err()
    );
    db.0.execute_batch("DROP TRIGGER break_reset").unwrap();
    db.reset().unwrap();
    assert!(!db.preferences().unwrap().scheduling);
    assert!(db.history(id).unwrap().is_empty());
    assert!(db.message(slot.pool).unwrap().is_none());
    assert!(db.schedule(slot.pool).unwrap().is_none());
}

#[test]
fn revised_schedule_blocks_old_dispatch_and_terminal_states_stay_closed() {
    let dir = tempdir().unwrap();
    let (mut db, slot) = setup(dir.path());
    let old = db.claim(slot, at(7)).unwrap().unwrap();
    let mut schedule = db.schedule(slot.pool).unwrap().unwrap();
    schedule.revision += 1;
    db.save_schedule(slot.pool, &schedule, None).unwrap();
    assert!(
        db.transition(old, State::Dispatching, at(7), Reason::Approved)
            .is_err()
    );
    db.transition(old, State::Skipped, at(7), Reason::Ineligible)
        .unwrap();
    let revised = Slot {
        revision: 2,
        start: at(8),
        ..slot
    };
    assert!(!db.overlaps_prior_revision(revised).unwrap());
    for (hour, state, reason) in [
        (8, State::Failed, Reason::NotSent),
        (9, State::Accepted, Reason::ProviderAccepted),
    ] {
        let now = at(hour);
        let id = db
            .claim(
                Slot {
                    start: now,
                    ..revised
                },
                now,
            )
            .unwrap()
            .unwrap();
        db.transition(id, State::Dispatching, now, Reason::Approved)
            .unwrap();
        db.transition(id, state, now, reason).unwrap();
        assert!(
            db.transition(id, State::Dispatching, now, Reason::Approved)
                .is_err()
        );
    }
}

#[test]
fn missing_identity_and_disabled_history_create_no_samples() {
    let dir = tempdir().unwrap();
    let mut db = Store::open(dir.path()).unwrap();
    assert_eq!(
        db.preferences().unwrap(),
        Preferences {
            scheduling: false,
            retention_days: 30
        }
    );
    let mut sample = fixture();
    let pool = sample.confirmed_pool(0).unwrap();
    sample.account = Field::Missing(mms_domain::Missing::Unverified);
    db.record(&sample).unwrap();
    assert!(db.recent(pool, 10).unwrap().is_empty());
    db.set_preferences(&Preferences {
        scheduling: false,
        retention_days: 0,
    })
    .unwrap();
    db.record(&fixture()).unwrap();
    assert!(db.recent(pool, 10).unwrap().is_empty());
}

#[test]
fn revised_claim_respects_both_local_date_and_utc_overlap() {
    for (state, reason) in [
        (State::Accepted, Reason::ProviderAccepted),
        (State::Uncertain, Reason::UnknownDelivery),
        (State::Skipped, Reason::Paused),
    ] {
        let dir = tempdir().unwrap();
        let (mut db, slot) = setup(dir.path());
        let id = db.claim(slot, at(7)).unwrap().unwrap();
        if state != State::Skipped {
            db.transition(id, State::Dispatching, at(7), Reason::Approved)
                .unwrap();
        }
        db.transition(id, state, at(7), reason).unwrap();
        let revised = Slot {
            revision: 2,
            start: at(8),
            ..slot
        };
        assert_eq!(
            db.claim(revised, at(8)).unwrap().is_some(),
            state == State::Skipped
        );
        // Both disjoint windows on one day and overlapping windows spanning
        // different intended work dates are protected.
        assert!(
            db.claim(
                Slot {
                    start: at(13),
                    until: at(18),
                    ..revised
                },
                at(13)
            )
            .unwrap()
            .is_none()
        );
        let other_day = Slot {
            work_date: date!(2026 - 01 - 02),
            start: at(9),
            ..revised
        };
        assert!(db.claim(other_day, at(9)).unwrap().is_none());
        assert!(
            db.claim(
                Slot {
                    start: at(12),
                    until: at(17),
                    ..other_day
                },
                at(12)
            )
            .unwrap()
            .is_some()
        );
    }
}

#[test]
fn two_connections_cannot_claim_distinct_slots_on_one_workday() {
    let dir = tempdir().unwrap();
    let (mut first, slot) = setup(dir.path());
    let mut second = Store::open(dir.path()).unwrap();
    let revised = Slot {
        revision: 2,
        start: at(13),
        until: at(18),
        ..slot
    };
    let gate = Barrier::new(2);
    std::thread::scope(|scope| {
        let a = scope.spawn(|| {
            gate.wait();
            claim_unlocked(&mut first, slot)
        });
        let b = scope.spawn(|| {
            gate.wait();
            claim_unlocked(&mut second, revised)
        });
        assert_ne!(a.join().unwrap().is_some(), b.join().unwrap().is_some());
    });
    assert_eq!(first.attempts(slot.pool, slot.work_date).unwrap().len(), 1);
}

#[test]
fn open_failures_map_to_a_recoverable_reason() {
    let sqlite = |code| Error::Database(rusqlite::Error::SqliteFailure(code, None));
    for (code, reason) in [
        (rusqlite::ffi::SQLITE_FULL, Unavailable::DiskFull),
        (rusqlite::ffi::SQLITE_BUSY, Unavailable::Locked),
        (rusqlite::ffi::SQLITE_CORRUPT, Unavailable::Damaged),
        (rusqlite::ffi::SQLITE_CANTOPEN, Unavailable::Inaccessible),
        (rusqlite::ffi::SQLITE_READONLY, Unavailable::Inaccessible),
    ] {
        let error = sqlite(rusqlite::ffi::Error::new(code));
        assert_eq!(Unavailable::from(error), reason);
    }
    let full = std::io::Error::from(std::io::ErrorKind::StorageFull);
    assert_eq!(Unavailable::from(Error::from(full)), Unavailable::DiskFull);
}

#[test]
fn links_remove_consent_and_reset_removes_links() {
    let dir = tempdir().unwrap();
    let (mut db, slot) = setup(dir.path());
    let snapshot = fixture();
    let installation = snapshot.installation.id;
    let known = db.known_pools(ProviderId::Codex).unwrap();
    assert_eq!(known.len(), 2);
    assert!(known.contains(&slot.pool));
    assert!(db.known_pools(ProviderId::ClaudeCode).unwrap().is_empty());
    let samples = db.recent(slot.pool, 20).unwrap();
    // The same sample read again is still one sample.
    db.record(&snapshot).unwrap();
    assert_eq!(db.recent(slot.pool, 20).unwrap(), samples);

    let from: mms_domain::AllowanceId =
        decode(r#""00000000-0000-4000-8000-000000000098""#.into()).unwrap();
    // A failure leaves the schedule and no link.
    db.0.execute_batch("CREATE TRIGGER break_link BEFORE DELETE ON schedules BEGIN SELECT RAISE(ABORT,'stop'); END").unwrap();
    assert!(db.link(from, slot.pool, &snapshot).is_err());
    assert!(db.links(installation).unwrap().is_empty());
    assert!(db.message(slot.pool).unwrap().is_some());
    db.0.execute_batch("DROP TRIGGER break_link").unwrap();

    let id = db.claim(slot, at(7)).unwrap().unwrap();
    db.link(from, slot.pool, &snapshot).unwrap();
    assert_eq!(db.links(installation).unwrap(), [(from, slot.pool)]);
    assert!(db.schedule(slot.pool).unwrap().is_none());
    assert!(db.message(slot.pool).unwrap().is_none());
    assert_eq!(db.recent(slot.pool, 20).unwrap(), samples);
    assert_eq!(db.history(id).unwrap()[0].state, State::Claimed);

    let other = known.into_iter().find(|pool| *pool != slot.pool).unwrap();
    db.link(from, other, &snapshot).unwrap();
    assert_eq!(db.links(installation).unwrap(), [(from, other)]);
    db.unlink(installation, from).unwrap();
    assert!(db.links(installation).unwrap().is_empty());

    db.link(from, slot.pool, &snapshot).unwrap();
    db.reset().unwrap();
    assert!(db.links(installation).unwrap().is_empty());
    assert!(db.known_pools(ProviderId::Codex).unwrap().is_empty());
}

#[test]
fn setup_is_kept_without_touching_scheduling_and_a_reset_clears_it() {
    let dir = tempdir().unwrap();
    let mut db = Store::open(dir.path()).unwrap();
    assert_eq!(db.setup().unwrap(), Setup::default());
    let chosen = Chosen {
        path: "/opt/tools/codex".into(),
        confirmed: Some("/opt/tools/codex-1".into()),
    };
    // Choosing a CLI does not connect it, and neither forgets the other.
    db.save_chosen(ProviderId::Codex, &chosen).unwrap();
    let codex = |db: &Store| db.setup().unwrap().connections[0].clone();
    assert_eq!(codex(&db).connected, None);
    db.save_connected(ProviderId::Codex, true).unwrap();
    db.save_connected(ProviderId::Codex, false).unwrap();
    db.finish_setup().unwrap();
    drop(db);
    let mut db = Store::open(dir.path()).unwrap();
    let decided = Decided {
        provider: ProviderId::Codex,
        connected: Some(false),
        chosen: Some(chosen),
    };
    assert_eq!(codex(&db), decided);
    assert!(db.setup().unwrap().finished);
    assert!(!db.preferences().unwrap().scheduling);
    db.reset().unwrap();
    assert_eq!(db.setup().unwrap(), Setup::default());
}

fn window(seen: UtcInstant, reset: UtcInstant) -> Snapshot {
    let mut snapshot = fixture();
    let Field::Known(pools) = &mut snapshot.pools else {
        unreachable!()
    };
    let Field::Known(meters) = &mut pools[0].meters else {
        unreachable!()
    };
    meters[0].observed_at = Field::Known(seen);
    meters[0].reset_at = Field::Known(reset);
    snapshot
}

fn accepted(db: &mut Store, slot: Slot) -> AttemptId {
    let id = db.claim(slot, at(7)).unwrap().unwrap();
    for (state, reason) in [
        (State::Dispatching, Reason::Approved),
        (State::Accepted, Reason::ProviderAccepted),
    ] {
        db.transition(id, state, at(7), reason).unwrap();
    }
    id
}

#[test]
fn an_upgrade_keeps_attempts_and_a_later_reading_confirms_only_their_own_period() {
    let dir = tempdir().unwrap();
    let (mut db, slot) = setup(dir.path());
    let id = accepted(&mut db, slot);
    let before = db.history(id).unwrap();
    before_activity(&db);
    db.0.execute_batch("DROP TABLE plans; DROP TABLE confirmations; PRAGMA user_version=5")
        .unwrap();
    drop(db);
    let mut db = Store::open(dir.path()).unwrap();
    assert_eq!(db.history(id).unwrap(), before);
    // Without samples the confirmation still arrives.
    db.set_preferences(&Preferences {
        scheduling: true,
        retention_days: 0,
    })
    .unwrap();
    // Read before the request ended, and periods that began before or after it.
    for (seen, reset) in [(6, 11), (8, 11), (9, 13)] {
        db.record(&window(at(seen), at(reset))).unwrap();
        assert_eq!(db.confirmed_reset(id).unwrap(), None);
    }
    for reset in ["2026-01-01T12:00:20Z", "2026-01-01T12:00:40Z"] {
        let reset = reset.to_owned().try_into().unwrap();
        db.record(&window(at(8), reset)).unwrap();
    }
    let first = "2026-01-01T12:00:20Z".to_owned().try_into().unwrap();
    assert_eq!(db.confirmed_reset(id).unwrap(), Some(first));
    // Acceptance stays as it was.
    assert_eq!(db.history(id).unwrap(), before);
    db.reset().unwrap();
    let left = "SELECT count(*) FROM confirmations";
    let left: i64 = db.0.query_row(left, [], |row| row.get(0)).unwrap();
    assert_eq!(left, 0);
}

#[test]
fn only_an_accepted_request_can_be_confirmed() {
    let dir = tempdir().unwrap();
    let (mut db, slot) = setup(dir.path());
    let id = db.claim(slot, at(7)).unwrap().unwrap();
    db.transition(id, State::Dispatching, at(7), Reason::Approved)
        .unwrap();
    db.transition(id, State::Uncertain, at(7), Reason::UnknownDelivery)
        .unwrap();
    db.confirm(id, at(12)).unwrap();
    db.record(&window(at(8), at(12))).unwrap();
    assert_eq!(db.confirmed_reset(id).unwrap(), None);

    let tomorrow = Slot {
        start: at(13),
        until: at(18),
        work_date: date!(2026 - 01 - 02),
        ..slot
    };
    let id = accepted(&mut db, tomorrow);
    db.confirm(id, at(12)).unwrap();
    db.confirm(id, at(13)).unwrap();
    assert_eq!(db.confirmed_reset(id).unwrap(), Some(at(12)));
}

#[test]
fn a_restart_closes_open_attempts_once_and_never_frees_a_dispatched_one() {
    let dir = tempdir().unwrap();
    let (mut db, slot) = setup(dir.path());
    let other = Slot {
        pool: fixture().confirmed_pool(1).unwrap(),
        ..slot
    };
    let claimed = db.claim(other, at(7)).unwrap().unwrap();
    let sending = db.claim(slot, at(7)).unwrap().unwrap();
    db.transition(sending, State::Dispatching, at(7), Reason::Approved)
        .unwrap();
    drop(db);

    let mut db = Store::open(dir.path()).unwrap();
    let closed = [
        (claimed, other.pool, State::Skipped),
        (sending, slot.pool, State::Uncertain),
    ];
    assert_eq!(db.reconcile(at(8)).unwrap(), closed);
    assert_eq!(db.reconcile(at(9)).unwrap(), []);
    for (id, _, state) in closed {
        let last = db.history(id).unwrap().pop().unwrap();
        assert_eq!((last.state, last.reason), (state, Reason::Interrupted));
    }
    let later = |slot| Slot {
        start: at(13),
        until: at(18),
        ..slot
    };
    assert!(db.claim(slot, at(8)).unwrap().is_none());
    assert!(db.claim(later(slot), at(8)).unwrap().is_none());
    // The claim was never sent, so only its own slot is used up.
    assert!(db.claim(other, at(8)).unwrap().is_none());
    assert!(db.claim(later(other), at(8)).unwrap().is_some());
}

/// Takes back the migrations after version seven.
fn before_activity(db: &Store) {
    db.0.execute_batch(
        "DROP TABLE job_attempts; DROP TABLE queue_results; DROP TABLE queue_inputs; DROP TABLE queue_tasks;
         DROP TABLE queue_settings; ALTER TABLE observations DROP COLUMN context;
         DROP TABLE blocks; DROP TABLE reminders;
         ALTER TABLE attempts DROP COLUMN provider; ALTER TABLE attempts DROP COLUMN zone;
         ALTER TABLE preferences DROP COLUMN quiet_start;
         ALTER TABLE preferences DROP COLUMN quiet_end;
         ALTER TABLE preferences DROP COLUMN reminder_details; PRAGMA user_version=7",
    )
    .unwrap();
}

fn chosen() -> Plan {
    Plan {
        provider: ProviderId::ClaudeCode,
        breaks: vec![(720, 750)],
        days_off: vec![date!(2026 - 01 - 02)],
        request_minute: None,
        active_minutes: std::num::NonZeroU16::new(180),
        reserve: 10,
        reminder: false,
    }
}
fn message(text: &str) -> Message {
    text.to_owned().try_into().unwrap()
}
fn saved(db: &Store, pool: PoolId) -> Saved {
    let mut all = db.plans().unwrap();
    all.retain(|saved| saved.pool == pool);
    all.pop().unwrap()
}

#[test]
fn a_paused_upgrade_preserves_consent_and_blocks_repeat_requests() {
    let dir = tempdir().unwrap();
    let (mut db, mut slot) = setup(dir.path());
    let other = Slot {
        pool: fixture().confirmed_pool(1).unwrap(),
        ..slot
    };
    let pool = slot.pool;
    let hours = db.schedule(pool).unwrap().unwrap();
    let base = db
        .save_plan(pool, 1, &hours, &message("hi"), &chosen())
        .unwrap();
    slot.revision = db.confirm_plan(pool, base).unwrap();
    let sending = db.claim(slot, at(7)).unwrap().unwrap();
    db.transition(sending, State::Dispatching, at(7), Reason::Approved)
        .unwrap();
    let pending = db.claim(other, at(7)).unwrap().unwrap();
    db.set_preferences(&Preferences {
        scheduling: false,
        retention_days: 30,
    })
    .unwrap();
    // Consent applies to the previous message only.
    db.save_plan(pool, slot.revision, &hours, &message("hello"), &chosen())
        .unwrap();
    let before = saved(&db, pool);
    before_activity(&db);
    drop(db);

    let mut db = Store::open(dir.path()).unwrap();
    assert_eq!(
        db.reconcile(at(8)).unwrap(),
        [
            (sending, pool, State::Uncertain),
            (pending, other.pool, State::Skipped),
        ]
    );
    assert!(!db.preferences().unwrap().scheduling);
    let plans = db.plans().unwrap();
    assert_eq!(plans, [before]);
    let plan = &plans[0];
    assert_eq!(plan.confirmed, Some(slot.revision));
    assert!(!plan.enabled());
    assert!(db.claim(slot, at(8)).unwrap().is_none());
    let revised = Slot {
        revision: plan.schedule.revision,
        start: at(8),
        ..slot
    };
    assert!(db.claim(revised, at(8)).unwrap().is_none());
}

#[test]
fn a_schedule_from_before_the_new_values_is_incomplete_and_can_be_completed() {
    let dir = tempdir().unwrap();
    let (db, slot) = setup(dir.path());
    before_activity(&db);
    db.0.execute_batch("DROP TABLE plans; PRAGMA user_version=6")
        .unwrap();
    drop(db);
    let mut db = Store::open(dir.path()).unwrap();
    let old = saved(&db, slot.pool);
    assert_eq!(old.schedule, db.schedule(slot.pool).unwrap().unwrap());
    assert_eq!(old.message, Some(message("USER_MESSAGE")));
    assert_eq!((&old.plan, old.enabled()), (&None, false));
    assert!(matches!(db.confirm_plan(slot.pool, 1), Err(Error::Blocked)));
    assert!(db.skip_request(slot.pool, 1, Some(slot.work_date)).is_err());
    assert_eq!(saved(&db, slot.pool), old);

    let next = db.save_plan(slot.pool, 1, &old.schedule, &message("hi"), &chosen());
    assert_eq!(next.unwrap(), 2);
    drop(db);
    let mut db = Store::open(dir.path()).unwrap();
    let new = saved(&db, slot.pool);
    assert_eq!(new.plan, Some(chosen()));
    assert_eq!((new.schedule.revision, new.enabled()), (2, false));
    // The old form knows nothing of the rest.
    let mut schedule = new.schedule;
    schedule.revision = 3;
    db.save_schedule(slot.pool, &schedule, Some("hi")).unwrap();
    assert_eq!(saved(&db, slot.pool).plan, None);
}

#[test]
fn of_two_edits_from_one_revision_the_second_changes_nothing() {
    let dir = tempdir().unwrap();
    let (mut one, slot) = setup(dir.path());
    let mut two = Store::open(dir.path()).unwrap();
    let hours = one.schedule(slot.pool).unwrap().unwrap();
    let save = |db: &mut Store, base, text| {
        db.save_plan(slot.pool, base, &hours, &message(text), &chosen())
    };
    assert_eq!(save(&mut one, 1, "first").unwrap(), 2);
    let first = saved(&two, slot.pool);
    // Also for a window that believes there is no schedule yet.
    for base in [0, 1, 3] {
        assert!(matches!(save(&mut two, base, "x"), Err(Error::Outdated)));
        assert!(matches!(
            two.confirm_plan(slot.pool, base),
            Err(Error::Outdated)
        ));
        assert!(matches!(
            two.skip_request(slot.pool, base, None),
            Err(Error::Outdated)
        ));
    }
    assert_eq!(saved(&two, slot.pool), first);
    assert_eq!(save(&mut two, 2, "second").unwrap(), 3);
}

#[test]
fn a_confirmation_counts_only_for_what_was_confirmed() {
    let dir = tempdir().unwrap();
    let (mut db, slot) = setup(dir.path());
    let pool = slot.pool;
    let hours = db.schedule(pool).unwrap().unwrap();
    db.save_plan(pool, 1, &hours, &message("hi"), &chosen())
        .unwrap();
    assert!(!saved(&db, pool).enabled());
    assert_eq!(db.confirm_plan(pool, 2).unwrap(), 3);
    assert!(saved(&db, pool).enabled());

    // A skipped day and the reminder are not part of it.
    let day = Some(slot.work_date);
    assert_eq!(db.skip_request(pool, 3, day).unwrap(), 4);
    let reminder = Plan {
        reminder: true,
        ..chosen()
    };
    db.save_plan(pool, 4, &hours, &message("hi"), &reminder)
        .unwrap();
    drop(db);
    let mut db = Store::open(dir.path()).unwrap();
    let now = saved(&db, pool);
    assert!(now.enabled() && now.plan == Some(reminder.clone()));
    assert_eq!(now.skipped, day);

    // Everything else is.
    let mut revision = 5;
    let original = hours.clone();
    let zone = Schedule {
        zone: "Europe/Berlin".into(),
        ..hours.clone()
    };
    let days = Schedule {
        weekdays: 1,
        ..hours.clone()
    };
    let start = Schedule {
        start_minute: 541,
        ..hours.clone()
    };
    let end = Schedule {
        end_minute: 1081,
        ..hours.clone()
    };
    let same = |change: fn(&mut Plan)| {
        let mut plan = reminder.clone();
        change(&mut plan);
        plan
    };
    for (hours, text, plan) in [
        (&zone, "hi", reminder.clone()),
        (&days, "hi", reminder.clone()),
        (&start, "hi", reminder.clone()),
        (&end, "hi", reminder.clone()),
        (&hours, "hello", reminder.clone()),
        (&hours, "hi", same(|p| p.provider = ProviderId::Codex)),
        (&hours, "hi", same(|p| p.breaks.clear())),
        (&hours, "hi", same(|p| p.days_off.clear())),
        (&hours, "hi", same(|p| p.request_minute = Some(420))),
        (&hours, "hi", same(|p| p.active_minutes = None)),
        (&hours, "hi", same(|p| p.reserve = 11)),
    ] {
        db.save_plan(pool, revision, hours, &message(text), &plan)
            .unwrap();
        let now = saved(&db, pool);
        assert!(!now.enabled() && now.confirmed == Some(revision));
        // To go back to what was confirmed is an edit as well.
        db.save_plan(pool, revision + 1, &original, &message("hi"), &reminder)
            .unwrap();
        assert!(!saved(&db, pool).enabled());
        revision = db.confirm_plan(pool, revision + 2).unwrap();
    }

    db.disable_plans(None).unwrap();
    let now = saved(&db, pool);
    assert_eq!((now.enabled(), now.confirmed), (false, None));
    assert_eq!(now.schedule.revision, revision + 1);
    db.disable_plans(Some(pool)).unwrap();
    assert_eq!(saved(&db, pool), now);
}

#[test]
fn a_failed_write_leaves_the_saved_schedule_as_it_was() {
    let dir = tempdir().unwrap();
    let (mut db, slot) = setup(dir.path());
    let pool = slot.pool;
    let hours = db.schedule(pool).unwrap().unwrap();
    db.save_plan(pool, 1, &hours, &message("hi"), &chosen())
        .unwrap();
    db.confirm_plan(pool, 2).unwrap();
    let before = saved(&db, pool);
    let reminder = Plan {
        reminder: true,
        ..chosen()
    };
    // The last trigger lets the plan pass and stops carrying its confirmation.
    for on in [
        "UPDATE ON schedules",
        "UPDATE ON messages",
        "UPDATE OF reserve ON plans",
        "UPDATE OF confirmed ON plans",
    ] {
        let trigger = format!(
            "CREATE TRIGGER stop BEFORE {on} BEGIN SELECT RAISE(ABORT,'PRIVATE_MARKER'); END"
        );
        db.0.execute_batch(&trigger).unwrap();
        let result = db.save_plan(pool, 3, &hours, &message("hi"), &reminder);
        assert!(!result.unwrap_err().to_string().contains("PRIVATE"));
        if !on.contains("messages") && !on.contains("reserve") {
            assert!(db.confirm_plan(pool, 3).is_err());
            assert!(db.disable_plans(None).is_err());
            assert!(db.skip_request(pool, 3, Some(slot.work_date)).is_err());
        }
        assert_eq!(saved(&db, pool), before, "{on}");
        db.0.execute_batch("DROP TRIGGER stop").unwrap();
    }
}

#[test]
fn a_new_link_and_a_reset_remove_the_whole_schedule() {
    let dir = tempdir().unwrap();
    let (mut db, slot) = setup(dir.path());
    let hours = db.schedule(slot.pool).unwrap().unwrap();
    let count = |db: &Store| -> i64 {
        db.0.query_row("SELECT count(*) FROM plans", [], |r| r.get(0))
            .unwrap()
    };
    db.save_plan(slot.pool, 1, &hours, &message("hi"), &chosen())
        .unwrap();
    let from = decode(r#""00000000-0000-4000-8000-000000000098""#.into()).unwrap();
    db.link(from, slot.pool, &fixture()).unwrap();
    assert_eq!((db.plans().unwrap().len(), count(&db)), (0, 0));
    db.save_plan(slot.pool, 0, &hours, &message("hi"), &chosen())
        .unwrap();
    assert_eq!(count(&db), 1);
    db.reset().unwrap();
    assert_eq!((db.plans().unwrap().len(), count(&db)), (0, 0));
}

mod activity;
mod queue;
