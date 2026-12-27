//! Reminds the user of what they do by hand. It works while automatic sending
//! is locked, off or paused, because nothing here goes through the loop that
//! sends: a reminder starts no CLI and takes no place in the ledger.
//!
//! A reminder is claimed in the store before it is shown. A crash between the
//! two loses it, and nothing can show it twice.
use crate::{
    Setup,
    form::{clock, minute},
    helps, locked,
    preview::Moment,
    schedules::{Schedules, meters_of, setup},
};
use mms_domain::{
    Auth, Field, Meter, Missing, Period, PoolId, ProviderId, UtcInstant, adapter::AdapterError,
};
use mms_refresh::{Problem, Subscription as Source};
use mms_scheduler::{
    Input, Reason, Start, chosen,
    decide::{Explanation, Kind},
    local, plan, quiet_until, workday, works_on,
};
use mms_storage::{Error, Filter, Outcome, Remind, Reminding, Saved};
use serde::{Deserialize, Serialize};
use std::{
    sync::{Arc, Condvar, Mutex},
    thread,
    time::Duration,
};
use time::Date;

/// The computer can sleep through any timer, so the clock is looked at often.
const LOOK: Duration = Duration::from_secs(30);
/// How long before a reset its reminder comes.
const BEFORE_RESET: Duration = Duration::from_secs(10 * 60);
const CLEANUP: Duration = Duration::from_secs(60 * 60);
/// More than one workday has of requests.
const MANY: u32 = 1000;
const TITLE: &str = "MilkMySub";

/// What the system says about notifications of this app.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Access {
    Granted,
    Denied,
    /// The system does not tell.
    Unknown,
    /// Nothing on this computer shows notifications.
    NoService,
}

/// The notifications of the system. Tests use a fake.
pub trait Notifier: Send + Sync {
    /// Never asks the user.
    fn access(&self) -> Access;
    /// Lets the system ask the user, if it does that at all.
    fn ask(&self);
    /// Whether the system took it. That does not mean that anyone saw it.
    fn show(&self, title: &str, body: &str) -> bool;
}

/// The same reminder inside the app, where names and times are always shown.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Notice {
    pub number: u64,
    pub event: Remind,
    pub provider: ProviderId,
    pub label: Field<String>,
    pub zone: String,
    /// The request, the reset, or the first moment to sign in.
    pub at: Moment,
    pub text: String,
    pub instead: &'static str,
    /// Whether the system took the notification.
    pub handed: bool,
    #[serde(skip)]
    pool: PoolId,
    /// It is of no use from here on.
    #[serde(skip)]
    until: UtcInstant,
}

/// When the reminder for the first message comes next.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Reminder {
    pub on: bool,
    pub next: Option<Moment>,
    /// Why there is none.
    pub why: Option<Explanation>,
}

/// What Settings shows, apart from each schedule's own switch.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Choices {
    /// `HH:MM` in the time zone of each schedule.
    pub quiet: Option<(String, String)>,
    pub details: bool,
    pub retention_days: u16,
    pub access: Access,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Chosen {
    pub quiet: Option<(String, String)>,
    pub details: bool,
}

const fn why(reason: &'static str, instead: &'static str) -> Explanation {
    Explanation { reason, instead }
}
const QUIET: Explanation = why(
    "The time falls in your quiet hours, and after them it would not help any more.",
    "Change the quiet hours in Settings, or the time of the request.",
);
const AT_WORK: Explanation = why(
    "The chosen time is when work starts.",
    "Choose an earlier time.",
);
const NO_BENEFIT: Explanation = why(
    "An early message would not reduce your waiting on the next workdays.",
    "You don't need to do anything.",
);
const SENT_BY_APP: Explanation = why(
    "The app sends this request itself.",
    "It reminds you if the request does not start.",
);

/// The times of a request are worked out with these.
type Known<'a> = Result<&'a Field<Vec<Meter>>, Explanation>;

pub(crate) struct Due {
    pool: PoolId,
    day: Date,
    event: Remind,
    provider: ProviderId,
    zone: String,
    at: UtcInstant,
    until: UtcInstant,
}

fn signed_out(source: Option<&Source>) -> bool {
    let Some(source) = source else {
        return false;
    };
    let auth = source.snapshot.as_ref().map(|snapshot| &snapshot.auth);
    source.problem == Some(Problem::Provider(AdapterError::ExpiredLogin))
        || matches!(
            auth,
            Some(Field::Known(Auth::SignedOut) | Field::Missing(Missing::SignedOut))
        )
}

