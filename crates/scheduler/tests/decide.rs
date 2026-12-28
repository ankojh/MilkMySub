use mms_domain::{adapter::*, testing::FakeProvider, *};
use mms_scheduler::decide::{Reason::*, *};
use serde_json::{Value, from_value, json, to_value};
use std::{sync::atomic::Ordering, time::Duration};

const ALL: [ProviderId; 3] = [
    ProviderId::Codex,
    ProviderId::ClaudeCode,
    ProviderId::OpenCode,
];
const NOW: &str = "2026-01-01T00:00:30Z";

fn instant(text: &str) -> UtcInstant {
    text.to_owned().try_into().unwrap()
}

/// Everything a start needs: no short window, limits far away, a plan only.
fn ready() -> Value {
    let mut all: Value =
        serde_json::from_str(include_str!("../../../fixtures/snapshots-v1.json")).unwrap();
    let mut snapshot = all["multi_pool"].take();
    let mut set = |path: &str, value| *snapshot.pointer_mut(path).unwrap() = value;
    set(
        &format!("{SHORT}/reading/known"),
        json!({"usage": {"percentage": {"used": 0.0, "native": {"missing": "not_reported"}}},
            "window": "inactive"}),
    );
    set(&format!("{SHORT}/scope"), json!({"known": "account"}));
    set(
        &format!("{SHORT}/reset_at"),
        json!({"missing": "not_reported"}),
    );
    set(
        &format!("{WEEKLY}/reading/known"),
        json!({"usage": {"percentage": {"used": 10.0, "native": {"missing": "not_reported"}}},
            "window": "active"}),
    );
    snapshot
}

const POOL: &str = "/pools/known/0";
const SHORT: &str = "/pools/known/0/meters/known/0";
const WEEKLY: &str = "/pools/known/0/meters/known/1";
const OTHER: &str = "/pools/known/1/meters/known/0";

/// One case: what the app knows, starting from a start that may go out.
struct Case {
    reading: Result<Value, AdapterError>,
    now: UtcInstant,
    planned: Planned,
    evidence: StartEvidence,
    consent: Option<u32>,
    pause: Pause,
    taken: Option<bool>,
    max_age: Duration,
    reserve: Reserve,
}

fn case() -> Case {
    let snapshot: Snapshot = from_value(ready()).unwrap();
    Case {
        reading: Ok(ready()),
        now: instant(NOW),
        planned: Planned {
            provider: ProviderId::Codex,
            pool: snapshot.confirmed_pool(0).unwrap(),
            revision: 3,
            start: instant("2026-01-01T00:00:00Z"),
            deadline: instant("2026-01-01T00:30:00Z"),
        },
        evidence: StartEvidence::Verified,
        consent: Some(3),
        pause: Pause::combined(Some(false), Some(false)),
        taken: Some(false),
        max_age: MAX_AGE,
        reserve: Reserve::new(10).unwrap(),
    }
}

impl Case {
    fn provider(mut self, provider: ProviderId) -> Self {
        self.planned.provider = provider;
        if let Ok(reading) = &mut self.reading {
            reading["installation"]["provider"] = to_value(provider).unwrap();
        }
        self
    }

    fn decide(&self, permission: Permission) -> Decision {
        let reading: Result<Snapshot, _> = self
            .reading
            .clone()
            .map(|reading| from_value(reading).unwrap());
        decide(&Input {
            now: self.now,
            planned: self.planned,
            permission,
            evidence: self.evidence,
            consent: self.consent,
            pause: self.pause,
            taken: self.taken,
            reading: reading.as_ref().map_err(|error| *error),
            max_age: self.max_age,
            reserve: self.reserve,
        })
    }

    fn fake(&self) -> Decision {
        self.decide(Permission::fake(self.planned.provider))
    }
}

fn with(change: impl FnOnce(&mut Case)) -> Case {
    let mut case = case();
    change(&mut case);
    case
}

fn at(path: &str, value: Value) -> Case {
    with(|case| {
        let reading = case.reading.as_mut().unwrap();
        *reading
            .pointer_mut(path)
            .unwrap_or_else(|| panic!("{path}")) = value;
    })
}

