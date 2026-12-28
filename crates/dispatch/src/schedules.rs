//! The schedules as the user sees and changes them, and the only source of
//! what the loop plans. Nothing here calls a provider or reads a new limit.
use crate::{
    GRACE, Setup,
    form::{Checked, DAY, Form, Problem},
    locked,
    preview::{Check, Moment, Preview, preview},
    remind::Reminder,
    send::{Judge, meters},
    with_store,
};
use mms_domain::{
    Auth, Field, Identity, Meter, Missing, Permission, PoolId, ProviderId, Scope, Snapshot,
    StartEvidence, UtcInstant,
    adapter::{Adapter, AdapterError},
};
use mms_refresh::{Clock, Ledger, Refresher, Subscription as Source};
use mms_scheduler::{
    ActiveMinutes, Break, Start,
    decide::{Decision, Explanation, Reason as Cause, Reserve},
    find_zone,
};
use mms_storage::{Error, Plan, PoolUse, Saved, Schedule, Store};
use serde::Serialize;
use std::sync::{Arc, Mutex};
use time::Date;

type Paused = dyn Fn() -> Option<bool> + Send + Sync;
type Zone = dyn Fn() -> Option<String> + Send + Sync;

/// The same parts that [`crate::Host`] gives to the loop.
pub struct Sources {
    pub refresher: Arc<Refresher>,
    pub adapters: Vec<(ProviderId, Arc<dyn Adapter>)>,
    pub ledger: Ledger,
    pub clock: Arc<dyn Clock>,
    pub paused: Box<Paused>,
    pub zone: Box<Zone>,
    pub permission: fn(ProviderId) -> Permission,
    pub evidence: fn(ProviderId, Option<&str>) -> StartEvidence,
}

/// Switched off by the user, but not yet in the store.
#[derive(Default)]
struct Off {
    all: bool,
    pools: Vec<PoolId>,
}

impl Off {
    fn has(&self, pool: PoolId) -> bool {
        self.all || self.pools.contains(&pool)
    }
    fn is_empty(&self) -> bool {
        !self.all && self.pools.is_empty()
    }
}

pub struct Schedules {
    pub(crate) sources: Sources,
    off: Mutex<Off>,
}