/// Whether a first message at `now` still helps. Without known limits, a time
/// that the user has chosen counts until work starts.
fn helps_at(setup: &Setup, known: Known<'_>, now: UtcInstant, day: Date) -> bool {
    let Ok(meters) = known else {
        return true;
    };
    let input = Input {
        schedule: &setup.schedule,
        breaks: &setup.breaks,
        start: Start::Now,
        active_minutes: setup.active_minutes,
        meters,
        now,
    };
    match plan(&input, day) {
        Ok(plan) => helps(&plan),
        Err(reason) => reason.kind() == Kind::Limitation,
    }
}

/// The time for the first message of one workday. The preview and the loop get
/// theirs from the same [`Setup::plan`].
fn first(
    setup: &Setup,
    known: Known<'_>,
    now: UtcInstant,
    day: Date,
    work: UtcInstant,
) -> Result<UtcInstant, Explanation> {
    let Start::Manual { minute } = setup.start else {
        let by_hand = |reason: Explanation| {
            let instead = "Choose a time yourself. The app can remind you then.";
            why(reason.reason, instead)
        };
        return match setup.plan(known.map_err(by_hand)?, now, day) {
            Ok(plan) => match plan.suggestion.filter(|_| helps(&plan)) {
                Some(found) => Ok(found.at),
                None => Err(NO_BENEFIT),
            },
            Err(reason) if reason.kind() == Kind::Limitation => Err(by_hand(reason.explain())),
            Err(reason) => Err(reason.explain()),
        };
    };
    let at = chosen(&setup.schedule, day, minute).map_err(Reason::explain)?;
    if at.value() >= work.value() {
        return Err(AT_WORK);
    }
    let Ok(meters) = known else {
        return Ok(at);
    };
    // Whether it is late is asked apart from this.
    let asked = if at.value() < now.value() { at } else { now };
    match setup.plan(meters, asked, day) {
        Ok(plan) if helps(&plan) => Ok(at),
        Ok(_) => Err(NO_BENEFIT),
        Err(reason) if reason.kind() == Kind::Limitation => Ok(at),
        Err(reason) => Err(reason.explain()),
    }
}

/// None when the hours are not possible, so that nothing comes at a bad time.
fn quiet(zone: &str, hours: Option<(u16, u16)>, at: UtcInstant) -> Option<UtcInstant> {
    match hours {
        Some(hours) => match quiet_until(zone, hours, at) {
            Ok(until) => Some(until.unwrap_or(at)),
            Err(_) => None,
        },
        None => Some(at),
    }
}

impl Schedules {
    /// Whether the loop would send for this schedule.
    fn automatic(&self, saved: &Saved, provider: ProviderId) -> bool {
        self.enabled(saved)
            && (self.sources.permission)(provider).allows(provider)
            && (self.sources.paused)() == Some(false)
            && self
                .store(|store| store.preferences())
                .is_ok_and(|preferences| preferences.scheduling)
    }

    /// For the page. It is what [`Schedules::due`] will do if nothing changes.
    pub(crate) fn reminder(&self, sources: &[Source], saved: &Saved, setup: &Setup) -> Reminder {
        let on = saved.plan.as_ref().is_some_and(|plan| plan.reminder);
        let none = |why| Reminder {
            on,
            next: None,
            why: Some(why),
        };
        if self.automatic(saved, setup.provider) {
            return none(SENT_BY_APP);
        }
        let now = self.sources.clock.now();
        let zone = &setup.schedule.zone;
        let known = meters_of(sources, setup);
        let read = self.store(|store| store.reminding());
        let (Ok(Reminding { quiet: hours, .. }), Some(today)) = (read, local(zone, now)) else {
            return none(NO_BENEFIT);
        };
        let mut reason = None;
        let days = std::iter::successors(Some(today.date()), |day| day.next_day());
        // As far as the preview looks.
        for day in days.take(100).filter(|day| works_on(&setup.schedule, *day)) {
            if setup.days_off.contains(&day) || saved.skipped == Some(day) {
                continue;
            }
            let Ok(work) = workday(&setup.schedule, &setup.breaks, day) else {
                continue;
            };
            let over = |store: &mut mms_storage::Store| {
                Ok(store.sent(saved.pool, day)?
                    || store.reminded(saved.pool, Remind::Start, day)?)
            };
            if work.start.value() <= now.value() || self.store(over).unwrap_or(true) {
                continue;
            }
            let found = first(setup, known, now, day, work.start).and_then(|at| {
                let late = at.value() < now.value();
                let from = if late { now } else { at };
                let shown = quiet(zone, hours, from).ok_or(QUIET)?;
                let useful = shown.value() < work.start.value()
                    && (shown == at || helps_at(setup, known, shown, day));
                match useful {
                    true => Ok(shown),
                    false if shown == from => Err(NO_BENEFIT),
                    false => Err(QUIET),
                }
            });
            match found {
                Ok(at) => {
                    return Reminder {
                        on,
                        next: Moment::new(zone, at),
                        why: None,
                    };
                }
                Err(why) => reason = reason.or(Some(why)),
            }
        }
        none(reason.unwrap_or(NO_BENEFIT))
    }

