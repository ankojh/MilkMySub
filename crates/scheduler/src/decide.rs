//! Decides whether one planned start may be sent right now.
//!
//! Pure, like the planner: the time, the permission, the reading and the
//! history all come from the caller. Preview and execution call the same
//! [`decide`], and execution calls it again with a reading made just before.
//! What is missing or unknown always blocks.
use mms_domain::{
    AllowanceId, Auth, Billing, Field, Freshness, Identity, Meter, Missing, Native, Period,
    Permission, Pool, PoolId, ProviderId, Rule, Scope, Snapshot, StartEvidence, Usage, UtcInstant,
    Window, adapter::AdapterError,
};
use serde::{Deserialize, Serialize};
use std::time::Duration;

/// A reading of this age is too old. A starting default.
pub const MAX_AGE: Duration = Duration::from_secs(60);
const DAY: u32 = 24 * 60 * 60;

/// The start that the user agreed to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Planned {
    pub provider: ProviderId,
    pub pool: PoolId,
    /// Of the schedule that it was planned from.
    pub revision: u32,
    pub start: UtcInstant,
    /// From here on it is too late.
    pub deadline: UtcInstant,
}

/// The share of each limit, in whole percent, that a start must leave alone.
/// It protects an allowance. It cannot guarantee a maximum cost: a provider
/// may round, report late, or bill what comes after the limit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reserve(u8);

impl Reserve {
    pub fn new(percent: u8) -> Option<Self> {
        (percent <= 100).then_some(Self(percent))
    }
}

/// Whether the user paused scheduling. A pause that could not be saved is known
/// only to the running app, so its answer counts as well as the stored one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pause(bool);

impl Pause {
    /// `None` where the state could not be read, which counts as paused.
    pub fn combined(app: Option<bool>, stored: Option<bool>) -> Self {
        Self(app != Some(false) || stored != Some(false))
    }

    pub(crate) fn is_on(self) -> bool {
        self.0
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Input<'a> {
    pub now: UtcInstant,
    pub planned: Planned,
    pub permission: Permission,
    /// For the CLI version that made the reading.
    pub evidence: StartEvidence,
    /// The revision of the pool's current schedule, if it also has a message
    /// that the user approved.
    pub consent: Option<u32>,
    pub pause: Pause,
    /// Whether another attempt covers this slot or workday. `None` when the
    /// ledger gave no answer.
    pub taken: Option<bool>,
    /// For a preview, what the app shows. Right before a start, only a reading
    /// made for it, or why that failed.
    pub reading: Result<&'a Snapshot, AdapterError>,
    pub max_age: Duration,
    pub reserve: Reserve,
}

/// Which allowance of a snapshot to judge, and how strictly.
#[derive(Clone, Copy, Debug)]
pub struct Look {
    pub now: UtcInstant,
    pub provider: ProviderId,
    pub pool: PoolId,
    pub max_age: Duration,
    pub reserve: Reserve,
}

/// An allowance that the user can use now, as far as the provider reported it.
/// It has no amount: a percentage of one plan says nothing about another.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Capacity {
    /// When the oldest part of the evidence was read.
    pub read_at: UtcInstant,
    /// The first reset of any of its limits.
    pub reset: Option<UtcInstant>,
    /// From here on the evidence is too old, or a reset has changed it.
    pub until: UtcInstant,
}

/// Holds only reason codes and times, so it may be kept.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
#[must_use]
pub enum Decision {
    Allow(Allowed),
    /// Not this time, whatever a new reading says.
    Skip(Blocked),
    /// Decide again with a new reading, from `at` and before `until`.
    Recheck {
        blocked: Blocked,
        at: UtcInstant,
        until: UtcInstant,
    },
}

/// Only [`decide`] makes one.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Allowed {
    until: UtcInstant,
}