/// Everything the schedule page shows.
#[derive(Clone, Serialize)]
pub struct View {
    /// Whether the store could be read. Without it there are no schedules here,
    /// and nothing starts.
    pub readable: bool,
    /// Whether something is off that the store does not know yet. It would be
    /// on again after a restart.
    pub unsaved: bool,
    /// The computer's time zone.
    pub zone: Option<String>,
    pub grace_minutes: u64,
    pub subscriptions: Vec<Subscription>,
    /// Connected CLIs, or limits of them, that no schedule can be tied to.
    pub unplanned: Vec<Unplanned>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Unplanned {
    pub provider: ProviderId,
    pub why: Explanation,
}

/// One allowance. It has one schedule, whoever uses it.
#[derive(Clone, Serialize)]
pub struct Subscription {
    pub pool: PoolId,
    pub uses: Vec<Use>,
    /// The models that its limits are for, when they are not for all.
    pub model_groups: Vec<String>,
    /// What the form starts with.
    pub form: Form,
    pub saved: Option<Current>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Use {
    pub provider: ProviderId,
    pub label: Field<String>,
    pub plan: Field<String>,
    /// Whether the CLI shows this pool right now.
    pub seen: bool,
    /// Why this CLI can't send yet, whatever the schedule says.
    pub locked: Option<Explanation>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Current {
    pub revision: u32,
    pub complete: bool,
    /// Whether automatic sending is on. A pause is apart from it.
    pub enabled: bool,
    /// The user confirmed an older version of it.
    pub outdated: bool,
    pub skipped: Option<String>,
    /// The next request that is not skipped and that helps.
    pub next: Option<Next>,
    /// Why automatic sending can't be switched on. Empty if it can.
    pub obstacles: Vec<Explanation>,
    /// None as long as the schedule is not complete.
    pub reminder: Option<Reminder>,
    pub preview: Option<Preview>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Next {
    pub work_date: String,
    pub request: Moment,
}

/// Why a change was not made. Nothing was saved.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Refused {
    Problems(Vec<Problem>),
    /// The schedule was changed after the window read it.
    Outdated,
    /// The store did not take it.
    NotSaved,
    NotPossible(Vec<Explanation>),
    /// What the user confirmed or skipped is not what comes next any more.
    Moved,
}

impl From<Error> for Refused {
    fn from(error: Error) -> Self {
        match error {
            Error::Outdated => Self::Outdated,
            _ => Self::NotSaved,
        }
    }
}

fn problem(field: &str, text: &str) -> Refused {
    Refused::Problems(vec![Problem {
        field: field.into(),
        text: text.into(),
    }])
}

const fn why(reason: &'static str, instead: &'static str) -> Explanation {
    Explanation { reason, instead }
}
const NOT_READ: Explanation = why(
    "The limits of this subscription have not been read yet.",
    "Refresh it on the Overview page.",
);
const NOT_CONNECTED: Explanation = why(
    "The CLI for this schedule is not connected.",
    "Connect it in Settings.",
);
const NOT_SHOWN: Explanation = why(
    "The CLI does not show this subscription right now.",
    "Sign in with it to plan and send. The schedule is kept.",
);
/// Go is set up in OpenCode, so a hint to sign in would be wrong.
const GO: Explanation = why(
    "OpenCode does not report your Go plan or its limits.",
    "Check them in the OpenCode console.",
);
const INCOMPLETE: Explanation = why(
    "This schedule is not complete.",
    "Edit it, check every value and save it.",
);

pub(crate) fn setup(pool: PoolId, schedule: &Schedule, plan: &Plan) -> Option<Setup> {
    let pause = |(start_minute, end_minute): &(u16, u16)| Break {
        start_minute: *start_minute,
        end_minute: *end_minute,
    };
    Some(Setup {
        provider: plan.provider,
        pool,
        schedule: schedule.clone(),
        breaks: plan.breaks.iter().map(pause).collect(),
        days_off: plan.days_off.clone(),
        start: match plan.request_minute {
            Some(minute) => Start::Manual { minute },
            None => Start::Automatic,
        },
        active_minutes: plan.active_minutes.map(ActiveMinutes),
        reserve: Reserve::new(plan.reserve)?,
    })
}

/// Why no schedule can be tied to what this CLI shows.
fn unplanned(source: &Source) -> Vec<Explanation> {
    let Some(snapshot) = &source.snapshot else {
        return vec![NOT_READ];
    };
    let unsupported = snapshot.pools == Field::Missing(Missing::Unsupported);
    if source.provider == ProviderId::OpenCode && unsupported {
        return vec![GO];
    }
    let cause = match (&snapshot.pools, &snapshot.auth, &snapshot.account) {
        (Field::Known(pools), _, Field::Known(_)) if !pools.is_empty() => {
            let open = |pool: &mms_domain::Pool| pool.identity == Identity::Unresolved;
            if !pools.iter().any(open) {
                return vec![];
            }
            Cause::AccountNotConfirmed
        }
        (_, Field::Known(Auth::SignedOut) | Field::Missing(Missing::SignedOut), _) => {
            Cause::SignedOut
        }
        (_, Field::Known(Auth::ApiKey | Auth::Bedrock | Auth::Gateway | Auth::Other), _) => {
            Cause::NotASubscription
        }
        (_, _, Field::Missing(_)) => Cause::AccountUnknown,
        _ => Cause::LimitsUnknown,
    };
    vec![cause.explain()]
}

/// What is known about the limits of a schedule, or why nothing is.
pub(crate) fn meters_of<'a>(
    sources: &'a [Source],
    setup: &Setup,
) -> Result<&'a Field<Vec<Meter>>, Explanation> {
    let source = sources.iter().find(|s| s.provider == setup.provider);
    let snapshot = source.ok_or(NOT_CONNECTED)?.snapshot.as_ref();
    meters(snapshot.ok_or(NOT_READ)?, setup.pool).ok_or(NOT_SHOWN)
}

fn shows(snapshot: &Snapshot, pool: PoolId) -> bool {
    meters(snapshot, pool).is_some()
}

pub(crate) fn model_groups(sources: &[Source], pool: PoolId) -> Vec<String> {
    let mut groups = vec![];
    let snapshots = sources.iter().filter_map(|source| source.snapshot.as_ref());
    for known in snapshots.filter_map(|snapshot| meters(snapshot, pool)) {
        let Field::Known(meters) = known else {
            continue;
        };
        for meter in meters {
            if let Field::Known(Scope::ModelGroup(group)) = &meter.scope
                && !groups.contains(group)
            {
                groups.push(group.clone());
            }
        }
    }
    groups
}

impl Schedules {
    pub fn new(sources: Sources) -> Self {
        Self {
            sources,
            off: Mutex::default(),
        }
    }