fn used(path: &str, percent: f64) -> Case {
    at(
        &format!("{path}/reading/known/usage/percentage/used"),
        json!(percent),
    )
}

fn failed(error: AdapterError) -> Case {
    with(|case| case.reading = Err(error))
}

fn drop_meter(index: usize) -> Case {
    with(|case| {
        let meters = "/pools/known/0/meters/known";
        let reading = case.reading.as_mut().unwrap();
        let meters = reading.pointer_mut(meters).unwrap();
        meters.as_array_mut().unwrap().remove(index);
    })
}

fn unknown() -> Value {
    json!({"missing": "not_reported"})
}

fn other_account() -> Value {
    json!({"known": {"billing_account": "00000000-0000-4000-8000-000000000020",
        "workspace": "00000000-0000-4000-8000-000000000021"}})
}

fn seconds(n: u64) -> Duration {
    Duration::from_secs(n)
}

/// Every situation in which nothing may go out, with all its reasons.
fn blocked() -> Vec<(&'static str, Case, Vec<Reason>)> {
    let native = |used: f64, limit: Value| {
        json!({"native": {"units": {"unit": "requests", "used": used, "limit": limit},
            "percentage_missing": "not_reported"}})
    };
    let usage = format!("{WEEKLY}/reading/known/usage");
    let field = |path: &str, name: &str| format!("{path}/{name}");
    vec![
        (
            "signed out",
            with(|case| {
                let reading = case.reading.as_mut().unwrap();
                reading["auth"] = json!({"known": "signed_out"});
                reading["account"] = json!({"missing": "signed_out"});
                reading["pools"] = json!({"missing": "signed_out"});
            }),
            vec![SignedOut],
        ),
        (
            "login expired",
            failed(AdapterError::ExpiredLogin),
            vec![SignedOut],
        ),
        (
            "API key",
            at("/auth", json!({"known": "api_key"})),
            vec![NotASubscription],
        ),
        (
            "sign-in unknown",
            at("/auth", unknown()),
            vec![SignInUnknown],
        ),
        (
            "account changed",
            at("/account", other_account()),
            vec![AccountChanged],
        ),
        (
            "account changed while reading",
            failed(AdapterError::AccountChanged),
            vec![AccountChanged],
        ),
        (
            "account unknown",
            at("/account", unknown()),
            vec![AccountUnknown],
        ),
        (
            "another provider's reading",
            at("/installation/provider", json!("claude_code")),
            vec![AccountChanged],
        ),
        (
            "account not confirmed",
            at(&field(POOL, "identity"), json!("unresolved")),
            vec![AccountNotConfirmed],
        ),
        (
            "metered",
            at("/billing", json!({"known": "metered"})),
            vec![PaidUsage],
        ),
        (
            "mixed billing",
            at("/billing", json!({"known": "mixed"})),
            vec![PaidUsage],
        ),
        (
            "unknown overage",
            at("/billing", json!({"known": "unknown"})),
            vec![PaidUsageUnknown],
        ),
        (
            "overage not reported",
            at("/billing", unknown()),
            vec![PaidUsageUnknown],
        ),
        (
            "active session",
            at(&field(SHORT, "reading/known/window"), json!("active")),
            vec![WindowActive],
        ),
        (
            "window unknown",
            at(&field(SHORT, "reading/known/window"), json!("unknown")),
            vec![WindowUnknown],
        ),
        (
            "inactive with a reset ahead",
            at(
                &field(SHORT, "reset_at"),
                json!({"known": "2026-01-01T04:00:00Z"}),
            ),
            vec![WindowUnknown],
        ),
        (
            "short limit exhausted",
            at(&field(SHORT, "reading/known/window"), json!("exhausted")),
            vec![LimitReached],
        ),
        ("weekly exhausted", used(WEEKLY, 100.0), vec![LimitReached]),
        (
            "weekly exhausted by its state alone",
            at(&field(WEEKLY, "reading/known/window"), json!("exhausted")),
            vec![LimitReached],
        ),
        (
            "weekly over the reserve in units",
            at(&usage, native(95.0, json!({"known": 100.0}))),
            vec![ReserveReached],
        ),
        (
            "weekly units without a limit",
            at(&usage, native(5.0, unknown())),
            vec![LimitsUnknown],
        ),
        (
            "weekly number missing",
            at(&field(WEEKLY, "reading"), unknown()),
            vec![LimitsUnknown],
        ),
        ("weekly not mentioned", drop_meter(1), vec![LimitsUnknown]),
        (
            "period unknown",
            at(&field(WEEKLY, "period"), unknown()),
            vec![LimitsUnknown],
        ),
        (
            "shared limit in another pool",
            used(OTHER, 100.0),
            vec![LimitReached],
        ),
        (
            "limits of another pool unknown",
            at("/pools/known/1/meters", unknown()),
            vec![LimitsUnknown],
        ),
        ("no limits", at("/pools", unknown()), vec![LimitsUnknown]),
        (
            "pool gone",
            at(
                &field(POOL, "allowance"),
                json!("00000000-0000-4000-8000-000000000099"),
            ),
            vec![LimitsUnknown],
        ),
        ("no short window", drop_meter(0), vec![NoShortWindow]),
        (
            "fixed window",
            at(&field(SHORT, "rule"), json!({"known": "fixed"})),
            vec![NotFirstUse],
        ),
        (
            "rolling window",
            at(&field(SHORT, "rule"), json!({"known": "rolling"})),
            vec![NotFirstUse],
        ),
        (
            "rule unknown",
            at(&field(SHORT, "rule"), unknown()),
            vec![RuleUnknown],
        ),
        (
            "stale",
            with(|case| case.now = instant("2026-01-01T00:01:01Z")),
            vec![StaleReading],
        ),
        (
            "one stale limit",
            at(&field(WEEKLY, "freshness"), json!({"stale": "offline"})),
            vec![StaleReading],
        ),
        (
            "age unknown",
            at(&field(WEEKLY, "observed_at"), unknown()),
            vec![StaleReading],
        ),
        (
            "read in the future",
            at("/observed_at", json!({"known": "2026-01-01T00:00:31Z"})),
            vec![StaleReading],
        ),
        ("offline", failed(AdapterError::Offline), vec![NoReading]),
        ("timeout", failed(AdapterError::Timeout), vec![NoReading]),
        (
            "cancelled",
            failed(AdapterError::Cancelled),
            vec![NoReading],
        ),
        (
            "throttled",
            failed(AdapterError::Throttled { retry_after: None }),
            vec![NoReading],
        ),
        (
            "not supported",
            failed(AdapterError::Unsupported),
            vec![LimitsUnknown],
        ),
        (
            "incompatible CLI",
            failed(AdapterError::IncompatibleCli),
            vec![LimitsUnknown],
        ),
        (
            "field unavailable",
            failed(AdapterError::UnavailableField),
            vec![LimitsUnknown],
        ),
        (
            "permission denied",
            failed(AdapterError::PermissionDenied),
            vec![LimitsUnknown],
        ),
        (
            "duplicate",
            with(|case| case.taken = Some(true)),
            vec![AlreadyTried],
        ),
        (
            "history unavailable",
            with(|case| case.taken = None),
            vec![HistoryUnavailable],
        ),
        (
            "paused",
            with(|case| case.pause = Pause::combined(Some(true), Some(false))),
            vec![Paused],
        ),
        (
            "no schedule",
            with(|case| case.consent = None),
            vec![ScheduleOff],
        ),
        (
            "schedule changed",
            with(|case| case.consent = Some(4)),
            vec![ScheduleChanged],
        ),
        (
            "too late",
            with(|case| case.planned.deadline = case.now),
            vec![DeadlineMissed],
        ),
        (
            "too early",
            with(|case| case.planned.start = instant("2026-01-01T00:10:00Z")),
            vec![TooEarly],
        ),
        (
            "technical evidence incomplete",
            with(|case| case.evidence = StartEvidence::Incomplete),
            vec![IncompleteEvidence],
        ),
        (
            "untested version",
            with(|case| case.evidence = StartEvidence::UntestedVersion),
            vec![UntestedVersion],
        ),
        (
            "several at once",
            with(|case| {
                case.taken = Some(true);
                case.evidence = StartEvidence::Incomplete;
                case.reading.as_mut().unwrap()["billing"] = unknown();
            }),
            vec![AlreadyTried, IncompleteEvidence, PaidUsageUnknown],
        ),
    ]
}

