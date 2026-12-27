//! The dry run of the queue, at the exact edges of each threshold.
use mms_domain::{adapter::AdapterError, *};
use mms_scheduler::{
    decide::{Pause, Reason as Cause, Reserve},
    queue::{Reason::*, *},
};
use serde_json::{Value, from_value, json};
use std::time::Duration;

const SHORT: &str = "/pools/known/0/meters/known/0";
const WEEKLY: &str = "/pools/known/0/meters/known/1";
const MONTHLY: &str = "/pools/known/1/meters/known/0";
const CODEX: ProviderId = ProviderId::Codex;

fn instant(text: &str) -> UtcInstant {
    text.to_owned().try_into().unwrap()
}
fn minutes(n: u64) -> Duration {
    Duration::from_secs(n * 60)
}

struct Case {
    now: UtcInstant,
    reading: Value,
    on: bool,
    paused: Option<bool>,
    idle: Option<Duration>,
    approved: bool,
    held: bool,
    bounded: bool,
    permission: Permission,
    job_permission: JobPermission,
    over: bool,
    next_start: Option<UtcInstant>,
    last_run: Option<UtcInstant>,
    evidence: StartEvidence,
    failed: Option<AdapterError>,
    connected: bool,
    elsewhere: bool,
    reserve: u8,
}

/// A task that may run: 30 minutes to the reset, half of the short limit left.
fn case() -> Case {
    let mut all: Value =
        serde_json::from_str(include_str!("../../../fixtures/snapshots-v1.json")).unwrap();
    let mut case = Case {
        now: instant("2026-01-01T00:00:30Z"),
        reading: all["multi_pool"].take(),
        on: true,
        paused: Some(false),
        idle: Some(minutes(20)),
        approved: true,
        held: false,
        bounded: true,
        permission: Permission::fake(CODEX),
        job_permission: JobPermission::fake(CODEX),
        over: false,
        next_start: None,
        last_run: None,
        evidence: StartEvidence::Verified,
        failed: None,
        connected: true,
        elsewhere: false,
        reserve: 0,
    };
    case.set(&format!("{SHORT}/scope"), json!({"known": "account"}));
    case.set(
        &format!("{SHORT}/reset_at"),
        json!({"known": "2026-01-01T00:30:30Z"}),
    );
    case.used(SHORT, 50.0, "active");
    case.used(WEEKLY, 10.0, "active");
    case
}

impl Case {
    fn set(&mut self, path: &str, value: Value) {
        *self.reading.pointer_mut(path).unwrap() = value;
    }
    fn used(&mut self, path: &str, used: f64, window: &str) {
        let usage = json!({"percentage": {"used": used, "native": {"missing": "not_reported"}}});
        self.set(
            &format!("{path}/reading/known"),
            json!({"usage": usage, "window": window}),
        );
    }
    fn judge(&self) -> Vec<Reason> {
        let snapshot: Snapshot = from_value(self.reading.clone()).unwrap();
        let original: Snapshot = from_value(case_pool()).unwrap();
        let thresholds = Thresholds {
            reset: minutes(45),
            short: Reserve::new(40).unwrap(),
            idle: minutes(20),
            long: Reserve::new(30).unwrap(),
        };
        let conditions = Conditions {
            now: self.now,
            on: self.on,
            pause: Pause::combined(self.paused, Some(false)),
            idle: self.idle,
            thresholds,
        };
        let task = Task {
            provider: CODEX,
            pool: original.confirmed_pool(0).unwrap(),
            approved: self.approved,
            paused: self.held,
            time_limit: minutes(10),
            permission: self.permission,
            job_permission: self.job_permission,
            over: self.over,
            next_start: self.next_start,
            last_run: self.last_run,
            evidence: self.evidence,
            bounded: self.bounded,
            reading: self
                .connected
                .then(|| self.failed.map_or(Ok(&snapshot), Err)),
            max_age: minutes(1),
            used_elsewhere: self.elsewhere,
            reserve: Reserve::new(self.reserve).unwrap(),
        };
        judge(&conditions, &task)
    }
}
fn case_pool() -> Value {
    let all: Value =
        serde_json::from_str(include_str!("../../../fixtures/snapshots-v1.json")).unwrap();
    all["multi_pool"].clone()
}
fn with(change: impl FnOnce(&mut Case)) -> Vec<Reason> {
    let mut case = case();
    change(&mut case);
    case.judge()
}
fn reset(at: &str) -> Vec<Reason> {
    with(|case| case.set(&format!("{SHORT}/reset_at"), json!({"known": at})))
}