    /// At most one for each subscription. Nothing is claimed yet.
    fn due(&self, now: UtcInstant) -> Vec<Due> {
        let read = self.store(|store| Ok((store.plans()?, store.reminding()?)));
        let Ok((all, choice)) = read else {
            return vec![];
        };
        let sources = self.sources.refresher.subscriptions().subscriptions;
        let on = all.iter().filter_map(|saved| {
            saved.message.as_ref()?;
            let plan = saved.plan.as_ref().filter(|plan| plan.reminder)?;
            Some((saved, setup(saved.pool, &saved.schedule, plan)?))
        });
        on.filter_map(|(saved, setup)| {
            let zone = &setup.schedule.zone;
            // Later, if it still helps then.
            if quiet(zone, choice.quiet, now) != Some(now) {
                return None;
            }
            let today = local(zone, now)?.date();
            // A shift can end after midnight, and a request can come before it.
            let days = [today.previous_day(), Some(today), today.next_day()];
            let mut days = days.into_iter().flatten();
            days.find_map(|day| self.due_on(&sources, saved, &setup, day, now))
        })
        .collect()
    }

    fn due_on(
        &self,
        sources: &[Source],
        saved: &Saved,
        setup: &Setup,
        day: Date,
        now: UtcInstant,
    ) -> Option<Due> {
        let schedule = &setup.schedule;
        if !works_on(schedule, day) || setup.days_off.contains(&day) || saved.skipped == Some(day) {
            return None;
        }
        let work = workday(schedule, &setup.breaks, day).ok()?;
        let now_in = |from: UtcInstant, until: UtcInstant| {
            from.value() <= now.value() && now.value() < until.value()
        };
        let due = |event, at, until| {
            // What can't be read counts as shown.
            let shown = self.store(|store| store.reminded(saved.pool, event, day));
            matches!(shown, Ok(false)).then(|| Due {
                pool: saved.pool,
                day,
                event,
                provider: setup.provider,
                zone: schedule.zone.clone(),
                at,
                until,
            })
        };
        let known = meters_of(sources, setup);
        let source = sources.iter().find(|s| s.provider == setup.provider);
        let sent = self.store(|store| store.sent(saved.pool, day)).ok()?;
        if !sent && signed_out(source) {
            let from = match setup.start {
                Start::Manual { minute } => chosen(schedule, day, minute).ok()?,
                _ => work.start,
            };
            if now_in(from, work.end) {
                return due(Remind::SignIn, from, work.end);
            }
        } else if !sent && now.value() < work.start.value() {
            let (event, at) = if self.automatic(saved, setup.provider) {
                (Remind::Blocked, self.stopped(saved.pool, day))
            } else {
                let at = first(setup, known, now, day, work.start);
                (Remind::Start, at.ok())
            };
            if let Some(at) = at
                && now_in(at, work.start)
                && helps_at(setup, known, now, day)
            {
                return due(event, at, work.start);
            }
        }
        let Ok(Field::Known(meters)) = known else {
            return None;
        };
        let mut short = meters
            .iter()
            .filter(|meter| meter.period == Field::Known(Period::Short));
        let Field::Known(reset) = short.next()?.reset_at else {
            return None;
        };
        let at_work = work.start.value() <= reset.value() && reset.value() < work.end.value();
        if at_work && now_in(reset.before(BEFORE_RESET), reset) {
            return due(Remind::Reset, reset, reset);
        }
        None
    }