fn reasons(decision: &Decision) -> Option<&Blocked> {
    match decision {
        Decision::Allow(_) => None,
        Decision::Skip(blocked) | Decision::Recheck { blocked, .. } => Some(blocked),
    }
}

/// A caller as the later executor will be: it asks the provider only on Allow.
fn run(decision: &Decision, provider: &FakeProvider, planned: Planned) {
    if let Decision::Allow(allowed) = decision {
        let request = Request {
            installation: provider.snapshot.installation.id,
            pool: planned.pool,
            message: "hello",
            until: allowed.until(),
            timeout_ms: 1000.try_into().unwrap(),
            max_output_bytes: 1000.try_into().unwrap(),
            cancelled: &|| false,
        };
        provider.execute(request).unwrap();
    }
}

fn provider() -> FakeProvider {
    let mut provider = FakeProvider::new(from_value(ready()).unwrap());
    provider.capabilities.execute = true;
    provider.receipt = Ok(Receipt::Accepted { reset_at: None });
    provider
}

#[test]
fn an_eligible_start_is_allowed_and_makes_one_request() {
    for id in ALL {
        let case = case().provider(id);
        let decision = case.fake();
        let Decision::Allow(allowed) = &decision else {
            panic!("{id:?}: {decision:?}")
        };
        // Until the reading is a minute old, well before the deadline.
        assert_eq!(allowed.until(), instant("2026-01-01T00:01:00Z"));
        let provider = provider();
        run(&decision, &provider, case.planned);
        assert_eq!(provider.requests.load(Ordering::Relaxed), 1);
    }
    let soon = with(|case| case.planned.deadline = instant("2026-01-01T00:00:40Z"));
    let Decision::Allow(allowed) = soon.fake() else {
        panic!()
    };
    assert_eq!(allowed.until(), soon.planned.deadline);
}