    pub(crate) fn store<T>(
        &self,
        work: impl FnOnce(&mut Store) -> mms_storage::Result<T>,
    ) -> mms_storage::Result<T> {
        with_store(&self.sources.ledger, work)
    }

    /// Whether the user switched automatic sending on.
    pub(crate) fn enabled(&self, saved: &Saved) -> bool {
        saved.enabled() && !locked(&self.off).has(saved.pool)
    }

    /// For [`crate::Host::plans`]: complete, confirmed and not switched off.
    pub fn plans(&self) -> Vec<Setup> {
        self.retry_disables();
        let saved = self.store(|store| store.plans()).unwrap_or_default();
        let off = locked(&self.off);
        saved
            .iter()
            .filter(|saved| saved.enabled() && !off.has(saved.pool))
            .filter_map(|saved| {
                let mut setup = setup(saved.pool, &saved.schedule, saved.plan.as_ref()?)?;
                setup.days_off.extend(saved.skipped);
                Some(setup)
            })
            .collect()
    }

    /// Saves what was switched off while the store did not take it.
    /// Desktop maintenance calls this even when dispatch is paused and the
    /// window is hidden. With no pending change it never opens the store.
    pub fn retry_disables(&self) {
        let mut off = locked(&self.off);
        if off.all && self.store(|store| store.disable_plans(None)).is_ok() {
            *off = Off::default();
        }
        off.pools.retain(|pool| {
            self.store(|store| store.disable_plans(Some(*pool)))
                .is_err()
        });
    }

    pub fn view(&self) -> View {
        self.retry_disables();
        let sources = self.sources.refresher.subscriptions().subscriptions;
        let zone = (self.sources.zone)().and_then(|zone| find_zone(&zone));
        let read = self.store(|store| {
            let saved = store.plans()?;
            let mut pools: Vec<PoolId> = vec![];
            for source in &sources {
                match &source.snapshot {
                    Some(snapshot) => {
                        let shown = match &snapshot.pools {
                            Field::Known(pools) => pools.len(),
                            Field::Missing(_) => 0,
                        };
                        pools.extend((0..shown).filter_map(|i| snapshot.confirmed_pool(i)));
                    }
                    // Not read since the launch.
                    None => pools.extend(store.known_pools(source.provider)?),
                }
            }
            pools.extend(saved.iter().map(|saved| saved.pool));
            let mut found: Vec<(PoolId, Vec<_>)> = vec![];
            for pool in pools {
                if !found.iter().any(|(known, _)| *known == pool) {
                    found.push((pool, store.uses(pool)?));
                }
            }
            Ok((saved, found))
        });
        let mut unplanned_here = vec![];
        for source in &sources {
            let provider = source.provider;
            let reasons = unplanned(source).into_iter();
            unplanned_here.extend(reasons.map(|why| Unplanned { provider, why }));
        }
        let unsaved = !locked(&self.off).is_empty();
        let readable = read.is_ok();
        let (saved, pools) = read.unwrap_or_default();
        let subscriptions = pools.into_iter().map(|(pool, stored)| {
            let saved = saved.iter().find(|saved| saved.pool == pool);
            let uses = self.uses(&sources, pool, stored);
            let provider = uses
                .iter()
                .find(|user| user.seen)
                .or(uses.first())
                .map_or(ProviderId::Codex, |user| user.provider);
            Subscription {
                pool,
                uses,
                model_groups: model_groups(&sources, pool),
                form: match saved {
                    Some(saved) => Form::of(saved, provider),
                    None => Form::new(provider, zone.clone()),
                },
                saved: saved.map(|saved| self.current(&sources, saved)),
            }
        });
        View {
            readable,
            unsaved,
            zone: zone.clone(),
            grace_minutes: GRACE.as_secs() / 60,
            subscriptions: subscriptions.collect(),
            unplanned: unplanned_here,
        }
    }

