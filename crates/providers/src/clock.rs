use mms_domain::{
    UtcInstant,
    adapter::{MonotonicTimer, WallClock},
};
use std::{
    sync::LazyLock,
    time::{Duration, Instant},
};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

/// The computer's own clock.
pub struct SystemClock;

impl WallClock for SystemClock {
    fn now(&self) -> UtcInstant {
        utc(OffsetDateTime::now_utc()).expect("a year of four digits")
    }
}

impl MonotonicTimer for SystemClock {
    fn elapsed(&self) -> Duration {
        static ORIGIN: LazyLock<Instant> = LazyLock::new(Instant::now);
        ORIGIN.elapsed()
    }
}

pub(crate) fn utc(at: OffsetDateTime) -> Option<UtcInstant> {
    UtcInstant::try_from(at.format(&Rfc3339).ok()?).ok()
}
