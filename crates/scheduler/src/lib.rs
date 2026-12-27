//! Suggests when to send the first request of a workday.
//!
//! Pure calculation: no clock, storage, provider or UI. The same input gives
//! the same result on every OS, because the time zone data is bundled.
//!
//! A [`Plan`] is a suggestion and never permission to send. It names no
//! account and no message, and nothing in it can start a request. Whether a
//! planned start may go out is for [`decide`], right before it.
mod day;
pub mod decide;
pub mod estimates;
mod explain;
pub mod queue;
mod window;
mod zone;

use mms_domain::{Field, Meter, Schedule, UtcInstant};
use std::{
    num::{NonZeroU16, NonZeroU32},
    time::Duration,
};
use time::Date;
use zone::Zone;

pub use zone::{find_zone, local, zones};

/// Steps between the early starts that are compared.
const STEP: i64 = 15 * 60;
const DAY_MINUTES: u16 = 24 * 60;

/// Local clock minutes. A break belongs to the shift it lies in, also after
/// midnight.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Break {
    pub start_minute: u16,
    pub end_minute: u16,
}

/// Minutes of work until one allowance is used up. This is what the user told
/// us. It is never read from a provider.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ActiveMinutes(pub NonZeroU16);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Start {
    /// The start with the least waiting. Needs the user's [`ActiveMinutes`].
    Automatic,
    /// The last time the local clock shows this minute before work, or as it
    /// starts. That can be on the previous day.
    Manual { minute: u16 },
    /// At [`Input::now`], to see whether a late start still helps.
    Now,
}

#[derive(Clone, Copy, Debug)]
pub struct Input<'a> {
    pub schedule: &'a Schedule,
    pub breaks: &'a [Break],
    pub start: Start,
    pub active_minutes: Option<ActiveMinutes>,
    /// What the provider reported about one pool.
    pub meters: &'a Field<Vec<Meter>>,
    pub now: UtcInstant,
}

/// Why there is no plan.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Reason {
    InvalidShift,
    InvalidBreaks,
    /// The chosen time is not a minute of the day.
    InvalidTime,
    UnknownZone,
    DateOutOfRange,
    NotAWorkday,
    /// The clock skips the whole shift on this day.
    NoWorkTime,
    /// The provider reported nothing about its limits.
    NoLimitsReported,
    /// Only longer limits, such as a weekly one, or none at all.
    NoShortWindow,
    /// Some limit does not say what period it has.
    UnknownPeriod,
    /// More than one short limit in the pool.
    SeveralShortWindows,
    UnknownRule,
    /// The window does not start with the first request.
    UnsupportedRule,
    UnknownLength,
    /// A window runs, and the provider did not say until when.
    UnknownReset,
    /// The provider reported a reset that comes too late. A request before it
    /// cannot move it.
    ResetAhead(ObservedReset),
    /// The automatic start needs the user's [`ActiveMinutes`].
    NoActiveMinutes,
    WorkHasStarted,
    /// The chosen time is over.
    TimeHasPassed,
    /// The first window would end before work starts, or right then.
    LeadTooLong,
    /// A window from the previous shift could still run at the chosen time.
    PreviousShift,
}

/// A reset that the provider reported.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ObservedReset(UtcInstant);

impl ObservedReset {
    pub fn at(self) -> UtcInstant {
        self.0
    }
}

/// A reset that was only calculated. No provider has confirmed it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PredictedReset(UtcInstant);

impl PredictedReset {
    pub fn at(self) -> UtcInstant {
        self.0
    }
}

#[derive(Clone, Debug, PartialEq)]
#[must_use]
pub struct Plan {
    /// The local date on which work starts.
    pub work_date: Date,
    pub work_start: UtcInstant,
    pub work_end: UtcInstant,
    /// At most one. None when an early request would not reduce the waiting.
    pub suggestion: Option<Suggestion>,
    /// None when the user gave no [`ActiveMinutes`].
    pub comparison: Option<Comparison>,
    /// Times that the local clock skips or shows twice on this day.
    pub adjustments: Vec<Adjustment>,
    pub assumptions: &'static [Assumption],
}