    pub(crate) fn uses(&self, sources: &[Source], pool: PoolId, stored: Vec<PoolUse>) -> Vec<Use> {
        let mut uses: Vec<Use> = vec![];
        let shown = sources.iter().filter_map(|source| {
            let snapshot = source.snapshot.as_ref()?;
            let (label, plan) = (snapshot.label.clone(), snapshot.plan.clone());
            shows(snapshot, pool).then_some((source.provider, label, plan, true))
        });
        let stored = stored
            .into_iter()
            .map(|(p, label, plan)| (p, label, plan, false));
        for (provider, label, plan, seen) in shown.chain(stored) {
            if !uses.iter().any(|user| user.provider == provider) {
                uses.push(Use {
                    provider,
                    label,
                    plan,
                    seen,
                    locked: self.locked(provider),
                });
            }
        }
        uses
    }

    fn locked(&self, provider: ProviderId) -> Option<Explanation> {
        let allowed = (self.sources.permission)(provider).allows(provider);
        (!allowed).then(|| Cause::NotCleared.explain())
    }

    fn current(&self, sources: &[Source], saved: &Saved) -> Current {
        let plan = saved.message.as_ref().and(saved.plan.as_ref());
        let setup = plan.and_then(|plan| setup(saved.pool, &saved.schedule, plan));
        let shown = setup.map(|setup| (self.look(sources, &setup, saved.skipped, false), setup));
        let next = shown
            .as_ref()
            .and_then(|(preview, _)| self.next(saved.pool, preview));
        let obstacles = match &shown {
            Some((preview, setup)) => self.obstacles(sources, setup, preview),
            None => {
                let provider = saved.plan.as_ref().map(|plan| plan.provider);
                let locked = provider.and_then(|provider| self.locked(provider));
                locked.into_iter().chain([INCOMPLETE]).collect()
            }
        };
        let reminder = shown
            .as_ref()
            .map(|(_, setup)| self.reminder(sources, saved, setup));
        Current {
            reminder,
            revision: saved.schedule.revision,
            complete: shown.is_some(),
            enabled: self.enabled(saved),
            outdated: saved.confirmed.is_some() && !saved.enabled(),
            skipped: saved.skipped.map(|day| day.to_string()).filter(|day| {
                // Once it is over it is only history.
                let days = shown.iter().flat_map(|(preview, _)| &preview.days);
                days.into_iter().any(|shown| shown.date == *day)
            }),
            next,
            obstacles,
            preview: shown.map(|(preview, _)| preview),
        }
    }

    /// Days whose request went out, or may have, are over.
    fn next(&self, pool: PoolId, preview: &Preview) -> Option<Next> {
        preview.days.iter().find_map(|day| {
            let request = day
                .request
                .clone()
                .filter(|_| day.helps && day.free.is_none())?;
            let date = Date::parse(&day.date, DAY);
            let sent = self.store(|store| store.sent(pool, date.map_err(|_| Error::Damaged)?));
            (!sent.ok()?).then(|| Next {
                work_date: day.date.clone(),
                request,
            })
        })
    }