#[test]
fn everything_else_is_blocked_with_its_reason_and_makes_no_request() {
    let provider = provider();
    for (name, case, expected) in blocked() {
        let decision = case.fake();
        let found = reasons(&decision).unwrap_or_else(|| panic!("{name} was allowed"));
        assert_eq!(found.reasons, expected, "{name}");
        assert_eq!(found.permission, None, "{name}");
        run(&decision, &provider, case.planned);
    }
    assert_eq!(provider.requests.load(Ordering::Relaxed), 0);
}

/// Apart from the test that no provider is cleared: whatever the input is, the
/// permission that ships never allows anything.
#[test]
fn the_shipped_permission_never_allows_and_hides_no_other_reason() {
    let provider = provider();
    for id in ALL {
        let eligible = ("eligible", case(), vec![]);
        for (name, case, expected) in blocked().into_iter().chain([eligible]) {
            // This case is about a reading from another provider.
            let foreign = name == "another provider's reading";
            let case = if foreign { case } else { case.provider(id) };
            let decision = case.decide(Permission::of(id));
            let Decision::Skip(found) = &decision else {
                panic!("{id:?}, {name}: {decision:?}")
            };
            assert_eq!(found.permission, Some(NotCleared), "{id:?}, {name}");
            assert_eq!(found.reasons, expected, "{id:?}, {name}");
            run(&decision, &provider, case.planned);
        }
    }
    assert_eq!(provider.requests.load(Ordering::Relaxed), 0);
}

#[test]
fn a_permission_counts_for_its_own_provider_only() {
    for id in ALL {
        for other in ALL {
            let decision = case().provider(id).decide(Permission::fake(other));
            assert_eq!(matches!(decision, Decision::Allow(_)), id == other);
        }
    }
}