/// Not permission to send. That is decided separately, right before a start.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Suggestion {
    pub at: UtcInstant,
    pub first_reset: PredictedReset,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Comparison {
    /// The day without an early request.
    pub baseline: Prediction,
    /// The day with the suggestion. The same as `baseline` without one.
    pub planned: Prediction,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Prediction {
    /// From the start to the end of work, without gaps. A reset also ends a
    /// stretch.
    pub timeline: Vec<Stretch>,
    /// Resets before the end of work.
    pub resets: Vec<PredictedReset>,
    /// Work time without allowance.
    pub wait: Duration,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stretch {
    pub activity: Activity,
    pub from: UtcInstant,
    pub until: UtcInstant,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Activity {
    Working,
    Waiting,
    Break,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Adjustment {
    pub time: LocalTime,
    /// The local clock minute that was asked for.
    pub minute: u16,
    pub change: Change,
    /// What is used instead.
    pub at: UtcInstant,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LocalTime {
    WorkStart,
    WorkEnd,
    /// Index into [`Input::breaks`].
    BreakStart(usize),
    BreakEnd(usize),
    Request,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Change {
    /// The clock skips this minute. The next one that exists is used.
    Skipped,
    /// The clock shows this minute twice. The first one is used.
    Repeated,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Assumption {
    /// Nothing else uses this allowance before work. A reported reset is
    /// respected.
    NoOtherUse,
    /// The first request takes almost nothing from the allowance.
    SmallFirstRequest,
    /// Longer limits, such as a weekly one, leave enough. A new short window
    /// does not refill them.
    LongerLimitsLeaveEnough,
    /// Work uses the allowance steadily, breaks use nothing, and each window
    /// lasts for the user's [`ActiveMinutes`].
    SteadyUse,
    /// Work goes on right after a reset, which starts the next window.
    WorkResumesAtReset,
}

const ALWAYS: &[Assumption] = &[
    Assumption::NoOtherUse,
    Assumption::SmallFirstRequest,
    Assumption::LongerLimitsLeaveEnough,
];
const WITH_ESTIMATE: &[Assumption] = &[
    Assumption::NoOtherUse,
    Assumption::SmallFirstRequest,
    Assumption::LongerLimitsLeaveEnough,
    Assumption::SteadyUse,
    Assumption::WorkResumesAtReset,
];

/// The hours of one shift, whatever the provider reports.
#[derive(Clone, Debug, PartialEq)]
pub struct Workday {
    pub start: UtcInstant,
    pub end: UtcInstant,
    pub adjustments: Vec<Adjustment>,
}

/// Also checks hours and breaks. The weekday is not looked at.
pub fn workday(schedule: &Schedule, breaks: &[Break], date: Date) -> Result<Workday, Reason> {
    let zone = Zone::find(&schedule.zone).ok_or(Reason::UnknownZone)?;
    let shift = day::shift(schedule, breaks, &zone, date)?;
    if shift.start == shift.end {
        return Err(Reason::NoWorkTime);
    }
    Ok(Workday {
        start: zone::utc(shift.start)?,
        end: zone::utc(shift.end)?,
        adjustments: shift.adjustments,
    })
}

pub use day::works_on;

/// When the chosen `minute` comes for this workday. Unlike [`plan`] it needs no
/// limits, so it says nothing about whether a request helps then.
pub fn chosen(schedule: &Schedule, date: Date, minute: u16) -> Result<UtcInstant, Reason> {
    let zone = Zone::find(&schedule.zone).ok_or(Reason::UnknownZone)?;
    zone::utc(day::request(schedule, &zone, date, minute)?.unix)
}

/// The end of the quiet hours that `now` lies in. They repeat each day by the
/// clock in `zone`, and an end that is not after the start is on the next day.
pub fn quiet_until(
    zone: &str,
    (start, end): (u16, u16),
    now: UtcInstant,
) -> Result<Option<UtcInstant>, Reason> {
    if start >= DAY_MINUTES || end >= DAY_MINUTES || start == end {
        return Err(Reason::InvalidTime);
    }
    let today = local(zone, now).ok_or(Reason::UnknownZone)?.date();
    let zone = Zone::find(zone).ok_or(Reason::UnknownZone)?;
    let length = (end + DAY_MINUTES - start) % DAY_MINUTES;
    for date in [today.previous_day(), Some(today)].into_iter().flatten() {
        let from = zone.at(date, start.into())?.unix;
        let until = zone.at(date, i32::from(start) + i32::from(length))?.unix;
        let at = now.value().unix_timestamp();
        if from <= at && at < until {
            return zone::utc(until).map(Some);
        }
    }
    Ok(None)
}

/// Plans the shift that starts on `work_date`, a local date.
pub fn plan(input: &Input<'_>, work_date: Date) -> Result<Plan, Reason> {
    let zone = Zone::find(&input.schedule.zone).ok_or(Reason::UnknownZone)?;
    let shift = day::shift(input.schedule, input.breaks, &zone, work_date)?;
    if !day::works_on(input.schedule, work_date) {
        return Err(Reason::NotAWorkday);
    }
    if shift.start == shift.end {
        return Err(Reason::NoWorkTime);
    }
    let (window, reset) = window::find(input.meters, input.now)?;
    let length = i64::from(window.get());

    let now = input.now.value();
    // A started second is over.
    let now = now.unix_timestamp() + i64::from(now.nanosecond() > 0);
    if now > shift.start {
        return Err(Reason::WorkHasStarted);
    }
    let running_until = reset.map(|reset| {
        let at = reset.0.value();
        (at.unix_timestamp() + i64::from(at.nanosecond() > 0), reset)
    });
    if let Some((until, reset)) = running_until
        && until > shift.start
    {
        return Err(Reason::ResetAhead(reset));
    }
    // A window from the shift before lasts at most until here.
    let clear = match work_date.previous_day() {
        Some(before) if day::works_on(input.schedule, before) => {
            day::shift(input.schedule, &[], &zone, before)?.end + length
        }
        _ => i64::MIN,
    };

    let predict = |request, active: ActiveMinutes| {
        let active = i64::from(active.0.get()) * 60;
        day::simulate(&shift, length, active, request)
    };
    let mut adjustments = shift.adjustments.clone();
    let (request, days) = match (input.start, input.active_minutes) {
        (Start::Automatic, None) => return Err(Reason::NoActiveMinutes),
        (Start::Automatic, Some(active)) => {
            let earliest = running_until
                .map_or(now, |(until, _)| until.max(now))
                .max(clear);
            let baseline = predict(None, active);
            let mut best = (None, baseline.clone());
            // From the latest to the earliest, so that a tie keeps the latest.
            let starts = (1..)
                .map(|step| shift.start - step * STEP)
                .take_while(|at| shift.start - at < length && *at >= earliest);
            for at in starts {
                let day = predict(Some(at), active);
                if day.wait < best.1.wait {
                    best = (Some(at), day);
                }
            }
            (best.0, Some((baseline, best.1)))
        }
        (Start::Manual { .. } | Start::Now, active) => {
            let at = if let Start::Manual { minute } = input.start {
                let at = day::request(input.schedule, &zone, work_date, minute)?;
                adjustments.extend(at.adjustment(LocalTime::Request, minute)?);
                at.unix
            } else {
                now
            };
            if shift.start - at >= length {
                return Err(Reason::LeadTooLong);
            }
            if at < now {
                return Err(Reason::TimeHasPassed);
            }
            if let Some((until, reset)) = running_until
                && until > at
            {
                return Err(Reason::ResetAhead(reset));
            }
            if at < clear {
                return Err(Reason::PreviousShift);
            }
            let days = active.map(|active| (predict(None, active), predict(Some(at), active)));
            (Some(at), days)
        }
    };

    Ok(Plan {
        work_date,
        work_start: zone::utc(shift.start)?,
        work_end: zone::utc(shift.end)?,
        suggestion: match request {
            Some(at) => Some(Suggestion {
                at: zone::utc(at)?,
                first_reset: PredictedReset(zone::utc(at + length)?),
            }),
            None => None,
        },
        assumptions: match days {
            Some(_) => WITH_ESTIMATE,
            None => ALWAYS,
        },
        comparison: match days {
            Some((baseline, planned)) => Some(Comparison {
                baseline: baseline.publish()?,
                planned: planned.publish()?,
            }),
            None => None,
        },
        adjustments,
    })
}

/// The length of a short window, in seconds.
type Length = NonZeroU32;