impl Allowed {
    /// Send only before this moment. From here on the reading is too old or
    /// the start too late, and [`decide`] no longer allows it.
    pub fn until(self) -> UtcInstant {
        self.until
    }
}

/// Everything that stands in the way, not only the first thing found.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Blocked {
    /// The provider's permission, apart from the rest, so that it is visible
    /// what would still be missing once it is given.
    pub permission: Option<Reason>,
    pub reasons: Vec<Reason>,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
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
}

/// How the window should present a reason.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// The app asks again by itself.
    Temporary,
    /// The user or a reset can change it. Too late for a start that is due.
    Changeable,
    /// The app cannot start this subscription automatically.
    Limitation,
    /// This one start is over. The next is not affected.
    Over,
}

/// Text for the user.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Explanation {
    pub reason: &'static str,
    /// What the user can do.
    pub instead: &'static str,
}

pub(crate) const BY_HAND: &str = "Set a reminder and send the first message yourself.";
pub(crate) const CHECK_BY_HAND: &str =
    "Check the usage page of your provider. Set a reminder and send the first message yourself.";
pub(crate) const NOTHING: &str = "You don't need to do anything.";

impl Reason {
    pub fn kind(self) -> Kind {
        use Reason::*;
        match self {
            TooEarly | NoReading | StaleReading => Kind::Temporary,
            ScheduleOff | Paused | HistoryUnavailable | SignedOut | NotASubscription
            | AccountChanged | AccountNotConfirmed | PaidUsage | WindowActive | LimitReached
            | ReserveReached => Kind::Changeable,
            NotCleared | UntestedVersion | IncompleteEvidence | SignInUnknown | AccountUnknown
            | PaidUsageUnknown | LimitsUnknown | WindowUnknown | NoShortWindow | NotFirstUse
            | RuleUnknown => Kind::Limitation,
            ScheduleChanged | AlreadyTried | DeadlineMissed => Kind::Over,
        }
    }

    pub fn explain(self) -> Explanation {
        use Reason::*;
        let (reason, instead) = match self {
            NotCleared => ("Automatic sending isn't available yet.", BY_HAND),
            TooEarly => ("It is not time yet.", NOTHING),
            NoReading => (
                "The provider could not be read.",
                "The app tries again. Check your connection if this stays.",
            ),
            StaleReading => ("The usage reading is too old.", "The app reads it again."),
            ScheduleOff => (
                "No schedule with a message is on for this subscription.",
                "Set up a schedule and approve its message.",
            ),
            Paused => ("Scheduling is paused.", "Resume it in Settings."),
            HistoryUnavailable => (
                "The app can't tell what was already sent.",
                "Follow the storage message in the app.",
            ),
            SignedOut => ("You are signed out.", "Sign in with the provider's CLI."),
            NotASubscription => (
                "The CLI is not signed in with a subscription.",
                "Sign in with your subscription in the provider's CLI.",
            ),
            AccountChanged => (
                "Another account is signed in.",
                "Sign in with the scheduled account, or set up a schedule for this one.",
            ),
            AccountNotConfirmed => (
                "It is not confirmed which subscription this is.",
                "Confirm the subscription first.",
            ),
            PaidUsage => (
                "This request could cost extra money.",
                "Turn off paid usage with your provider.",
            ),
            WindowActive => ("A usage period is already running.", NOTHING),
            LimitReached => ("A usage limit is used up.", "Wait until it resets."),
            ReserveReached => (
                "A usage limit has reached your reserve.",
                "Wait until it resets, or lower the reserve.",
            ),
            UntestedVersion => (
                "Automatic starts have not been checked with this CLI version.",
                BY_HAND,
            ),
            IncompleteEvidence => (
                "The CLI does not report everything a safe start needs.",
                BY_HAND,
            ),
            SignInUnknown => ("The CLI does not say how you are signed in.", BY_HAND),
            AccountUnknown => ("The CLI does not say which account is signed in.", BY_HAND),
            PaidUsageUnknown => (
                "The app can't rule out that this costs extra money.",
                BY_HAND,
            ),
            LimitsUnknown => ("The provider does not report every limit.", CHECK_BY_HAND),
            WindowUnknown => (
                "The provider does not say whether a usage period is running.",
                CHECK_BY_HAND,
            ),
            NoShortWindow => (
                "This subscription has no short usage period to start.",
                "An early message would not help here.",
            ),
            NotFirstUse => (
                "The usage period does not start with the first message.",
                "An early message would not help here.",
            ),
            RuleUnknown => ("It is not known what starts the usage period.", BY_HAND),
            ScheduleChanged => (
                "The schedule was changed after this start was planned.",
                NOTHING,
            ),
            AlreadyTried => ("There was already a start for this workday.", NOTHING),
            DeadlineMissed => ("The time for this start has passed.", BY_HAND),
        };
        Explanation { reason, instead }
    }
}