#[test]
fn exactly_at_the_reserve_blocks() {
    let allowed = |case: Case| matches!(case.fake(), Decision::Allow(_));
    for path in [SHORT, WEEKLY, OTHER] {
        assert!(allowed(used(path, 89.9)), "{path}");
        for percent in [90.0, 90.1] {
            let decision = used(path, percent).fake();
            assert_eq!(reasons(&decision).unwrap().reasons, [ReserveReached]);
        }
    }
    let reserve = |percent, share| {
        let mut case = used(WEEKLY, percent);
        case.reserve = Reserve::new(share).unwrap();
        case
    };
    assert!(allowed(reserve(99.9, 0)));
    assert!(!allowed(reserve(100.0, 0)));
    assert!(!allowed(reserve(0.0, 100)));
    assert_eq!(Reserve::new(101), None);
}

#[test]
fn only_a_confirmed_absence_drops_the_check_of_a_limit() {
    let absent = || json!({"missing": "not_applicable"});
    let weekly = at(&format!("{WEEKLY}/reading"), absent());
    assert!(matches!(weekly.fake(), Decision::Allow(_)));
    // OpenCode also has a monthly limit. In the fixture it is in the other pool.
    let monthly = |value| at(OTHER, value).provider(ProviderId::OpenCode);
    let mut meter = ready().pointer(OTHER).unwrap().clone();
    meter["reading"] = absent();
    assert!(matches!(monthly(meter.clone()).fake(), Decision::Allow(_)));
    meter["period"] = json!({"known": "weekly"});
    assert_eq!(
        reasons(&monthly(meter).fake()).unwrap().reasons,
        [LimitsUnknown]
    );
}

#[test]
fn an_allow_no_longer_holds_at_the_moment_it_names() {
    let limited_by_reading = case();
    let limited_by_deadline = with(|case| case.planned.deadline = instant("2026-01-01T00:00:40Z"));
    for mut case in [limited_by_reading, limited_by_deadline] {
        let Decision::Allow(allowed) = case.fake() else {
            panic!()
        };
        case.now = allowed.until();
        assert!(!matches!(case.fake(), Decision::Allow(_)));
    }
}

/// As the Codex adapter reports it: one pool with the main limits for the
/// account and those of one extra model group.
fn codex() -> Case {
    with(|case| {
        let reading = case.reading.as_mut().unwrap();
        let pools = reading.pointer_mut("/pools/known").unwrap();
        pools.as_array_mut().unwrap().truncate(1);
        let meters = pools.pointer_mut("/0/meters/known").unwrap();
        let mut extra = meters.as_array().unwrap().clone();
        for (n, meter) in extra.iter_mut().enumerate() {
            meter["id"] = json!(format!("00000000-0000-4000-8000-00000000003{n}"));
            meter["scope"] = json!({"known": {"model_group": "Model X"}});
        }
        meters.as_array_mut().unwrap().extend(extra);
    })
}

#[test]
fn a_model_groups_limit_never_stands_in_for_a_missing_main_one() {
    assert!(matches!(codex().fake(), Decision::Allow(_)));
    let meters = "/pools/known/0/meters/known";
    // The main limits come first, short and weekly, then those of the group.
    for main in [0, 1] {
        for scope in [
            json!({"known": {"model_group": "Model X"}}),
            json!({"missing": "not_reported"}),
        ] {
            let mut case = codex();
            let reading = case.reading.as_mut().unwrap();
            let list = reading.pointer_mut(meters).unwrap();
            list[main + 2]["scope"] = scope.clone();
            list.as_array_mut().unwrap().remove(main);
            let decision = case.fake();
            let found = reasons(&decision).expect("allowed");
            assert_eq!(found.reasons, [LimitsUnknown], "{main}, {scope}");
        }
    }
    // The group's own limits still block: the request may use its models.
    let mut case = codex();
    let path = format!("{meters}/3/reading/known/usage/percentage/used");
    *case.reading.as_mut().unwrap().pointer_mut(&path).unwrap() = json!(90.0);
    assert_eq!(reasons(&case.fake()).unwrap().reasons, [ReserveReached]);
}

