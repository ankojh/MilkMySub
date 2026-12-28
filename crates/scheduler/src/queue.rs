//! Decides which queued task may run right now, and what stops the others.
//!
//! Pure, like [`decide`](crate::decide). The dry run, the check before a run and
//! the check during a run are the same. It reads the limits with the same rules as a scheduled
//! start. Only the usage period is different: a start needs that none runs,
//! and a task needs one that does. What is missing or unknown always blocks.
use crate::decide::{
    BY_HAND, CHECK_BY_HAND, Explanation, Found, Look, NOTHING, Pause, Reason as Cause, Reserve,
    general, limits, unread,
};
use mms_domain::{
    Field, JobPermission, Meter, Missing, Period, Permission, PoolId, ProviderId, Snapshot,
    StartEvidence, UtcInstant, Window, adapter::AdapterError, same_period,
};
use std::time::Duration;

/// How long before the reset a task has to be over. A starting default.
pub const MARGIN: Duration = Duration::from_secs(5 * 60);

/// When the user lets the queue use an allowance.
#[derive(Clone, Copy, Debug)]
pub struct Thresholds {
    /// The reset must be nearer than this. Exactly this blocks.
    pub reset: Duration,
    /// More than this has to be left of the short limit. Exactly this blocks.
    pub short: Reserve,
    /// The user must be away for this long. Exactly this is enough.
    pub idle: Duration,
    /// More than this has to be left of each longer limit. Exactly this blocks.
    pub long: Reserve,
}

/// What counts for every task.
#[derive(Clone, Copy, Debug)]
pub struct Conditions {
    pub now: UtcInstant,
    /// The queue's own switch. Scheduled starts have another one.
    pub on: bool,
    pub pause: Pause,
    /// How long the user is away. `None` when the system gives no safe signal.
    pub idle: Option<Duration>,
    pub thresholds: Thresholds,
}

#[derive(Clone, Copy, Debug)]
pub struct Task<'a> {
    pub provider: ProviderId,
    pub pool: PoolId,
    /// Whether the user approved exactly what would be sent now.
    pub approved: bool,
    pub paused: bool,
    /// Whether it ran already, or may have.
    pub over: bool,
    pub time_limit: Duration,
    pub permission: Permission,
    /// Apart from `permission`. A task needs both.
    pub job_permission: JobPermission,
    pub evidence: StartEvidence,
    /// Whether the CLI enforces a limit on what one task can use.
    pub bounded: bool,
    /// `None` when the CLI is not connected.
    pub reading: Option<Result<&'a Snapshot, AdapterError>>,
    pub max_age: Duration,
    /// Whether another CLI reports that this allowance is used up.
    pub used_elsewhere: bool,
    /// What the schedule of this allowance keeps of every limit.
    pub reserve: Reserve,
    /// The next scheduled start for this allowance, or one that is running.
    pub next_start: Option<UtcInstant>,
    /// The reset of the last period in which a task used this allowance.
    pub last_run: Option<UtcInstant>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Reason {
    AlreadyRun,
    JobNotCleared,
    StartFirst,
    PeriodUsed,
    QueueOff,
    NotApproved,
    TaskPaused,
    NotConnected,
    IdleUnknown,
    NotIdle,
    CostUnknown,
    NoActivePeriod,
    PeriodRule,
    ResetUnknown,
    ResetTooFar,
    ResetTooNear,
    ShortLow,
    LongLow,
    /// The same reason as for a scheduled start.
    Start(Cause),
}