    /// The preview and the dry run of a complete schedule.
    fn look(
        &self,
        sources: &[Source],
        setup: &Setup,
        skipped: Option<Date>,
        learn: bool,
    ) -> Preview {
        let source = sources.iter().find(|s| s.provider == setup.provider);
        let snapshot = source.and_then(|source| source.snapshot.as_ref());
        let known = meters_of(sources, setup);
        let now = self.sources.clock.now();
        let mut shown = preview(setup, skipped, known, now);
        if learn && let (Some(snapshot), Ok(meters)) = (snapshot, known) {
            shown.learning = self.learning(setup, snapshot, meters, now, &shown);
        }
        let first = shown
            .days
            .iter()
            .find(|day| day.helps && day.free.is_none());
        if let (Some(day), Ok(known)) = (first, known)
            && let Some(request) = day.request.clone()
        {
            shown.check = self.check(setup, known, snapshot, &day.date, request, now);
        }
        shown
    }

    fn check(
        &self,
        setup: &Setup,
        meters: &Field<Vec<Meter>>,
        snapshot: Option<&Snapshot>,
        date: &str,
        request: Moment,
        now: UtcInstant,
    ) -> Option<Check> {
        let plan = setup.plan(meters, now, Date::parse(date, DAY).ok()?).ok()?;
        let job = setup.job("", &plan)?;
        let adapters = &self.sources.adapters;
        let (_, adapter) = adapters.iter().find(|(p, _)| *p == setup.provider)?;
        let judge = Judge {
            ledger: &self.sources.ledger,
            clock: &*self.sources.clock,
            paused: &*self.sources.paused,
            permission: self.sources.permission,
            evidence: self.sources.evidence,
            agreed: Some(setup.schedule.revision),
        };
        let reading = snapshot.ok_or(AdapterError::Offline);
        let decision = judge.decide(&job, None, reading, &**adapter);
        let blocked = match &decision {
            Decision::Allow(_) => None,
            Decision::Skip(blocked) | Decision::Recheck { blocked, .. } => Some(blocked),
        };
        Some(Check::new(request, blocked))
    }

    /// Permission first: without it nothing else matters.
    fn obstacles(&self, sources: &[Source], setup: &Setup, shown: &Preview) -> Vec<Explanation> {
        let mut found: Vec<_> = self.locked(setup.provider).into_iter().collect();
        found.extend(shown.limits);
        if let Some(check) = &shown.check {
            found.extend(&check.limitation);
        } else if shown.limits.is_none() {
            found.push(why(
                "None of the next workdays has a request that would help.",
                "Change the hours or the time of the request.",
            ));
        }
        // The version may be known although no day could be planned.
        let source = sources.iter().find(|s| s.provider == setup.provider);
        if shown.check.is_none()
            && let Some(snapshot) = source.and_then(|source| source.snapshot.as_ref())
        {
            let version = match &snapshot.installation.cli_version {
                Field::Known(version) => Some(version.as_str()),
                Field::Missing(_) => None,
            };
            match (self.sources.evidence)(setup.provider, version) {
                StartEvidence::Verified | StartEvidence::Scheduled => {}
                StartEvidence::Incomplete => found.push(Cause::IncompleteEvidence.explain()),
                StartEvidence::UntestedVersion => found.push(Cause::UntestedVersion.explain()),
            }
        }
        found
    }

    /// Which CLIs can send for this pool.
    fn check_form(&self, pool: PoolId, form: &Form, learn: bool) -> Result<Checked, Refused> {
        let checked = form.check(learn).map_err(Refused::Problems)?;
        let stored = self.store(|store| store.uses(pool))?;
        let sources = self.sources.refresher.subscriptions().subscriptions;
        let uses = self.uses(&sources, pool, stored);
        if !uses.iter().any(|user| user.provider == form.provider) {
            return Err(problem(
                "provider",
                "This CLI does not use the subscription.",
            ));
        }
        Ok(checked)
    }

