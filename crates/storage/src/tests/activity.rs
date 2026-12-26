use super::*;

const ALL: Filter = Filter {
    provider: None,
    from: None,
    until: None,
    outcome: None,
};

/// A slot of the same pool, `days` later.
fn later(slot: Slot, days: u8) -> Slot {
    let after = Duration::from_secs(u64::from(days) * 24 * 60 * 60);
    Slot {
        start: slot.start.after(after),
        until: slot.until.after(after),
        work_date: slot.work_date + after,
        ..slot
    }
}
fn block(slot: Slot, reason: &str) -> Block {
    Block {
        pool: slot.pool,
        work_date: slot.work_date,
        provider: ProviderId::Codex,
        zone: "Asia/Kolkata".into(),
        planned: slot.start,
        at: slot.start,
        reason: reason.into(),
    }
}
fn outcomes(db: &Store, filter: &Filter) -> Vec<Outcome> {
    let (entries, _) = db.activity(filter, 100).unwrap();
    entries.iter().map(|entry| entry.outcome).collect()
}

#[test]
fn activity_is_the_ledger_and_the_blocked_starts_and_changes_nothing() {
    let dir = tempdir().unwrap();
    let (mut db, first) = setup(dir.path());
    // An attempt from before the upgrade has no provider and no zone.
    let id = accepted(&mut db, first);
    before_activity(&db);
    drop(db);
    let mut db = Store::open(dir.path()).unwrap();
    let schedule = db.schedule(first.pool).unwrap().unwrap();
    db.save_plan(first.pool, 1, &schedule, &message("hi"), &chosen())
        .unwrap();
    let slot = |days| Slot {
        revision: 2,
        ..later(first, days)
    };
    let end = |db: &mut Store, days, steps: &[(State, Reason)]| {
        let id = db.claim(slot(days), slot(days).start).unwrap().unwrap();
        for (state, reason) in steps {
            db.transition(id, *state, slot(days).start, *reason)
                .unwrap();
        }
        id
    };
    let sent = (State::Dispatching, Reason::Approved);
    let id_two = end(
        &mut db,
        1,
        &[sent, (State::Accepted, Reason::ProviderAccepted)],
    );
    db.confirm(id_two, slot(1).until).unwrap();
    end(&mut db, 2, &[(State::Skipped, Reason::Ineligible)]);
    db.block(&block(slot(2), "signed_out")).unwrap();
    end(
        &mut db,
        3,
        &[sent, (State::Failed, Reason::ProviderRejected)],
    );
    end(&mut db, 4, &[sent]);
    db.reconcile(slot(4).start).unwrap();
    end(&mut db, 5, &[]);
    // However often it is told, one workday has one entry and the last reason.
    for reason in ["paused", "paused", "signed_out"] {
        db.block(&block(slot(6), reason)).unwrap();
    }

    let (entries, more) = db.activity(&ALL, 100).unwrap();
    assert!(!more);
    let found: Vec<_> = entries.iter().map(|entry| entry.outcome).collect();
    use Outcome::*;
    let all = [
        Blocked, Open, Uncertain, Failed, Skipped, Confirmed, Accepted,
    ];
    assert_eq!(found, all);
    assert_eq!(entries[0].block.as_deref(), Some("signed_out"));
    assert_eq!((entries[0].sent, entries[0].reason), (None, None));
    assert_eq!(entries[1].sent, None);
    assert_eq!(entries[4].block.as_deref(), Some("signed_out"));
    assert_eq!(entries[4].reason, Some(Reason::Ineligible));
    assert_eq!(entries[5].reset, Some(slot(1).until));
    assert_eq!(entries[5].provider, Some(ProviderId::ClaudeCode));
    assert_eq!(entries[5].zone.as_deref(), Some("Asia/Kolkata"));
    let old = &entries[6];
    assert_eq!((old.provider, &old.zone, old.reset), (None, &None, None));
    assert_eq!((old.planned, old.sent), (first.start, Some(at(7))));
    assert_eq!(db.history(id).unwrap().len(), 3);

    // The zone is the one of that day, also after the schedule moved.
    let moved = Schedule {
        zone: "America/New_York".into(),
        ..schedule
    };
    db.save_plan(first.pool, 2, &moved, &message("hi"), &chosen())
        .unwrap();
    let (again, _) = db.activity(&ALL, 100).unwrap();
    assert_eq!(again, entries);

    // Filters and the limit work in the store.
    for (index, outcome) in all.into_iter().enumerate() {
        let filter = Filter {
            outcome: Some(outcome),
            ..ALL
        };
        assert_eq!(
            db.activity(&filter, 9).unwrap().0,
            entries[index..=index].to_vec()
        );
    }
    let codex = Filter {
        provider: Some(ProviderId::Codex),
        ..ALL
    };
    assert_eq!(outcomes(&db, &codex), [Blocked]);
    let days = Filter {
        from: Some("2026-01-02".into()),
        until: Some("2026-01-03".into()),
        ..ALL
    };
    assert_eq!(outcomes(&db, &days), [Skipped, Confirmed]);
    let (some, more) = db.activity(&ALL, 6).unwrap();
    assert_eq!((&some[..], more), (&entries[..6], true));
    assert!(!db.activity(&ALL, 7).unwrap().1);
}