#[test]
fn every_threshold_is_exact() {
    assert_eq!(case().judge(), []);
    // Less than 45 minutes to the reset.
    assert_eq!(reset("2026-01-01T00:45:30Z"), [ResetTooFar]);
    assert_eq!(reset("2026-01-01T00:45:29.999999999Z"), []);
    // The time limit and the margin of five minutes still fit.
    assert_eq!(reset("2026-01-01T00:15:30Z"), []);
    assert_eq!(reset("2026-01-01T00:15:29.999999999Z"), [ResetTooNear]);
    // More than 40 percent of the short limit.
    let short = |used| with(|case| case.used(SHORT, used, "active"));
    assert_eq!(short(60.0), [ShortLow]);
    assert_eq!(short(59.99), []);
    // More than 30 percent of the weekly limit, and of any longer one.
    for path in [WEEKLY, MONTHLY] {
        let long = |used| with(|case| case.used(path, used, "active"));
        assert_eq!(long(70.0), [LongLow], "{path}");
        assert_eq!(long(69.99), [], "{path}");
    }
    // At least 20 minutes without the user.
    let idle = |idle| with(|case| case.idle = idle);
    assert_eq!(idle(Some(minutes(20) - Duration::from_nanos(1))), [NotIdle]);
    assert_eq!(idle(None), [IdleUnknown]);
    // A scheduled start after the task, and a task in the last period.
    let start = |at| with(|case| case.next_start = Some(instant(at)));
    assert_eq!(start("2026-01-01T00:15:31Z"), []);
    let last = |at| with(|case| case.last_run = Some(instant(at)));
    assert_eq!(last("2025-12-31T19:30:30Z"), []);
    // The reserve of a schedule can be stricter than the queue.
    let kept = with(|case| case.reserve = 50);
    assert_eq!(kept, [Start(Cause::ReserveReached)]);
}

#[test]
fn what_is_missing_or_not_allowed_blocks() {
    let missing = |path: String| with(|case| case.set(&path, json!({"missing": "not_reported"})));
    let window = |state: &str| with(|case| case.used(SHORT, 50.0, state));
    let limits = [Start(Cause::LimitsUnknown)];
    assert_eq!(missing(format!("{WEEKLY}/reading")), limits, "weekly");
    let no_weekly = with(|case| {
        let meters = case.reading.pointer_mut("/pools/known/0/meters/known");
        meters.unwrap().as_array_mut().unwrap().truncate(1);
    });
    assert_eq!(no_weekly, limits, "weekly is not mentioned");
    assert_eq!(missing(format!("{SHORT}/reset_at")), [ResetUnknown]);
    assert_eq!(missing(format!("{SHORT}/rule")), [PeriodRule]);
    // The queue never opens a period.
    let idle_period = with(|case| {
        case.used(SHORT, 0.0, "inactive");
        case.set(
            &format!("{SHORT}/reset_at"),
            json!({"missing": "not_reported"}),
        );
    });
    assert_eq!(idle_period, [NoActivePeriod]);
    assert_eq!(window("unknown"), [Start(Cause::WindowUnknown)]);
    assert_eq!(
        reset("2026-01-01T00:00:30Z"),
        [Start(Cause::StaleReading), ResetTooNear]
    );
    let cases: Vec<(Vec<Reason>, Reason)> = vec![
        (with(|c| c.on = false), QueueOff),
        (with(|c| c.approved = false), NotApproved),
        (with(|c| c.held = true), TaskPaused),
        (with(|c| c.paused = Some(true)), Start(Cause::Paused)),
        (with(|c| c.paused = None), Start(Cause::Paused)),
        (with(|c| c.bounded = false), CostUnknown),
        (with(|c| c.connected = false), NotConnected),
        (with(|c| c.elsewhere = true), Start(Cause::LimitReached)),
        (
            with(|c| c.permission = Permission::of(CODEX)),
            Start(Cause::NotCleared),
        ),
        // A cleared start does not clear a task.
        (
            with(|c| c.job_permission = JobPermission::of(CODEX)),
            JobNotCleared,
        ),
        (with(|c| c.over = true), AlreadyRun),
        // Its reset is at 00:30:30. The first is the same period, with drift.
        (
            with(|c| c.last_run = Some(instant("2026-01-01T00:20:00Z"))),
            PeriodUsed,
        ),
        // Ten minutes and the margin after now.
        (
            with(|c| c.next_start = Some(instant("2026-01-01T00:15:30Z"))),
            StartFirst,
        ),
        (
            with(|c| c.evidence = StartEvidence::UntestedVersion),
            Start(Cause::UntestedVersion),
        ),
        (
            with(|c| c.failed = Some(AdapterError::ExpiredLogin)),
            Start(Cause::SignedOut),
        ),
        (
            with(|c| c.set("/billing", json!({"known": "mixed"}))),
            Start(Cause::PaidUsage),
        ),
        (
            with(|c| c.now = instant("2026-01-01T00:01:00Z")),
            Start(Cause::StaleReading),
        ),
        (
            with(|c| {
                let other = json!("00000000-0000-4000-8000-000000000099");
                c.set("/account/known/billing_account", other);
            }),
            Start(Cause::AccountChanged),
        ),
    ];
    for (found, reason) in cases {
        assert_eq!(found, [reason]);
        assert!(!reason.explain().reason.is_empty());
        // Nothing here is about the first message of a workday.
        assert!(!reason.explain().instead.contains("message"));
    }
}