/// A preview for a later start usually answers `Recheck` with
/// [`Reason::TooEarly`] alone when nothing else stands in the way.
pub fn decide(input: &Input<'_>) -> Decision {
    let now = input.now.value();
    let Planned {
        start, deadline, ..
    } = input.planned;
    let early = now < start.value();
    let mut found = Found::default();
    let look = Look {
        now: input.now,
        provider: input.planned.provider,
        pool: input.planned.pool,
        max_age: input.max_age,
        reserve: input.reserve,
    };

    let locked = !input.permission.allows(input.planned.provider);

    if now >= deadline.value() {
        found.add(Reason::DeadlineMissed);
    } else if early {
        found.add(Reason::TooEarly);
    }
    match input.taken {
        Some(false) => {}
        Some(true) => found.add(Reason::AlreadyTried),
        None => found.add(Reason::HistoryUnavailable),
    }
    match input.consent {
        None => found.add(Reason::ScheduleOff),
        Some(now) if now != input.planned.revision => found.add(Reason::ScheduleChanged),
        Some(_) => {}
    }
    if input.pause.0 {
        found.add(Reason::Paused);
    }
    match input.evidence {
        StartEvidence::Verified | StartEvidence::Scheduled => {}
        StartEvidence::Incomplete => found.add(Reason::IncompleteEvidence),
        StartEvidence::UntestedVersion => found.add(Reason::UntestedVersion),
    }
    let mut again = if early { start } else { input.now };
    let mut until = deadline;
    match input.reading {
        Ok(snapshot) => {
            if let Some(expiry) =
                found.read_for_start(&look, snapshot, input.evidence == StartEvidence::Scheduled)
                && expiry.value() < until.value()
            {
                until = expiry;
            }
        }
        Err(error) => {
            found.add(unread(error));
            if let AdapterError::Throttled {
                retry_after: Some(wait),
            } = error
                && input.now.after(wait).value() > again.value()
            {
                again = input.now.after(wait);
            }
        }
    }

    if !locked && found.0.is_empty() {
        return Decision::Allow(Allowed { until });
    }
    let settled = found.0.iter().any(|reason| match reason.kind() {
        Kind::Temporary => false,
        Kind::Changeable => !early,
        Kind::Limitation | Kind::Over => true,
    });
    let blocked = Blocked {
        permission: locked.then_some(Reason::NotCleared),
        reasons: found.0,
    };
    if locked || settled || again.value() >= deadline.value() {
        Decision::Skip(blocked)
    } else {
        Decision::Recheck {
            blocked,
            at: again,
            until: deadline,
        }
    }
}

