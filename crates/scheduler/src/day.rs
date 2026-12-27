//! One shift on the UTC line, in Unix seconds, and what happens during it.
use crate::{
    Activity, Adjustment, Break, DAY_MINUTES, LocalTime, PredictedReset, Prediction, Reason,
    Stretch,
    zone::{Found, Zone, utc},
};
use mms_domain::Schedule;
use std::time::Duration;
use time::Date;

pub struct Shift {
    pub start: i64,
    pub end: i64,
    /// In order, without overlaps.
    pub breaks: Vec<(i64, i64)>,
    pub adjustments: Vec<Adjustment>,
}

pub fn works_on(schedule: &Schedule, date: Date) -> bool {
    schedule.weekdays >> date.weekday().number_days_from_monday() & 1 == 1
}

/// Minutes from the start of work until the clock shows `minute`.
fn into(schedule: &Schedule, minute: u16) -> u16 {
    (minute + DAY_MINUTES - schedule.start_minute) % DAY_MINUTES
}

/// An end that is not after the start lies on the next day.
pub fn shift(
    schedule: &Schedule,
    breaks: &[Break],
    zone: &Zone,
    date: Date,
) -> Result<Shift, Reason> {
    let start = schedule.start_minute;
    if start >= DAY_MINUTES
        || schedule.end_minute >= DAY_MINUTES
        || schedule.end_minute == start
        || schedule.weekdays > 0b111_1111
    {
        return Err(Reason::InvalidShift);
    }
    let length = into(schedule, schedule.end_minute);
    let mut spans = Vec::new();
    for (index, pause) in breaks.iter().enumerate() {
        if pause.start_minute >= DAY_MINUTES || pause.end_minute >= DAY_MINUTES {
            return Err(Reason::InvalidBreaks);
        }
        let from = into(schedule, pause.start_minute);
        let until = into(schedule, pause.end_minute);
        if from >= until || until > length {
            return Err(Reason::InvalidBreaks);
        }
        spans.push((from, until, index));
    }
    spans.sort_unstable();
    if spans.windows(2).any(|pair| pair[1].0 < pair[0].1) {
        return Err(Reason::InvalidBreaks);
    }

    let mut adjustments = Vec::new();
    let mut find = |time, after: u16| {
        let minute = start + after;
        let found = zone.at(date, minute.into())?;
        adjustments.extend(found.adjustment(time, minute % DAY_MINUTES)?);
        Ok(found.unix)
    };
    let from = find(LocalTime::WorkStart, 0)?;
    let breaks = spans
        .into_iter()
        .map(|(from, until, index)| {
            Ok((
                find(LocalTime::BreakStart(index), from)?,
                find(LocalTime::BreakEnd(index), until)?,
            ))
        })
        .collect::<Result<_, _>>()?;
    let end = find(LocalTime::WorkEnd, length)?;
    Ok(Shift {
        start: from,
        end,
        breaks,
        adjustments,
    })
}

/// The last `minute` on the clock that is not after the start of work.
pub fn request(schedule: &Schedule, zone: &Zone, date: Date, minute: u16) -> Result<Found, Reason> {
    if minute >= DAY_MINUTES {
        return Err(Reason::InvalidTime);
    }
    let day_before = minute > schedule.start_minute;
    let shifted = i32::from(minute) - i32::from(day_before) * i32::from(DAY_MINUTES);
    zone.at(date, shifted)
}

#[derive(Clone)]
pub struct Simulated {
    timeline: Vec<(Activity, i64, i64)>,
    resets: Vec<i64>,
    pub wait: i64,
}

impl Simulated {
    pub fn publish(self) -> Result<Prediction, Reason> {
        let stretch = |(activity, from, until)| {
            Ok(Stretch {
                activity,
                from: utc(from)?,
                until: utc(until)?,
            })
        };
        let reset = |at| Ok(PredictedReset(utc(at)?));
        Ok(Prediction {
            timeline: self
                .timeline
                .into_iter()
                .map(stretch)
                .collect::<Result<_, _>>()?,
            resets: self
                .resets
                .into_iter()
                .map(reset)
                .collect::<Result<_, _>>()?,
            wait: Duration::from_secs(self.wait.unsigned_abs()),
        })
    }
}

/// Work until the allowance is empty, then wait for the reset. A window starts
/// with `request`, and after that only with the first work once it is over.
pub fn simulate(shift: &Shift, length: i64, active: i64, request: Option<i64>) -> Simulated {
    let mut day = Simulated {
        timeline: Vec::new(),
        resets: Vec::new(),
        wait: 0,
    };
    let mut left = active;
    let mut reset = request.map(|at| at + length);
    day.resets.extend(reset);

    let mut at = shift.start;
    let work_ends = [(shift.end, shift.end)];
    for &(break_start, break_end) in shift.breaks.iter().chain(&work_ends) {
        while at < break_start {
            let ends = match reset {
                Some(ends) if at < ends => ends,
                _ => {
                    left = active;
                    day.resets.push(at + length);
                    *reset.insert(at + length)
                }
            };
            let from = at;
            if left > 0 {
                at = break_start.min(ends).min(from + left);
                left -= at - from;
                day.timeline.push((Activity::Working, from, at));
            } else {
                at = break_start.min(ends);
                day.wait += at - from;
                day.timeline.push((Activity::Waiting, from, at));
            }
        }
        if break_start < break_end {
            day.timeline.push((Activity::Break, break_start, break_end));
        }
        at = break_end;
    }
    day.resets.retain(|reset| *reset < shift.end);
    day
}