impl Reason {
    pub fn explain(self) -> Explanation {
        use Reason::*;
        const BY_USER: &str = "Do this task yourself in the CLI of the provider.";
        let (reason, instead) = match self {
            AlreadyRun => (
                "This task has ended. The app never runs a task again.",
                "Add the task again if you still need it.",
            ),
            JobNotCleared => (
                "This app is not cleared to run tasks with this provider.",
                BY_USER,
            ),
            StartFirst => (
                "A scheduled request comes first.",
                "Wait until after the scheduled request.",
            ),
            PeriodUsed => (
                "A task has already used this usage period. Each period has at most one.",
                "Wait for the next period, or do this task yourself in the CLI of the provider.",
            ),
            QueueOff => ("The task queue is off.", "Switch it on in Settings."),
            NotApproved => (
                "You have not approved this task as it is now.",
                "Read the preview of the data, then approve the task.",
            ),
            TaskPaused => ("This task is paused.", "Resume the task."),
            NotConnected => ("The CLI is not connected.", "Connect it in Settings."),
            IdleUnknown => (
                "The app cannot tell whether you are away from the computer.",
                BY_USER,
            ),
            NotIdle => ("You used the computer a short time ago.", NOTHING),
            CostUnknown => (
                "The CLI has no confirmed limit for how much one task can use.",
                BY_USER,
            ),
            NoActivePeriod => (
                "No usage period is running. The queue never starts one.",
                NOTHING,
            ),
            PeriodRule => (
                "It is not confirmed how the usage period of this subscription works.",
                BY_USER,
            ),
            ResetUnknown => ("The provider does not report the next reset.", BY_USER),
            ResetTooFar => (
                "The reset of the short limit is not near enough.",
                "Wait, or change the limits of the queue in Settings.",
            ),
            ResetTooNear => (
                "There is not enough time before the reset.",
                "Set a shorter time limit for the task, or wait for the next period.",
            ),
            ShortLow => (
                "Too little is left of the short limit.",
                "Wait, or change the limits of the queue in Settings.",
            ),
            LongLow => (
                "Too little is left of the weekly limit or another long limit.",
                "Wait until it resets, or change the limits of the queue in Settings.",
            ),
            Start(cause) => {
                let Explanation { reason, instead } = cause.explain();
                // Those are about the first message of a workday.
                let instead = match instead {
                    BY_HAND | CHECK_BY_HAND => BY_USER,
                    _ if cause == Cause::NoShortWindow => BY_USER,
                    other => other,
                };
                (reason, instead)
            }
        };
        Explanation { reason, instead }
    }

    /// Whether a new reading can take this away, so that it is worth one. False
    /// for what only the user, the clock or another version can change.
    pub fn from_reading(self) -> bool {
        use Reason::*;
        match self {
            NoActivePeriod | PeriodRule | ResetUnknown | ResetTooFar | ResetTooNear | ShortLow
            | LongLow | PeriodUsed => true,
            Start(cause) => !matches!(
                cause,
                Cause::NotCleared
                    | Cause::Paused
                    | Cause::IncompleteEvidence
                    | Cause::UntestedVersion
            ),
            AlreadyRun | JobNotCleared | StartFirst | QueueOff | NotApproved | TaskPaused
            | NotConnected | IdleUnknown | NotIdle | CostUnknown => false,
        }
    }
}

/// The first task in the order of the queue that nothing blocks, and all that
/// blocks each one.
#[derive(Clone, Debug, PartialEq)]
pub struct DryRun {
    pub first: Option<usize>,
    pub blocked: Vec<Vec<Reason>>,
}