/// Judges an allowance for use by hand, by the same rules as [`decide`]. A
/// period that runs, or whose start is not known, does not stop the user. A
/// provider that leaves out its short or a longer limit confirms no capacity.
/// It permits no request.
pub fn capacity(look: &Look, snapshot: &Snapshot) -> Result<Capacity, Vec<Reason>> {
    use Reason::*;
    let mut found = Found::default();
    let expiry = found.read(look, snapshot);
    let only_for_a_start = |reason: &Reason| {
        matches!(
            reason,
            WindowActive | WindowUnknown | NotFirstUse | RuleUnknown
        )
    };
    found.0.retain(|reason| !only_for_a_start(reason));
    let (Some(expiry), Field::Known(pools), true) = (expiry, &snapshot.pools, found.0.is_empty())
    else {
        return Err(found.0);
    };
    let resets = limits(pools, look.pool.allowance).filter_map(|(_, meter)| match meter.reset_at {
        Field::Known(at) => Some(at),
        Field::Missing(_) => None,
    });
    let reset = resets.min_by_key(|at| at.value());
    let until = match reset {
        Some(reset) if reset.value() < expiry.value() => reset,
        _ => expiry,
    };
    if until.value() <= look.now.value() {
        return Err(vec![StaleReading]);
    }
    Ok(Capacity {
        read_at: expiry.before(look.max_age),
        reset,
        until,
    })
}

/// The reported limits that count for one allowance of an account, each with
/// whether it came with that allowance. A limit for the whole account may come
/// with another one. Only one for a group of models there cannot apply here.
pub fn limits(pools: &[Pool], allowance: AllowanceId) -> impl Iterator<Item = (bool, &Meter)> {
    pools.iter().flat_map(move |pool| {
        let own = pool.allowance == allowance;
        let meters = match &pool.meters {
            Field::Known(meters) => meters.as_slice(),
            Field::Missing(_) => &[],
        };
        let applies =
            move |meter: &&Meter| own || !matches!(meter.scope, Field::Known(Scope::ModelGroup(_)));
        meters.iter().filter(applies).map(move |meter| (own, meter))
    })
}

/// Whether the provider reported that nothing is left of this limit.
pub fn used_up(meter: &Meter) -> bool {
    let mut found = Found::default();
    found.usage(meter, Reserve(0));
    found.0.contains(&Reason::LimitReached)
}

pub(crate) fn unread(error: AdapterError) -> Reason {
    match error {
        AdapterError::ExpiredLogin => Reason::SignedOut,
        AdapterError::AccountChanged => Reason::AccountChanged,
        AdapterError::NotASubscription => Reason::NotASubscription,
        AdapterError::Timeout
        | AdapterError::Throttled { .. }
        | AdapterError::Cancelled
        | AdapterError::Offline => Reason::NoReading,
        AdapterError::PermissionDenied
        | AdapterError::IncompatibleCli
        | AdapterError::UnavailableField
        | AdapterError::Unsupported => Reason::LimitsUnknown,
    }
}

/// Reasons in the order in which they were found, each one once.
#[derive(Default)]
pub(crate) struct Found(pub(crate) Vec<Reason>);

impl Found {
    fn add(&mut self, reason: Reason) {
        if !self.0.contains(&reason) {
            self.0.push(reason);
        }
    }

    /// Returns when the oldest part of the reading gets too old.
    pub(crate) fn read(&mut self, look: &Look, snapshot: &Snapshot) -> Option<UtcInstant> {
        self.read_for_start(look, snapshot, false)
    }