    /// When the request was planned that did not go out.
    fn stopped(&self, pool: PoolId, day: Date) -> Option<UtcInstant> {
        let filter = Filter {
            from: Some(day.to_string()),
            until: Some(day.to_string()),
            ..Filter::default()
        };
        let (entries, _) = self.store(|store| store.activity(&filter, MANY)).ok()?;
        let last = entries
            .into_iter()
            .find(|e| e.pool == pool && e.task.is_none())?;
        use Outcome::{Blocked, Failed, Skipped};
        matches!(last.outcome, Blocked | Failed | Skipped).then_some(last.planned)
    }
}

pub(crate) fn name(provider: ProviderId) -> &'static str {
    match provider {
        ProviderId::Codex => "Codex",
        ProviderId::ClaudeCode => "Claude Code",
        ProviderId::OpenCode => "OpenCode",
    }
}

/// What the system shows without the user's choice for more.
fn private(event: Remind) -> &'static str {
    match event {
        Remind::Start => "It is time for your first message. Open the app for details.",
        Remind::Reset => "A usage limit resets soon. Open the app for details.",
        Remind::SignIn => "A CLI needs you to sign in again. Open the app for details.",
        Remind::Blocked => "A planned request did not start. Open the app for details.",
    }
}

fn detailed(event: Remind, provider: ProviderId, time: &str) -> String {
    let name = name(provider);
    match event {
        Remind::Start => format!("{name}: it is time for your first message, planned for {time}."),
        Remind::Reset => format!("{name}: a usage limit resets at {time}."),
        Remind::SignIn => format!("{name}: sign in again."),
        Remind::Blocked => format!("{name}: the request planned for {time} did not start."),
    }
}

fn instead(event: Remind) -> &'static str {
    match event {
        Remind::Start => "Send it yourself in the CLI. The app sends nothing.",
        Remind::Reset => "You don't need to do anything.",
        Remind::SignIn => "Sign in with the provider's CLI.",
        Remind::Blocked => "Activity says why. You can send the first message yourself.",
    }
}

#[derive(Default)]
struct Board {
    /// The last one of each subscription.
    notices: Vec<Notice>,
    numbers: u64,
    woken: bool,
    stopped: bool,
    cleaned: Option<Duration>,
}

pub struct Reminders {
    schedules: Arc<Schedules>,
    notifier: Arc<dyn Notifier>,
    /// Told without any content that the notices have changed.
    changed: Box<dyn Fn() + Send + Sync>,
    board: Mutex<Board>,
    woken: Condvar,
}

impl Reminders {
    pub fn new(
        schedules: Arc<Schedules>,
        notifier: Arc<dyn Notifier>,
        changed: impl Fn() + Send + Sync + 'static,
    ) -> Arc<Self> {
        Arc::new(Self {
            schedules,
            notifier,
            changed: Box::new(changed),
            board: Mutex::default(),
            woken: Condvar::new(),
        })
    }

    pub fn start(self: &Arc<Self>) -> std::io::Result<()> {
        let this = self.clone();
        let work = move || {
            while !locked(&this.board).stopped {
                this.tick();
                let idle = |board: &mut Board| !board.woken && !board.stopped;
                let waited = this
                    .woken
                    .wait_timeout_while(locked(&this.board), LOOK, idle);
                waited.unwrap_or_else(|e| e.into_inner()).0.woken = false;
            }
        };
        thread::Builder::new().spawn(work).map(drop)
    }

    pub fn wake(&self) {
        locked(&self.board).woken = true;
        self.woken.notify_all();
    }

    pub fn stop(&self) {
        locked(&self.board).stopped = true;
        self.woken.notify_all();
    }

    /// One look at the clock. The thread calls it, and tests do.
    pub fn tick(&self) {
        self.clean();
        let now = self.schedules.sources.clock.now();
        for due in self.schedules.due(now) {
            self.remind(due, now);
        }
        self.prune(now);
    }