#[test]
fn another_model_groups_limit_does_not_count_here() {
    let mut meter = ready().pointer(OTHER).unwrap().clone();
    meter["reading"]["known"]["usage"]["percentage"]["used"] = json!(100.0);
    meter["scope"] = json!({"known": {"model_group": "beta"}});
    assert!(matches!(at(OTHER, meter).fake(), Decision::Allow(_)));
}

#[test]
fn a_request_by_the_user_between_preview_and_execution_cancels_the_start() {
    let provider = provider();
    let preview = case();
    assert!(matches!(preview.fake(), Decision::Allow(_)));
    // The user writes to the provider. The new reading shows a running window.
    let mut execution = at(&format!("{SHORT}/reading/known/window"), json!("active"));
    let path = format!("{SHORT}/reset_at");
    *execution
        .reading
        .as_mut()
        .unwrap()
        .pointer_mut(&path)
        .unwrap() = json!({"known": "2026-01-01T05:00:20Z"});
    let decision = execution.fake();
    let Decision::Skip(found) = &decision else {
        panic!("{decision:?}")
    };
    assert_eq!(found.reasons, [WindowActive]);
    run(&decision, &provider, execution.planned);
    assert_eq!(provider.requests.load(Ordering::Relaxed), 0);
}

#[test]
fn a_new_reading_helps_only_against_temporary_reasons_once_a_start_is_due() {
    for (name, mut case, expected) in blocked() {
        if ["too late", "too early"].contains(&name) {
            continue;
        }
        let kinds: Vec<_> = expected.iter().map(|reason| reason.kind()).collect();
        let due = case.fake();
        let temporary = kinds.iter().all(|kind| *kind == Kind::Temporary);
        assert_eq!(matches!(due, Decision::Recheck { .. }), temporary, "{name}");
        // Before the start there is still time to change more.
        case.planned.start = instant("2026-01-01T00:20:00Z");
        let open = |kind: &Kind| matches!(kind, Kind::Temporary | Kind::Changeable);
        match case.fake() {
            Decision::Recheck { at, until, blocked } => {
                assert!(kinds.iter().all(open), "{name}");
                assert_eq!((at, until), (case.planned.start, case.planned.deadline));
                assert_eq!(blocked.reasons[0], TooEarly);
            }
            Decision::Skip(_) => assert!(!kinds.iter().all(open), "{name}"),
            Decision::Allow(_) => panic!("{name}"),
        }
    }
}

#[test]
fn a_provider_that_asks_to_wait_is_left_alone_until_then() {
    let wait = |n| {
        failed(AdapterError::Throttled {
            retry_after: Some(seconds(n)),
        })
    };
    let Decision::Recheck { at, .. } = wait(120).fake() else {
        panic!()
    };
    assert_eq!(at, instant("2026-01-01T00:02:30Z"));
    assert!(matches!(wait(3600).fake(), Decision::Skip(_)));
}

#[test]
fn the_age_limit_is_exact_and_can_be_changed() {
    let now = |text: &str, age| {
        let case = with(|case| {
            case.now = instant(text);
            case.max_age = seconds(age);
        });
        matches!(case.fake(), Decision::Allow(_))
    };
    assert!(now("2026-01-01T00:00:59Z", 60));
    assert!(!now("2026-01-01T00:01:00Z", 60));
    assert!(now("2026-01-01T00:01:00Z", 61));
    assert!(!now(NOW, 10));
}

#[test]
fn only_two_clear_answers_mean_not_paused() {
    let answers = [Some(false), Some(true), None];
    for app in answers {
        for stored in answers {
            let case = with(|case| case.pause = Pause::combined(app, stored));
            let go = matches!(case.fake(), Decision::Allow(_));
            assert_eq!(go, app == Some(false) && stored == Some(false));
        }
    }
}