    fn read_for_start(
        &mut self,
        look: &Look,
        snapshot: &Snapshot,
        scheduled: bool,
    ) -> Option<UtcInstant> {
        if snapshot.installation.provider != look.provider {
            self.add(Reason::AccountChanged);
            return None;
        }
        match snapshot.auth {
            Field::Known(Auth::Subscription | Auth::ChatGpt) => {}
            Field::Known(Auth::SignedOut) | Field::Missing(Missing::SignedOut) => {
                self.add(Reason::SignedOut);
                return None;
            }
            Field::Known(Auth::ApiKey | Auth::Bedrock | Auth::Gateway | Auth::Other) => {
                self.add(Reason::NotASubscription);
            }
            Field::Missing(_) => self.add(Reason::SignInUnknown),
        }
        match snapshot.billing {
            Field::Known(Billing::Subscription) => {}
            // A direct Claude subscription reading can establish the current
            // route but not future overage settings. The consent warns of this.
            Field::Known(Billing::Unknown)
                if scheduled
                    && look.provider == ProviderId::ClaudeCode
                    && snapshot.auth == Field::Known(Auth::Subscription) => {}
            Field::Known(Billing::Metered | Billing::Mixed) => self.add(Reason::PaidUsage),
            Field::Known(Billing::Unknown) | Field::Missing(_) => {
                self.add(Reason::PaidUsageUnknown);
            }
        }
        let mut expiry = self.current(look, &snapshot.observed_at, true);
        match snapshot.account {
            Field::Known(account) if account == look.pool.account => {}
            Field::Known(_) => {
                self.add(Reason::AccountChanged);
                return None;
            }
            Field::Missing(_) => {
                self.add(Reason::AccountUnknown);
                return None;
            }
        }
        let Field::Known(pools) = &snapshot.pools else {
            self.add(Reason::LimitsUnknown);
            return None;
        };
        let wanted = |pool: &&Pool| pool.allowance == look.pool.allowance;
        let Some(pool) = pools.iter().find(wanted) else {
            self.add(Reason::LimitsUnknown);
            return None;
        };
        if pool.identity == Identity::Unresolved {
            self.add(Reason::AccountNotConfirmed);
        }

        if pools
            .iter()
            .any(|pool| matches!(pool.meters, Field::Missing(_)))
        {
            self.add(Reason::LimitsUnknown);
        }
        let limits: Vec<_> = limits(pools, look.pool.allowance).collect();
        for (_, meter) in &limits {
            let fresh = meter.freshness == Freshness::Fresh;
            let until = self.current(look, &meter.observed_at, fresh);
            expiry = match (expiry, until) {
                (Some(a), Some(b)) => Some(if a.value() < b.value() { a } else { b }),
                _ => None,
            };
        }

        // An adapter leaves out a limit that the provider did not mention, so
        // a list without it proves nothing. Only an entry that says "not
        // applicable", or an empty list, confirms that a limit does not exist.
        // A model group's limit does not stand in for a missing general one.
        let none = pool.meters == Field::Known(vec![]);
        for period in longer_periods(look.provider) {
            let listed = |(_, meter): &(bool, &Meter)| {
                general(meter) && meter.period == Field::Known(*period)
            };
            if !none && !limits.iter().any(listed) {
                self.add(Reason::LimitsUnknown);
            }
        }
        // The request may use any model, so a model group's limit in this pool
        // still blocks. It never shows that the general short window is known.
        let (mut short, mut other_short) = (false, false);
        for (own, meter) in limits {
            if meter.reading == Field::Missing(Missing::NotApplicable) {
                continue;
            }
            self.usage(meter, look.reserve);
            match (&meter.period, &meter.duration_seconds) {
                (Field::Known(Period::Short), Field::Known(length)) if length.get() < DAY => {}
                (Field::Known(Period::Weekly | Period::Monthly), _) => {}
                (Field::Known(Period::Other), Field::Known(length)) if length.get() >= DAY => {}
                _ => self.add(Reason::LimitsUnknown),
            }
            if own && meter.period == Field::Known(Period::Short) {
                if general(meter) {
                    short = true;
                } else {
                    other_short = true;
                }
                self.window(meter, look.now, scheduled);
            }
        }
        if !short {
            self.add(if other_short {
                Reason::LimitsUnknown
            } else {
                Reason::NoShortWindow
            });
        }
        expiry
    }