#[test]
fn a_reminder_is_claimed_once_by_all_copies_whatever_the_clock_shows() {
    let dir = tempdir().unwrap();
    let (mut db, slot) = setup(dir.path());
    let (pool, day) = (slot.pool, slot.work_date);
    let mut other = Store::open(dir.path()).unwrap();
    assert!(!db.reminded(pool, Remind::Start, day).unwrap());
    assert!(db.claim_reminder(pool, Remind::Start, day, at(7)).unwrap());
    // Another copy, a clock set back, and a launch after a crash.
    assert!(
        !other
            .claim_reminder(pool, Remind::Start, day, at(8))
            .unwrap()
    );
    assert!(!db.claim_reminder(pool, Remind::Start, day, at(3)).unwrap());
    drop((db, other));
    let mut db = Store::open(dir.path()).unwrap();
    assert!(db.reminded(pool, Remind::Start, day).unwrap());
    assert!(!db.claim_reminder(pool, Remind::Start, day, at(9)).unwrap());
    // Another event and another workday are their own.
    assert!(db.claim_reminder(pool, Remind::Reset, day, at(9)).unwrap());
    let next = day.next_day().unwrap();
    assert!(db.claim_reminder(pool, Remind::Start, next, at(9)).unwrap());
    // It takes no slot in the ledger.
    assert!(db.attempts(pool, day).unwrap().is_empty());
    assert!(db.claim(slot, at(7)).unwrap().is_some());

    db.0.execute_batch("PRAGMA query_only=ON").unwrap();
    assert!(
        db.claim_reminder(pool, Remind::Blocked, day, at(9))
            .is_err()
    );
    db.0.execute_batch("PRAGMA query_only=OFF").unwrap();
    assert!(!db.reminded(pool, Remind::Blocked, day).unwrap());
}

#[test]
fn clearing_and_expiry_never_free_a_workday() {
    let dir = tempdir().unwrap();
    let (mut db, slot) = setup(dir.path());
    accepted(&mut db, slot);
    let (pool, day) = (slot.pool, slot.work_date);
    assert!(db.claim_reminder(pool, Remind::Start, day, at(7)).unwrap());
    db.block(&block(later(slot, 1), "paused")).unwrap();
    db.block(&Block {
        provider: ProviderId::ClaudeCode,
        ..block(later(slot, 2), "paused")
    })
    .unwrap();

    assert!(db.clear_history(ProviderId::Codex).unwrap() > 1);
    assert!(db.recent(pool, 10).unwrap().is_empty());
    assert_eq!(outcomes(&db, &ALL), [Outcome::Blocked, Outcome::Accepted]);
    db.set_retention(0).unwrap();
    assert!(db.preferences().unwrap().scheduling);
    let years = Duration::from_secs(3 * 365 * 24 * 60 * 60);
    while db.cleanup(at(7).after(years)).unwrap() > 0 {}
    assert_eq!(outcomes(&db, &ALL), [Outcome::Accepted]);

    // Another time on the same workday, and also with a clock set back.
    let again = Slot {
        start: at(8),
        until: at(13),
        ..slot
    };
    assert!(db.claim(slot, at(7)).unwrap().is_none());
    assert!(db.claim(again, at(3)).unwrap().is_none());
    assert!(!db.claim_reminder(pool, Remind::Start, day, at(7)).unwrap());

    let choice = Reminding {
        quiet: Some((1320, 420)),
        details: true,
    };
    db.set_reminding(choice).unwrap();
    assert_eq!(db.reminding().unwrap(), choice);
    db.reset().unwrap();
    assert_eq!(db.reminding().unwrap(), Reminding::default());
    assert!(outcomes(&db, &ALL).is_empty());
    assert!(!db.reminded(pool, Remind::Start, day).unwrap());
}

/// What decides about a request reads neither table: with both gone it works
/// as before.
#[test]
fn a_claim_needs_neither_reasons_nor_reminders() {
    let dir = tempdir().unwrap();
    let (mut db, slot) = setup(dir.path());
    db.0.execute_batch("DROP TABLE blocks; DROP TABLE reminders")
        .unwrap();
    assert!(!db.taken(slot, None).unwrap());
    let id = accepted(&mut db, slot);
    assert!(db.taken(slot, None).unwrap());
    assert!(db.claim(slot, at(7)).unwrap().is_none());
    assert_eq!(db.history(id).unwrap().len(), 3);
}
