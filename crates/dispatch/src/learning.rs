//! A one-time comparison for the schedule editor. No result is cached.
use crate::{Moment, Preview, Schedules, Setup, form::DAY};
use mms_domain::{Field, Freshness, Meter, Period, Rule, Snapshot, UtcInstant, Window};
use mms_scheduler::{
    Input,
    estimates::{compare, session},
};
use serde::Serialize;
use std::collections::{BTreeMap, btree_map::Entry};
use time::Date;

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Learning {
    pub sessions: usize,
    pub excluded: usize,
    pub dates: Option<(String, String)>,
    pub spread: Option<(u16, u16)>,
    pub recommendation: Option<Recommendation>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Recommendation {
    pub request: Moment,
    pub minutes: u16,
    pub saved: i64,
    pub range: (i64, i64),
}

impl Schedules {
    pub(crate) fn learning(
        &self,
        setup: &Setup,
        snapshot: &Snapshot,
        meters: &Field<Vec<Meter>>,
        now: UtcInstant,
        preview: &Preview,
    ) -> Option<Learning> {
        let day = preview.days.iter().find(|day| day.free.is_none())?;
        let date = Date::parse(&day.date, DAY).ok()?;
        let Field::Known(all) = meters else {
            return None;
        };
        let mut short = all
            .iter()
            .filter(|m| m.period == Field::Known(Period::Short));
        let current = short.next()?;
        if short.next().is_some()
            || current.rule != Field::Known(Rule::FirstUse)
            || current.freshness != Freshness::Fresh
            || !matches!(current.scope, Field::Known(_))
            || !matches!(current.duration_seconds, Field::Known(_))
        {
            return None;
        }
        let history = self
            .store(|store| store.learning_history(snapshot, setup.pool, now))
            .ok()?;
        let input = setup.input(meters, now);
        // The grace period applies to planning, not to the age of readings.
        let observed = Input { now, ..input };
        let mut evidence = Learning::default();
        // Use at most one full session per workday. A busy day cannot
        // outweigh a week of ordinary days.
        let mut days = BTreeMap::new();
        for group in history.samples.chunk_by(|a, b| a.reset_at == b.reset_at) {
            if group.iter().all(|meter| meter.window() == Window::Inactive) {
                continue;
            }
            if let Some((workday, minutes)) =
                session(&observed, current, group, &history.dispatches)
                && workday < date
                && !setup.days_off.contains(&workday)
                && let Entry::Vacant(entry) = days.entry(workday)
            {
                entry.insert(minutes);
            } else {
                evidence.excluded += 1;
            }
        }
        evidence.sessions = days.len();
        evidence.dates = days
            .keys()
            .next()
            .zip(days.keys().next_back())
            .map(|(first, last)| (first.to_string(), last.to_string()));
        let mut durations: Vec<_> = days.into_values().collect();
        evidence.spread = durations
            .iter()
            .min()
            .copied()
            .zip(durations.iter().max().copied());
        let start = day
            .request
            .as_ref()
            .filter(|_| day.helps)
            .map(|request| request.at);
        if let Some(best) = compare(&input, date, start, &mut durations) {
            evidence.recommendation = Some(Recommendation {
                request: Moment::new(&setup.schedule.zone, best.at)?,
                minutes: best.minutes,
                saved: best.saved,
                range: best.range,
            });
        }
        Some(evidence)
    }
}