pub fn dry_run(conditions: &Conditions, tasks: &[Task<'_>]) -> DryRun {
    let blocked: Vec<_> = tasks.iter().map(|task| judge(conditions, task)).collect();
    DryRun {
        first: blocked.iter().position(Vec::is_empty),
        blocked,
    }
}

/// Everything that stops one task, each reason once.
pub fn judge(conditions: &Conditions, task: &Task<'_>) -> Vec<Reason> {
    if task.over {
        // Nothing else matters any more.
        return vec![Reason::AlreadyRun];
    }
    let mut found = vec![];
    let mut add = |yes: bool, reason: Reason| {
        if yes && !found.contains(&reason) {
            found.push(reason);
        }
    };
    let allowed = task.permission.allows(task.provider);
    add(!allowed, Reason::Start(Cause::NotCleared));
    // One reason about the permission is enough for the user.
    let job_allowed = task.job_permission.allows(task.provider);
    add(allowed && !job_allowed, Reason::JobNotCleared);
    add(!conditions.on, Reason::QueueOff);
    add(!task.approved, Reason::NotApproved);
    add(task.paused, Reason::TaskPaused);
    add(conditions.pause.is_on(), Reason::Start(Cause::Paused));
    match conditions.idle {
        None => add(true, Reason::IdleUnknown),
        Some(idle) => add(idle < conditions.thresholds.idle, Reason::NotIdle),
    }
    let end = conditions.now.after(task.time_limit + MARGIN).value();
    let start = task.next_start.is_some_and(|start| start.value() <= end);
    add(start, Reason::StartFirst);
    add(!task.bounded, Reason::CostUnknown);
    match task.evidence {
        StartEvidence::Verified => {}
        StartEvidence::Scheduled | StartEvidence::Incomplete => {
            add(true, Reason::Start(Cause::IncompleteEvidence))
        }
        StartEvidence::UntestedVersion => add(true, Reason::Start(Cause::UntestedVersion)),
    }
    add(task.used_elsewhere, Reason::Start(Cause::LimitReached));
    match task.reading {
        None => add(true, Reason::NotConnected),
        Some(Err(error)) => add(true, Reason::Start(unread(error))),
        Some(Ok(snapshot)) => {
            for reason in read(conditions, task, snapshot) {
                add(true, reason);
            }
        }
    }
    found
}

fn read(conditions: &Conditions, task: &Task<'_>, snapshot: &Snapshot) -> Vec<Reason> {
    let now = conditions.now.value();
    let look = Look {
        now: conditions.now,
        provider: task.provider,
        pool: task.pool,
        max_age: task.max_age,
        reserve: task.reserve,
    };
    let mut causes = Found::default();
    causes.read(&look, snapshot);
    let mut found: Vec<_> = causes
        .0
        .into_iter()
        .filter_map(|cause| match cause {
            // What a scheduled start may not have is needed here.
            Cause::WindowActive => None,
            Cause::NotFirstUse | Cause::RuleUnknown => Some(Reason::PeriodRule),
            other => Some(Reason::Start(other)),
        })
        .collect();

    // Another account's limits say nothing about this task.
    let Field::Known(pools) = &snapshot.pools else {
        return found;
    };
    if snapshot.installation.provider != task.provider
        || snapshot.account != Field::Known(task.pool.account)
    {
        return found;
    }
    let applies =
        |(_, meter): &(bool, &Meter)| meter.reading != Field::Missing(Missing::NotApplicable);
    let mut resets = vec![];
    let mut running = false;
    for (own, meter) in limits(pools, task.pool.allowance).filter(applies) {
        let short = meter.period == Field::Known(Period::Short);
        let keep = if short {
            conditions.thresholds.short
        } else {
            conditions.thresholds.long
        };
        if low(meter, keep) {
            found.push(if short {
                Reason::ShortLow
            } else {
                Reason::LongLow
            });
        }
        if let Field::Known(at) = meter.reset_at
            && at.value() <= now
        {
            // It says nothing about what is left after that reset.
            found.push(Reason::Start(Cause::StaleReading));
        }
        if own && short {
            let state = meter.window();
            running |= general(meter) && matches!(state, Window::Active | Window::Exhausted);
            if state == Window::Inactive {
                found.push(Reason::NoActivePeriod);
            }
            resets.push(match meter.reset_at {
                Field::Known(at) => Some(at),
                Field::Missing(_) => None,
            });
        }
    }
    if !running {
        // Without a word about a period, `causes` has the reason already.
        return found;
    }
    let resets: Option<Vec<_>> = resets.into_iter().collect();
    let Some(reset) = resets.and_then(first) else {
        found.push(Reason::ResetUnknown);
        return found;
    };
    if task.last_run.is_some_and(|last| same_period(last, reset)) {
        found.push(Reason::PeriodUsed);
    }
    let left = Duration::try_from(reset.value() - now).unwrap_or_default();
    if left >= conditions.thresholds.reset {
        found.push(Reason::ResetTooFar);
    }
    if left < task.time_limit + MARGIN {
        found.push(Reason::ResetTooNear);
    }
    found
}

fn first(resets: Vec<UtcInstant>) -> Option<UtcInstant> {
    resets.into_iter().min_by_key(|at| at.value())
}

/// The reset of the period that a task would use, for a reading that
/// [`judge`] has accepted. `None` when any limit does not name one.
pub fn reset_of(snapshot: &Snapshot, pool: PoolId) -> Option<UtcInstant> {
    let Field::Known(pools) = &snapshot.pools else {
        return None;
    };
    let resets = limits(pools, pool.allowance)
        .filter(|(own, meter)| {
            let applies = meter.reading != Field::Missing(Missing::NotApplicable);
            *own && applies && meter.period == Field::Known(Period::Short)
        })
        .map(|(_, meter)| match meter.reset_at {
            Field::Known(at) => Some(at),
            Field::Missing(_) => None,
        });
    first(resets.collect::<Option<_>>()?)
}

/// The rule of a schedule's reserve: exactly at it is too little. A limit that
/// is used up or unknown has its own reason.
fn low(meter: &Meter, keep: Reserve) -> bool {
    let mut found = Found::default();
    found.usage(meter, keep);
    found.0.contains(&Cause::ReserveReached)
}
