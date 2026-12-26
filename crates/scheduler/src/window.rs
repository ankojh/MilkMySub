//! What the provider reported about the short window.
use crate::{Length, ObservedReset, Reason};
use mms_domain::{Field, Meter, Period, Rule, UtcInstant, Window};
use std::time::Duration;

const DAY: u32 = 24 * 60 * 60;

/// The length of the short window, and the reset that a request has to wait
/// for. Nothing is filled in: a missing length is a reason, never five hours.
pub fn find(
    meters: &Field<Vec<Meter>>,
    now: UtcInstant,
) -> Result<(Length, Option<ObservedReset>), Reason> {
    let Field::Known(meters) = meters else {
        return Err(Reason::NoLimitsReported);
    };
    let known = |meter: &Meter| match (&meter.period, &meter.duration_seconds) {
        // Longer than a day, but not a week or a month.
        (Field::Known(Period::Other), Field::Known(length)) => length.get() >= DAY,
        (Field::Known(period), _) => *period != Period::Other,
        (Field::Missing(_), _) => false,
    };
    if !meters.iter().all(known) {
        return Err(Reason::UnknownPeriod);
    }
    let mut short = meters
        .iter()
        .filter(|meter| meter.period == Field::Known(Period::Short));
    let meter = short.next().ok_or(Reason::NoShortWindow)?;
    if short.next().is_some() {
        return Err(Reason::SeveralShortWindows);
    }
    match meter.rule {
        Field::Known(Rule::FirstUse) => {}
        Field::Known(Rule::Fixed | Rule::Rolling) => return Err(Reason::UnsupportedRule),
        Field::Known(Rule::Unknown) | Field::Missing(_) => return Err(Reason::UnknownRule),
    }
    let length = match meter.duration_seconds {
        Field::Known(seconds) if seconds.get() < DAY => seconds,
        // A short window of a day or more contradicts itself.
        _ => return Err(Reason::UnknownLength),
    };
    Ok((length, reset(meter, length, now)?))
}

fn reset(meter: &Meter, length: Length, now: UtcInstant) -> Result<Option<ObservedReset>, Reason> {
    if meter.has_inactive_evidence() {
        return Ok(None);
    }
    let ahead = |at: UtcInstant| at.value() > now.value();
    match (&meter.reset_at, meter.window()) {
        // Counts also when the provider does not say that the window runs.
        (Field::Known(at), _) => Ok(ahead(*at).then_some(ObservedReset(*at))),
        (Field::Missing(_), Window::Active | Window::Exhausted) => {
            // A window that ran then is over one length later.
            let length = Duration::from_secs(length.get().into());
            match meter.observed_at {
                Field::Known(seen) if !ahead(seen.after(length)) => Ok(None),
                _ => Err(Reason::UnknownReset),
            }
        }
        (Field::Missing(_), Window::Inactive | Window::Unknown) => Ok(None),
    }
}
