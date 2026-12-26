//! Local clock times in the bundled IANA database, never the system's.
use crate::{Adjustment, Change, LocalTime, Reason};
use jiff::{
    ToSpan,
    civil::DateTime,
    tz::{AmbiguousOffset, TimeZone, TimeZoneDatabase},
};
use mms_domain::UtcInstant;
use time::{Date, OffsetDateTime, UtcOffset, format_description::well_known::Rfc3339};

pub struct Zone(TimeZone);

/// A local time that was found on the UTC line.
pub struct Found {
    pub unix: i64,
    change: Option<Change>,
}

impl Found {
    pub fn adjustment(&self, time: LocalTime, minute: u16) -> Result<Option<Adjustment>, Reason> {
        let Some(change) = self.change else {
            return Ok(None);
        };
        Ok(Some(Adjustment {
            time,
            minute,
            change,
            at: utc(self.unix)?,
        }))
    }
}

impl Zone {
    pub fn find(name: &str) -> Option<Self> {
        let zone = TimeZoneDatabase::bundled().get(name).ok()?;
        (!zone.is_unknown()).then_some(Self(zone))
    }

    /// `minute` counts from midnight on `date`, by the clock on the wall, and
    /// can lie on the next or the previous day.
    pub fn at(&self, date: Date, minute: i32) -> Result<Found, Reason> {
        self.search(date, minute).ok_or(Reason::DateOutOfRange)
    }

    fn search(&self, date: Date, minute: i32) -> Option<Found> {
        let (year, month) = (date.year().try_into().ok()?, u8::from(date.month()));
        let midnight = DateTime::new(year, month as i8, date.day() as i8, 0, 0, 0, 0).ok()?;
        let mut wanted = midnight.checked_add(minute.minutes()).ok()?;
        let mut change = None;
        loop {
            let found = self.0.to_ambiguous_timestamp(wanted);
            match found.offset() {
                AmbiguousOffset::Gap { .. } => {
                    change = Some(Change::Skipped);
                    wanted = wanted.checked_add(1.minute()).ok()?;
                    continue;
                }
                AmbiguousOffset::Fold { .. } => change = change.or(Some(Change::Repeated)),
                AmbiguousOffset::Unambiguous { .. } => {}
            }
            let unix = found.earlier().ok()?.as_second();
            return Some(Found { unix, change });
        }
    }
}

pub fn utc(unix: i64) -> Result<UtcInstant, Reason> {
    let text = OffsetDateTime::from_unix_timestamp(unix)
        .ok()
        .and_then(|at| at.format(&Rfc3339).ok());
    text.and_then(|text| text.try_into().ok())
        .ok_or(Reason::DateOutOfRange)
}

/// What the clock shows in `zone`, from the data that the planner uses. The
/// system or the webview may know other rules.
pub fn local(zone: &str, at: UtcInstant) -> Option<OffsetDateTime> {
    let Zone(zone) = Zone::find(zone)?;
    let at = at.value();
    let timestamp = jiff::Timestamp::from_second(at.unix_timestamp()).ok()?;
    let offset = UtcOffset::from_whole_seconds(zone.to_offset(timestamp).seconds()).ok()?;
    at.checked_to_offset(offset)
}

/// The usual spelling of an IANA name, if the bundled data has it.
pub fn find_zone(name: &str) -> Option<String> {
    let Zone(zone) = Zone::find(name)?;
    zone.iana_name().map(str::to_owned)
}

/// Every name that a schedule can use, in order.
pub fn zones() -> Vec<String> {
    let known = TimeZoneDatabase::bundled();
    let mut names: Vec<_> = known.available().map(|name| name.to_string()).collect();
    names.retain(|name| find_zone(name).is_some());
    names.sort_unstable();
    names
}