    /// Whether something was read recently enough, and until when that holds.
    fn current(
        &mut self,
        look: &Look,
        seen: &Field<UtcInstant>,
        fresh: bool,
    ) -> Option<UtcInstant> {
        let now = look.now.value();
        if let Field::Known(seen) = seen
            && fresh
            // One from the future says nothing about its age.
            && seen.value() <= now
            && seen.after(look.max_age).value() > now
        {
            return Some(seen.after(look.max_age));
        }
        self.add(Reason::StaleReading);
        None
    }

    /// Exactly at the reserve blocks. The provider's number is taken as it is.
    /// If it was rounded down, a start can go out with up to one point less
    /// than the reserve left, so this can err towards sending by that much.
    pub(crate) fn usage(&mut self, meter: &Meter, reserve: Reserve) {
        let Field::Known(reading) = &meter.reading else {
            return self.add(Reason::LimitsUnknown);
        };
        // Compared without dividing, so that nothing is rounded here.
        let units = |native: &Native| match native.limit {
            Field::Known(limit) => Some((native.used.value(), limit.value())),
            Field::Missing(_) => None,
        };
        let measured = match &reading.usage {
            Usage::Percentage { used, native } => [
                Some((used.value(), 100.0)),
                match native {
                    Field::Known(native) => units(native),
                    Field::Missing(_) => None,
                },
            ],
            Usage::Native { units: native, .. } => [units(native), None],
        };
        if measured == [None, None] {
            self.add(Reason::LimitsUnknown);
        }
        let reached = |share: u8| {
            let mut all = measured.iter().flatten();
            all.any(|(used, limit)| used * 100.0 >= limit * f64::from(share))
        };
        if reading.window == Window::Exhausted || reached(100) {
            self.add(Reason::LimitReached);
        } else if reached(100 - reserve.0) {
            self.add(Reason::ReserveReached);
        }
    }

    /// An estimate for a scheduled message never changes the reported window.
    fn window(&mut self, meter: &Meter, now: UtcInstant, scheduled: bool) {
        match meter.rule {
            Field::Known(Rule::FirstUse) => {}
            Field::Known(Rule::Fixed | Rule::Rolling) => self.add(Reason::NotFirstUse),
            Field::Known(Rule::Unknown) | Field::Missing(_) => self.add(Reason::RuleUnknown),
        }
        let ahead = matches!(meter.reset_at, Field::Known(at) if at.value() > now.value());
        match meter.window() {
            // A window that has a reset ahead is running after all.
            Window::Inactive if !ahead => {}
            Window::Unknown if scheduled => {
                // Usage is rounded. A future reset takes precedence even at 0%.
                let empty = matches!(&meter.reading, Field::Known(reading)
                    if matches!(&reading.usage, Usage::Percentage { used, .. } if used.value() == 0.0));
                if ahead || !empty {
                    self.add(Reason::WindowActive);
                } else if !matches!(
                    meter.reset_at,
                    Field::Missing(Missing::NotReported) | Field::Known(_)
                ) {
                    self.add(Reason::WindowUnknown);
                }
            }
            Window::Inactive | Window::Unknown => self.add(Reason::WindowUnknown),
            Window::Active => self.add(Reason::WindowActive),
            Window::Exhausted => self.add(Reason::LimitReached),
        }
    }
}

/// Whether a limit is known to count for every model. One without a scope may
/// be for a few models only, so it proves nothing about the others.
pub(crate) fn general(meter: &Meter) -> bool {
    match &meter.scope {
        Field::Known(Scope::Account | Scope::Workspace | Scope::Shared) => true,
        Field::Known(Scope::ModelGroup(_)) | Field::Missing(_) => false,
    }
}

/// The longer limits that some plan of a provider has. Each has to be reported,
/// or confirmed as absent. Source: `docs/providers`.
fn longer_periods(provider: ProviderId) -> &'static [Period] {
    match provider {
        ProviderId::Codex | ProviderId::ClaudeCode => &[Period::Weekly],
        ProviderId::OpenCode => &[Period::Weekly, Period::Monthly],
    }
}
