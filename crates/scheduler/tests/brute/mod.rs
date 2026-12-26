//! A slow and simple answer, minute by minute, that shares nothing with the
//! planner. Times are minutes since 1970 in UTC.
use jiff::{Timestamp, civil, tz::TimeZoneDatabase};
use time::Date;

/// What the clock on the wall shows in each minute around one day, as minutes
/// from that day's midnight.
pub struct Wall {
    first: i64,
    shown: Vec<i64>,
}

impl Wall {
    pub fn new(zone: &str, date: Date) -> Self {
        let zone = TimeZoneDatabase::bundled().get(zone).unwrap();
        let first = date.midnight().assume_utc().unix_timestamp() / 60 - 24 * 60;
        let midnight = first + 24 * 60;
        let shown = (first..first + 4 * 24 * 60).map(|at| {
            let civil = zone.to_datetime(Timestamp::from_second(at * 60).unwrap());
            let epoch = civil::date(1970, 1, 1).at(0, 0, 0, 0);
            let since = civil.duration_since(epoch).as_secs() / 60;
            since - midnight
        });
        Self {
            first,
            shown: shown.collect(),
        }
    }

    /// The first minute at which the wall shows `wanted` or later. This covers
    /// a skipped time and takes the first of a repeated one.
    fn find(&self, wanted: u16) -> i64 {
        let index = self.shown.iter().position(|shown| *shown >= wanted.into());
        self.first + index.unwrap() as i64
    }
}

pub struct Best {
    pub request: Option<i64>,
    pub wait: u64,
    pub baseline: u64,
}

/// `breaks` count from the start of work. None when no work time exists.
pub fn best(
    wall: &Wall,
    start: u16,
    length: u16,
    breaks: &[(u16, u16)],
    window: u32,
    active: u16,
) -> Option<Best> {
    let (from, until) = (wall.find(start), wall.find(start + length));
    let breaks: Vec<_> = breaks
        .iter()
        .map(|(a, b)| wall.find(start + a)..wall.find(start + b))
        .collect();
    let works = |minute| {
        (from..until).contains(&minute) && !breaks.iter().any(|pause| pause.contains(&minute))
    };
    let wait = |request: Option<i64>| {
        let (mut started, mut used, mut waited) = (None, 0, 0);
        for minute in from - i64::from(window)..until {
            if started.is_some_and(|at| minute == at + i64::from(window)) {
                started = None;
            }
            if started.is_none() && (request == Some(minute) || works(minute)) {
                (started, used) = (Some(minute), 0);
            }
            if works(minute) {
                if used < active {
                    used += 1;
                } else {
                    waited += 1;
                }
            }
        }
        waited
    };
    let baseline = wait(None);
    let mut best = Best {
        request: None,
        wait: baseline,
        baseline,
    };
    // Every early start, and only then the choice.
    let all: Vec<_> = (1..i64::from(window))
        .filter(|lead| lead % 15 == 0)
        .map(|lead| (wait(Some(from - lead)), from - lead))
        .collect();
    let least = all.iter().map(|(wait, _)| *wait).min().unwrap();
    if least < baseline {
        let latest = all.iter().filter(|(wait, _)| *wait == least);
        best.request = latest.map(|(_, at)| *at).max();
        best.wait = least;
    }
    (from < until).then_some(best)
}
