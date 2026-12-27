//! What a schedule would do on the next workdays. It is worked out by the same
//! functions as a real start, from what the app has already read.
use crate::{Learning, Setup, form::clock};
use mms_domain::{Field, Meter, Period, UtcInstant};
use mms_scheduler::{
    Activity, Adjustment, Change, LocalTime, Prediction,
    decide::{Blocked, Explanation, Kind, Reason as Cause},
    local, workday, works_on,
};
use serde::Serialize;
use time::Date;

/// Workdays that a preview shows, without the days off between them.
const WORKDAYS: usize = 7;
/// How far it looks for them.
const FARTHEST: usize = 100;

/// A moment, and what the clock shows then in the schedule's time zone.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Moment {
    pub at: UtcInstant,
    pub date: String,
    pub time: String,
}

impl Moment {
    pub(crate) fn new(zone: &str, at: UtcInstant) -> Option<Self> {
        let shown = local(zone, at)?;
        Some(Self {
            at,
            date: shown.date().to_string(),
            time: clock(u16::from(shown.hour()) * 60 + u16::from(shown.minute())),
        })
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Stretch {
    pub activity: &'static str,
    pub from: Moment,
    pub until: Moment,
    pub seconds: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Timeline {
    pub stretches: Vec<Stretch>,
    pub wait_minutes: u64,
}

/// Both follow from the user's estimate. No provider reported them.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Estimate {
    pub regular: Timeline,
    pub scheduled: Timeline,
    pub saved_minutes: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Free {
    DayOff,
    Skipped,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Day {
    /// The local date on which work starts.
    pub date: String,
    /// Why no request is sent on this day, whatever the plan says.
    pub free: Option<Free>,
    /// Start and end of work. None when the clock skips all of it.
    pub hours: Option<(Moment, Moment)>,
    pub request: Option<Moment>,
    /// Whether the request reduces the waiting. The app skips it otherwise.
    pub helps: bool,
    /// Calculated, not reported.
    pub first_reset: Option<Moment>,
    pub estimate: Option<Estimate>,
    pub note: Option<Explanation>,
    pub adjustments: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Preview {
    pub days: Vec<Day>,
    /// Why no request can be planned at all.
    pub limits: Option<Explanation>,
    /// When the oldest limit was read that this is based on.
    pub read_at: Option<UtcInstant>,
    /// Of the period that runs now, as the provider reported it.
    pub reset: Option<Moment>,
    pub period_minutes: Option<u32>,
    pub check: Option<Check>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub learning: Option<Learning>,
}

/// What would stand in the way of a request if its time were now.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Check {
    /// The request that was looked at.
    pub request: Moment,
    pub permission: Option<Explanation>,
    /// The app looks again by itself.
    pub temporary: Vec<Explanation>,
    pub changeable: Vec<Explanation>,
    pub limitation: Vec<Explanation>,
    pub over: Vec<Explanation>,
}

impl Check {
    pub(crate) fn new(request: Moment, blocked: Option<&Blocked>) -> Self {
        let of = |kind| {
            let reasons = blocked.iter().flat_map(|blocked| &blocked.reasons);
            // That it is not time yet is clear.
            let shown = reasons.filter(|r| r.kind() == kind && **r != Cause::TooEarly);
            shown.map(|reason| reason.explain()).collect()
        };
        Self {
            request,
            permission: blocked.and_then(|b| b.permission).map(Cause::explain),
            temporary: of(Kind::Temporary),
            changeable: of(Kind::Changeable),
            limitation: of(Kind::Limitation),
            over: of(Kind::Over),
        }
    }
}

fn adjustment(zone: &str, change: &Adjustment) -> Option<String> {
    let what = match change.time {
        LocalTime::WorkStart => "The start of work",
        LocalTime::WorkEnd => "The end of work",
        LocalTime::BreakStart(_) => "The start of a break",
        LocalTime::BreakEnd(_) => "The end of a break",
        LocalTime::Request => "The early request",
    };
    let asked = clock(change.minute);
    Some(match change.change {
        Change::Skipped => {
            let used = Moment::new(zone, change.at)?.time;
            format!("{what}: the clock skips {asked} on this day, so {used} is used.")
        }
        Change::Repeated => {
            format!("{what}: the clock shows {asked} twice on this day. The first one is used.")
        }
    })
}

fn timeline(zone: &str, day: &Prediction) -> Option<Timeline> {
    let mut stretches: Vec<Stretch> = vec![];
    for part in &day.timeline {
        let activity = match part.activity {
            Activity::Working => "working",
            Activity::Waiting => "waiting",
            Activity::Break => "break",
        };
        let until = Moment::new(zone, part.until)?;
        let seconds = (part.until.value() - part.from.value()).whole_seconds();
        match stretches.last_mut() {
            // Work goes on across a reset.
            Some(last) if last.activity == activity => {
                last.until = until;
                last.seconds += seconds;
            }
            _ => stretches.push(Stretch {
                activity,
                from: Moment::new(zone, part.from)?,
                until,
                seconds,
            }),
        }
    }
    Some(Timeline {
        stretches,
        wait_minutes: day.wait.as_secs() / 60,
    })
}

const NO_BENEFIT: Explanation = Explanation {
    reason: "An early request would not reduce your waiting on this day.",
    instead: "The app sends nothing.",
};
const NO_BENEFIT_THEN: Explanation = Explanation {
    reason: "A request at this time would not reduce your waiting on this day.",
    instead: "The app skips it.",
};

/// The next workdays. `meters` is what is known about the pool, or why nothing
/// is known.
pub(crate) fn preview(
    setup: &Setup,
    skipped: Option<Date>,
    meters: Result<&Field<Vec<Meter>>, Explanation>,
    now: UtcInstant,
) -> Preview {
    let zone = &setup.schedule.zone;
    let mut preview = Preview {
        days: vec![],
        limits: meters.err(),
        read_at: None,
        reset: None,
        period_minutes: None,
        check: None,
        learning: None,
    };
    if let Ok(Field::Known(meters)) = meters {
        let seen = meters.iter().filter_map(|meter| match meter.observed_at {
            Field::Known(at) => Some(at),
            Field::Missing(_) => None,
        });
        preview.read_at = seen.min_by_key(|at| at.value());
        let short = |meter: &&Meter| meter.period == Field::Known(Period::Short);
        if let Some(meter) = meters.iter().find(short) {
            if let Field::Known(at) = meter.reset_at
                && at.value() > now.value()
            {
                preview.reset = Moment::new(zone, at);
            }
            if let Field::Known(seconds) = meter.duration_seconds {
                preview.period_minutes = Some(seconds.get() / 60);
            }
        }
    }
    let Some(today) = local(zone, now).map(|now| now.date()) else {
        return preview;
    };
    let dates = std::iter::successors(Some(today), |day| day.next_day());
    let dates = dates.take(FARTHEST);
    for date in dates.filter(|date| works_on(&setup.schedule, *date)) {
        if preview
            .days
            .iter()
            .filter(|day| day.free != Some(Free::DayOff))
            .count()
            == WORKDAYS
        {
            break;
        }
        let hours = workday(&setup.schedule, &setup.breaks, date);
        if hours
            .as_ref()
            .is_ok_and(|day| day.start.value() <= now.value())
        {
            continue;
        }
        let mut day = Day {
            date: date.to_string(),
            free: None,
            hours: None,
            request: None,
            helps: false,
            first_reset: None,
            estimate: None,
            note: None,
            adjustments: vec![],
        };
        let mut changes = vec![];
        match &hours {
            Ok(hours) => {
                day.hours = Moment::new(zone, hours.start).zip(Moment::new(zone, hours.end));
                changes.clone_from(&hours.adjustments);
            }
            Err(reason) => day.note = Some(reason.explain()),
        }
        if setup.days_off.contains(&date) {
            day.free = Some(Free::DayOff);
        } else if skipped == Some(date) {
            day.free = Some(Free::Skipped);
        }
        if let (Ok(_), Ok(meters)) = (&hours, meters)
            && day.free != Some(Free::DayOff)
        {
            match setup.plan(meters, now, date) {
                Ok(plan) => {
                    day.helps = crate::helps(&plan);
                    if let Some(found) = plan.suggestion {
                        day.request = Moment::new(zone, found.at);
                        day.first_reset = Moment::new(zone, found.first_reset.at());
                    }
                    day.note = match (day.helps, plan.suggestion) {
                        (true, _) => None,
                        (false, Some(_)) => Some(NO_BENEFIT_THEN),
                        (false, None) => Some(NO_BENEFIT),
                    };
                    day.estimate = plan.comparison.and_then(|days| {
                        let saved = days.baseline.wait.saturating_sub(days.planned.wait);
                        Some(Estimate {
                            regular: timeline(zone, &days.baseline)?,
                            scheduled: timeline(zone, &days.planned)?,
                            saved_minutes: saved.as_secs() / 60,
                        })
                    });
                    changes = plan.adjustments;
                }
                Err(reason) if reason.kind() == Kind::Limitation => {
                    preview.limits = Some(reason.explain());
                }
                Err(reason) => day.note = Some(reason.explain()),
            }
        }
        let texts = changes.iter().filter_map(|change| adjustment(zone, change));
        day.adjustments = texts.collect();
        preview.days.push(day);
    }
    preview
}