    fn remind(&self, due: Due, now: UtcInstant) {
        let Some(at) = Moment::new(&due.zone, due.at) else {
            return;
        };
        let claimed = self.schedules.store(|store| {
            let details = store.reminding()?.details;
            let label = store.uses(due.pool)?.into_iter();
            let label = label
                .filter(|(provider, ..)| *provider == due.provider)
                .map(|(_, label, _)| label)
                .next();
            let claimed = store.claim_reminder(due.pool, due.event, due.day, now)?;
            Ok(claimed.then_some((details, label)))
        });
        // Another copy of the app was first, or nothing could be saved.
        let Ok(Some((details, label))) = claimed else {
            return;
        };
        let text = detailed(due.event, due.provider, &at.time);
        let body = if details { &text } else { private(due.event) };
        let handed = self.notifier.show(TITLE, body);
        let mut board = locked(&self.board);
        board.numbers += 1;
        let notice = Notice {
            number: board.numbers,
            event: due.event,
            provider: due.provider,
            label: label.unwrap_or(Field::Missing(Missing::NotReported)),
            zone: due.zone,
            at,
            text,
            instead: instead(due.event),
            handed,
            pool: due.pool,
            until: due.until,
        };
        board.notices.retain(|old| old.pool != due.pool);
        board.notices.push(notice);
        drop(board);
        (self.changed)();
    }

    fn prune(&self, now: UtcInstant) {
        let sources = self.schedules.sources.refresher.subscriptions();
        let out = |provider| {
            let mut sources = sources.subscriptions.iter();
            signed_out(sources.find(|source| source.provider == provider))
        };
        let mut board = locked(&self.board);
        let before = board.notices.len();
        board.notices.retain(|n| {
            now.value() < n.until.value() && (n.event != Remind::SignIn || out(n.provider))
        });
        let changed = board.notices.len() != before;
        drop(board);
        if changed {
            (self.changed)();
        }
    }

    /// Old history goes while the app runs, not only when it starts.
    fn clean(&self) {
        let timer = self.schedules.sources.clock.elapsed();
        let mut board = locked(&self.board);
        if (board.cleaned).is_some_and(|last| timer.saturating_sub(last) < CLEANUP) {
            return;
        }
        board.cleaned = Some(timer);
        drop(board);
        let now = self.schedules.sources.clock.now();
        self.schedules.expire(now);
    }

    pub fn notices(&self) -> Vec<Notice> {
        locked(&self.board).notices.clone()
    }

    pub fn dismiss(&self, number: u64) -> Vec<Notice> {
        let mut board = locked(&self.board);
        board.notices.retain(|notice| notice.number != number);
        board.notices.clone()
    }

    pub fn access(&self) -> Access {
        self.notifier.access()
    }

    /// Only after the user has switched a reminder on.
    pub fn ask(&self) {
        self.notifier.ask();
    }

    /// Shows one at once, so that the user can see whether they arrive.
    pub fn try_out(&self) -> bool {
        self.notifier
            .show(TITLE, "This is a test. Reminders look like this.")
    }

    pub fn choices(&self) -> Option<Choices> {
        let access = self.access();
        let read = |store: &mut mms_storage::Store| {
            Ok((store.reminding()?, store.preferences()?.retention_days))
        };
        let (Reminding { quiet, details }, retention_days) = self.schedules.store(read).ok()?;
        Some(Choices {
            quiet: quiet.map(|(start, end)| (clock(start), clock(end))),
            details,
            retention_days,
            access,
        })
    }

    /// False when the hours are not possible or nothing was saved.
    pub fn choose(&self, chosen: &Chosen) -> bool {
        let quiet = match &chosen.quiet {
            Some((start, end)) => match (minute(start), minute(end)) {
                (Some(start), Some(end)) if start != end => Some((start, end)),
                _ => return false,
            },
            None => None,
        };
        let details = chosen.details;
        let save =
            |store: &mut mms_storage::Store| store.set_reminding(Reminding { quiet, details });
        self.schedules.store(save).is_ok()
    }
}

impl Schedules {
    /// Deletes what is older than the user keeps, in small steps.
    fn expire(&self, now: UtcInstant) {
        while self
            .store(|store| store.cleanup(now))
            .is_ok_and(|removed| removed > 0)
        {}
    }

    pub fn keep_for(&self, days: u16) -> bool {
        let saved = self.store(|store| store.set_retention(days)).is_ok();
        if saved {
            self.expire(self.sources.clock.now());
        }
        saved
    }

    /// Readings and reasons of every CLI. Requests and claimed reminders stay,
    /// because they prevent a second one.
    pub fn clear(&self) -> bool {
        let all = [
            ProviderId::Codex,
            ProviderId::ClaudeCode,
            ProviderId::OpenCode,
        ];
        let clear = |store: &mut mms_storage::Store| {
            for provider in all {
                store.clear_history(provider)?;
            }
            Ok::<_, Error>(())
        };
        self.store(clear).is_ok()
    }
}