    /// Shows what a form would do. Nothing is saved.
    pub fn preview(&self, pool: PoolId, form: &Form) -> Result<Preview, Refused> {
        self.preview_edit(pool, form, false)
    }

    /// Only an explicit request from the open editor can read history.
    pub fn preview_edit(&self, pool: PoolId, form: &Form, learn: bool) -> Result<Preview, Refused> {
        let checked = self.check_form(pool, form, learn)?;
        let saved = self.store(|store| store.plans())?;
        let skipped = saved
            .iter()
            .find(|saved| saved.pool == pool)
            .and_then(|s| s.skipped);
        let setup = setup(pool, &checked.schedule, &checked.plan).ok_or(Refused::NotSaved)?;
        let sources = self.sources.refresher.subscriptions().subscriptions;
        Ok(self.look(&sources, &setup, skipped, learn))
    }

    /// `base` is the revision that was edited, or zero for a new schedule.
    pub fn save(&self, pool: PoolId, base: u32, form: &Form) -> Result<u32, Refused> {
        let Checked {
            schedule,
            message,
            plan,
        } = self.check_form(pool, form, false)?;
        let save = |store: &mut Store| store.save_plan(pool, base, &schedule, &message, &plan);
        Ok(self.store(save)?)
    }

    /// Everything that is needed to change one saved schedule.
    fn saved(&self, pool: PoolId, base: u32) -> Result<(Saved, Current), Refused> {
        self.retry_disables();
        let all = self.store(|store| store.plans())?;
        let saved = all.into_iter().find(|saved| saved.pool == pool);
        let saved = saved.filter(|saved| saved.schedule.revision == base);
        let saved = saved.ok_or(Refused::Outdated)?;
        let sources = self.sources.refresher.subscriptions().subscriptions;
        let current = self.current(&sources, &saved);
        Ok((saved, current))
    }

    /// Switches automatic sending on, after the user confirmed this revision
    /// with this first request. Refused as long as anything says that the app
    /// can't start this subscription.
    pub fn enable(&self, pool: PoolId, base: u32, first: UtcInstant) -> Result<u32, Refused> {
        let (_, current) = self.saved(pool, base)?;
        if !current.obstacles.is_empty() {
            return Err(Refused::NotPossible(current.obstacles));
        }
        if current.next.is_none_or(|next| next.request.at != first) {
            return Err(Refused::Moved);
        }
        if locked(&self.off).has(pool) {
            return Err(Refused::NotSaved);
        }
        Ok(self.store(|store| store.confirm_plan(pool, base))?)
    }

    /// Switches automatic sending off, for all pools without one. It holds at
    /// once, also when the store does not take it.
    pub fn disable(&self, pool: Option<PoolId>) {
        {
            let mut off = locked(&self.off);
            match pool {
                Some(pool) => off.pools.push(pool),
                None => off.all = true,
            }
        }
        self.retry_disables();
    }

    /// Skips the request of the workday that comes next.
    pub fn skip(&self, pool: PoolId, base: u32, work_date: &str) -> Result<u32, Refused> {
        let (_, current) = self.saved(pool, base)?;
        let next = current.next.filter(|_| current.skipped.is_none());
        if next.is_none_or(|next| next.work_date != work_date) {
            return Err(Refused::Moved);
        }
        let day = Date::parse(work_date, DAY).map_err(|_| Refused::Moved)?;
        Ok(self.store(|store| store.skip_request(pool, base, Some(day)))?)
    }

    pub fn undo_skip(&self, pool: PoolId, base: u32) -> Result<u32, Refused> {
        Ok(self.store(|store| store.skip_request(pool, base, None))?)
    }
}
