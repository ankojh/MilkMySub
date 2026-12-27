//! Local evidence for a preview. Never an input to the dispatch loop.
use super::*;
use mms_domain::{Freshness, Period, Rule, Usage, Window};
use time::Duration as Span;

// Allow one five-minute refresh plus a minute of clock and polling variation.
const GAP: Span = Span::minutes(6);

fn used(meter: &Meter) -> Option<f64> {
    let Field::Known(reading) = &meter.reading else {
        return None;
    };
    match &reading.usage {
        Usage::Percentage { used, .. } => Some(used.value()),
        Usage::Native { units, .. } => {
            let Field::Known(limit) = units.limit else {
                return None;
            };
            (limit.value() > 0.0).then(|| units.used.value() / limit.value() * 100.0)
        }
    }
}

/// One continuous run, in observation order, up to the first explicit
/// exhaustion. A reset identifies a first-use period, not activity within it.
pub fn session(
    input: &Input<'_>,
    current: &Meter,
    samples: &[Meter],
    dispatches: &[UtcInstant],
) -> Option<(Date, u16)> {
    let Field::Known(reset) = samples.first()?.reset_at else {
        return None;
    };
    let Field::Known(length) = current.duration_seconds else {
        return None;
    };
    let began = reset
        .value()
        .checked_sub(Span::seconds(length.get().into()))?;
    let Field::Known(first) = samples[0].observed_at else {
        return None;
    };
    if !(Span::ZERO..=GAP).contains(&(first.value() - began)) {
        return None;
    }
    let mut previous = None;
    for (index, meter) in samples.iter().enumerate() {
        let Field::Known(at) = meter.observed_at else {
            return None;
        };
        if meter.id != current.id
            || meter.period != Field::Known(Period::Short)
            || meter.scope != current.scope
            || !matches!(meter.scope, Field::Known(_))
            || meter.rule != Field::Known(Rule::FirstUse)
            || meter.duration_seconds != current.duration_seconds
            || meter.reset_at != Field::Known(reset)
            || meter.freshness != Freshness::Fresh
            || at.value() >= reset.value()
            || at.value() > input.now.value()
        {
            return None;
        }
        let percent = used(meter)?;
        if let Some((last, before)) = previous {
            let gap = at.value() - last;
            // A flat, falling or barely moving counter cannot fill a gap.
            if gap <= Span::ZERO || gap > GAP || percent - before <= 1.0 {
                return None;
            }
        } else if percent > 5.0 {
            return None;
        }
        match meter.window() {
            Window::Active if percent < 100.0 => previous = Some((at.value(), percent)),
            Window::Exhausted if percent >= 100.0 && index >= 3 => {
                // The ledger records dispatch before the provider sees it.
                let earliest = began.saturating_sub(Span::minutes(1));
                if dispatches
                    .iter()
                    .any(|sent| (earliest..=at.value()).contains(&sent.value()))
                {
                    return None;
                }
                let date = shift_date(input, first, at)?;
                // Never count the unobserved time before the first sample.
                let minutes = (at.value() - first.value()).whole_minutes();
                return (1..=1440)
                    .contains(&minutes)
                    .then_some((date, minutes as u16));
            }
            _ => return None,
        }
    }
    None
}

fn shift_date(input: &Input<'_>, first: UtcInstant, last: UtcInstant) -> Option<Date> {
    let schedule = input.schedule;
    let zone = Zone::find(&schedule.zone)?;
    let today = local(&schedule.zone, first)?.date();
    let from = first.value().unix_timestamp();
    let until = last.value().unix_timestamp();
    // The start of an overnight shift can be on the previous local date.
    for date in [Some(today), today.previous_day()].into_iter().flatten() {
        let shift = day::shift(schedule, input.breaks, &zone, date).ok()?;
        if works_on(schedule, date)
            && from >= shift.start
            && until <= shift.end
            && !shift.breaks.iter().any(|&(a, b)| from < b && until > a)
        {
            return Some(date);
        }
    }
    None
}

pub struct Savings {
    pub at: UtcInstant,
    pub minutes: u16,
    pub saved: i64,
    pub range: (i64, i64),
}

/// Pick a time at the median. Replay both fixed starts with the *same*
/// durations. Comparing two previews with different use rates would credit
/// the new start for a change in the amount of work.
pub fn compare(
    input: &Input<'_>,
    date: Date,
    current: Option<UtcInstant>,
    minutes: &mut [u16],
) -> Option<Savings> {
    if minutes.len() < 5 {
        return None;
    }
    minutes.sort_unstable();
    let median = minutes[(minutes.len() - 1) / 2].midpoint(minutes[minutes.len() / 2]);
    let proposed = Input {
        start: Start::Automatic,
        active_minutes: Some(ActiveMinutes(NonZeroU16::new(median)?)),
        ..*input
    };
    let at = plan(&proposed, date).ok()?.suggestion?.at;
    let current = current.map(|start| start.value().unix_timestamp());
    let zone = Zone::find(&input.schedule.zone)?;
    let shift = day::shift(input.schedule, input.breaks, &zone, date).ok()?;
    let length = i64::from(window::find(input.meters, input.now).ok()?.0.get());
    let saving = |minutes: u16| {
        let wait = |start| day::simulate(&shift, length, i64::from(minutes) * 60, start).wait;
        (wait(current) - wait(Some(at.value().unix_timestamp()))) / 60
    };
    let saved = saving(median);
    if saved <= 0 {
        return None;
    }
    let mut range = (saved, saved);
    for &duration in minutes.iter() {
        let difference = saving(duration);
        range = (range.0.min(difference), range.1.max(difference));
    }
    Some(Savings {
        at,
        minutes: median,
        saved,
        range,
    })
}