#[test]
fn every_reason_has_a_text_and_the_table_reaches_all_of_them() {
    let table = blocked();
    for reason in [
        NotCleared,
        TooEarly,
        NoReading,
        StaleReading,
        ScheduleOff,
        Paused,
        HistoryUnavailable,
        SignedOut,
        NotASubscription,
        AccountChanged,
        AccountNotConfirmed,
        PaidUsage,
        WindowActive,
        LimitReached,
        ReserveReached,
        UntestedVersion,
        IncompleteEvidence,
        SignInUnknown,
        AccountUnknown,
        PaidUsageUnknown,
        LimitsUnknown,
        WindowUnknown,
        NoShortWindow,
        NotFirstUse,
        RuleUnknown,
        ScheduleChanged,
        AlreadyTried,
        DeadlineMissed,
    ] {
        let text = reason.explain();
        assert!(text.reason.ends_with('.') && text.instead.ends_with('.'));
        let found = table.iter().any(|(_, _, all)| all.contains(&reason));
        assert!(found || reason == NotCleared, "{reason:?}");
    }
    // A lock is not presented as something that a new try could solve.
    assert_eq!(NotCleared.kind(), Kind::Limitation);
    assert!(NotCleared.explain().instead.contains("reminder"));
}

#[test]
fn use_by_hand_needs_the_same_evidence_but_may_go_on_in_a_running_period() {
    let look = |case: &Case| {
        let reading = case.reading.clone().unwrap();
        let look = Look {
            now: case.now,
            provider: case.planned.provider,
            pool: case.planned.pool,
            max_age: case.max_age,
            reserve: case.reserve,
        };
        capacity(&look, &from_value(reading).unwrap())
    };
    let ready = look(&case()).unwrap();
    assert_eq!(ready.until, instant("2026-01-01T00:01:00Z"));
    for (name, case, reasons) in blocked() {
        // The rest is about the period, the schedule, the ledger or the CLI.
        let of_the_start = |reason: &Reason| {
            reason.kind() == Kind::Over
                || [TooEarly, HistoryUnavailable, ScheduleOff, Paused].contains(reason)
                || [WindowActive, WindowUnknown, NotFirstUse, RuleUnknown].contains(reason)
                || [IncompleteEvidence, UntestedVersion].contains(reason)
        };
        if case.reading.is_err() {
            continue;
        }
        let left: Vec<_> = reasons.into_iter().filter(|r| !of_the_start(r)).collect();
        assert_eq!(look(&case).err().unwrap_or_default(), left, "{name}");
    }
    // The evidence ends with the first reset.
    let soon = json!({"known": "2026-01-01T00:00:40Z"});
    let soon = look(&at(&format!("{SHORT}/reset_at"), soon)).unwrap();
    assert_eq!(soon.until, instant("2026-01-01T00:00:40Z"));
    let past = json!({"known": "2026-01-01T00:00:30Z"});
    let past = look(&at(&format!("{WEEKLY}/reset_at"), past));
    assert_eq!(past, Err(vec![StaleReading]));
}

#[test]
fn scheduled_zero_usage_requires_no_pending_reset_and_known_limits() {
    let mut trial = case().provider(ProviderId::ClaudeCode);
    trial.evidence = StartEvidence::Scheduled;
    let permission = Permission::scheduled(ProviderId::ClaudeCode);
    let set = |trial: &mut Case, path: &str, value: Value| {
        *trial.reading.as_mut().unwrap().pointer_mut(path).unwrap() = value;
    };
    set(&mut trial, "/auth/known", json!("subscription"));
    set(&mut trial, "/billing/known", json!("unknown"));
    set(
        &mut trial,
        &format!("{SHORT}/reading/known/window"),
        json!("unknown"),
    );
    assert!(matches!(trial.decide(permission), Decision::Allow(_)));
    set(
        &mut trial,
        &format!("{SHORT}/reset_at"),
        json!({"known":"2026-01-01T01:00:00Z"}),
    );
    assert!(
        matches!(trial.decide(permission), Decision::Skip(b) if b.reasons.contains(&WindowActive))
    );
    set(
        &mut trial,
        &format!("{SHORT}/reset_at"),
        json!({"missing":"not_reported"}),
    );
    set(
        &mut trial,
        &format!("{WEEKLY}/reading"),
        json!({"missing":"not_reported"}),
    );
    assert!(
        matches!(trial.decide(permission), Decision::Skip(b) if b.reasons.contains(&LimitsUnknown))
    );
}
