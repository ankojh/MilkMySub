use mms_domain::*;
use mms_scheduler::*;
use serde_json::{Value, from_value};
use std::{
    num::{NonZeroU16, NonZeroU32},
    time::Duration,
};
use time::{Date, format_description::well_known::Rfc3339, macros::date};

mod brute;

const HOUR: u16 = 60;
const WEEKDAYS: u8 = 0b1_1111;
const DAILY: u8 = 0b111_1111;
/// A Monday.
const DAY: Date = date!(2026 - 03 - 02);

fn utc(text: &str) -> UtcInstant {
    text.to_owned().try_into().unwrap()
}

fn text(at: UtcInstant) -> String {
    at.into()
}

fn minutes(n: u64) -> Duration {
    Duration::from_secs(n * 60)
}

/// The meters of a synthetic pool, the short one first.
fn reported() -> Vec<Meter> {
    let mut all: Value =
        serde_json::from_str(include_str!("../../../fixtures/snapshots-v1.json")).unwrap();
    let snapshot: Snapshot = from_value(all["multi_pool"].take()).unwrap();
    let Field::Known(pools) = snapshot.pools else {
        panic!()
    };
    let Field::Known(meters) = pools[0].meters.clone() else {
        panic!()
    };
    assert_eq!(meters[0].period, Field::Known(Period::Short));
    assert_eq!(meters[1].period, Field::Known(Period::Weekly));
    meters
}

/// Everything about one day, with the values of the ticket's example.
#[derive(Clone)]
struct Case {
    schedule: Schedule,
    breaks: Vec<Break>,
    start: Start,
    active: Option<u16>,
    meters: Field<Vec<Meter>>,
    now: UtcInstant,
}

fn case(start_minute: u16, end_minute: u16) -> Case {
    Case {
        schedule: Schedule {
            revision: 1,
            zone: "UTC".into(),
            weekdays: WEEKDAYS,
            start_minute,
            end_minute,
        },
        breaks: Vec::new(),
        start: Start::Automatic,
        active: Some(180),
        // Its last reported reset is long over.
        meters: Field::Known(reported()),
        now: utc("2026-01-02T00:00:00Z"),
    }
}

impl Case {
    fn zone(mut self, zone: &str) -> Self {
        self.schedule.zone = zone.into();
        self
    }
    fn weekdays(mut self, weekdays: u8) -> Self {
        self.schedule.weekdays = weekdays;
        self
    }
    fn pause(mut self, start_minute: u16, end_minute: u16) -> Self {
        self.breaks.push(Break {
            start_minute,
            end_minute,
        });
        self
    }
    fn manual(mut self, minute: u16) -> Self {
        self.start = Start::Manual { minute };
        self
    }
    fn active(mut self, active: Option<u16>) -> Self {
        self.active = active;
        self
    }
    fn now(mut self, now: &str) -> Self {
        self.now = utc(now);
        self
    }
    fn short(mut self, change: impl FnOnce(&mut Meter)) -> Self {
        let Field::Known(meters) = &mut self.meters else {
            panic!()
        };
        change(&mut meters[0]);
        self
    }
    fn length(self, minutes: u32) -> Self {
        let seconds = NonZeroU32::new(minutes * 60).unwrap();
        self.short(|m| m.duration_seconds = Field::Known(seconds))
    }
    fn reset(self, at: &str) -> Self {
        self.short(|m| m.reset_at = Field::Known(utc(at)))
    }
    fn plan(&self, date: Date) -> Result<Plan, Reason> {
        let input = Input {
            schedule: &self.schedule,
            breaks: &self.breaks,
            start: self.start,
            active_minutes: self
                .active
                .map(|n| ActiveMinutes(NonZeroU16::new(n).unwrap())),
            meters: &self.meters,
            now: self.now,
        };
        let plan = plan(&input, date);
        assert_eq!(
            plan,
            mms_scheduler::plan(&input, date),
            "the same input again"
        );
        plan
    }
    fn reason(&self) -> Reason {
        self.plan(DAY).unwrap_err()
    }
}

fn request(plan: &Plan) -> Option<String> {
    plan.suggestion.map(|s| text(s.at))
}

fn resets(day: &Prediction) -> Vec<String> {
    day.resets.iter().map(|r| text(r.at())).collect()
}

/// "W" for work, "-" for waiting and "b" for a break, with UTC clock times.
fn timeline(day: &Prediction) -> String {
    let clock = |at| text(at)[11..16].to_owned();
    let parts = day.timeline.iter().map(|part| {
        let sign = match part.activity {
            Activity::Working => 'W',
            Activity::Waiting => '-',
            Activity::Break => 'b',
        };
        format!("{} {sign} {}", clock(part.from), clock(part.until))
    });
    parts.collect::<Vec<_>>().join(", ")
}

#[test]
fn an_early_start_shortens_a_nine_hour_day() {
    let plan = case(9 * HOUR, 18 * HOUR).plan(DAY).unwrap();
    assert_eq!(plan.work_date, DAY);
    assert_eq!(request(&plan).unwrap(), "2026-03-02T07:00:00Z");
    let first = plan.suggestion.unwrap().first_reset;
    assert_eq!(text(first.at()), "2026-03-02T12:00:00Z");
    let days = plan.comparison.unwrap();
    assert_eq!(days.baseline.wait, minutes(180));
    assert_eq!(
        timeline(&days.baseline),
        "09:00 W 12:00, 12:00 - 14:00, 14:00 W 17:00, 17:00 - 18:00"
    );
    assert_eq!(resets(&days.baseline), ["2026-03-02T14:00:00Z"]);
    assert_eq!(days.planned.wait, minutes(120));
    assert_eq!(
        timeline(&days.planned),
        "09:00 W 12:00, 12:00 W 15:00, 15:00 - 17:00, 17:00 W 18:00"
    );
    assert_eq!(
        resets(&days.planned),
        ["2026-03-02T12:00:00Z", "2026-03-02T17:00:00Z"]
    );
    assert!(plan.assumptions.contains(&Assumption::SmallFirstRequest));
    assert!(plan.adjustments.is_empty());
}

#[test]
fn an_eight_hour_day_gets_no_request() {
    let plan = case(9 * HOUR, 17 * HOUR).plan(DAY).unwrap();
    assert_eq!(plan.suggestion, None);
    let days = plan.comparison.unwrap();
    assert_eq!(days.planned, days.baseline);
    assert_eq!(days.baseline.wait, minutes(120));
    // No other start does better, and one that is too early does worse.
    for lead in (15..300).step_by(15) {
        let plan = case(9 * HOUR, 17 * HOUR).manual(9 * HOUR - lead);
        let days = plan.plan(DAY).unwrap().comparison.unwrap();
        assert!(days.planned.wait >= minutes(120), "{lead}");
    }
}

#[test]
fn a_night_shift_belongs_to_the_day_it_starts() {
    // Friday evening until Saturday. Saturday itself is off.
    let friday = date!(2026 - 03 - 06);
    let night = case(22 * HOUR, 7 * HOUR);
    let plan = night.plan(friday).unwrap();
    assert_eq!(plan.work_date, friday);
    assert_eq!(text(plan.work_end), "2026-03-07T07:00:00Z");
    assert_eq!(request(&plan).unwrap(), "2026-03-06T20:00:00Z");
    assert_eq!(plan.comparison.unwrap().planned.wait, minutes(120));
    assert_eq!(night.plan(date!(2026 - 03 - 07)), Err(Reason::NotAWorkday));

    // Work right after midnight starts its window on the day before, also
    // when that day is off.
    let early = case(HOUR, 10 * HOUR);
    let plan = early.plan(DAY).unwrap();
    assert_eq!(plan.work_date, DAY);
    assert_eq!(request(&plan).unwrap(), "2026-03-01T23:00:00Z");
    let plan = early.manual(22 * HOUR).plan(DAY).unwrap();
    assert_eq!(request(&plan).unwrap(), "2026-03-01T22:00:00Z");
}

#[test]
fn a_break_uses_nothing_and_a_new_window_waits_for_its_end() {
    // The first window ends at 14:00, during the break. The next one starts
    // with the first work after it.
    let plan = case(9 * HOUR, 18 * HOUR)
        .pause(13 * HOUR + 30, 14 * HOUR + 30)
        .manual(9 * HOUR)
        .plan(DAY)
        .unwrap();
    let days = plan.comparison.unwrap();
    assert_eq!(
        timeline(&days.baseline),
        "09:00 W 12:00, 12:00 - 13:30, 13:30 b 14:30, 14:30 W 17:30, 17:30 - 18:00"
    );
    assert_eq!(days.baseline.wait, minutes(120));
    // A request as work starts changes nothing.
    assert_eq!(days.planned, days.baseline);

    // A break inside the working time moves the end of the allowance.
    let plan = case(9 * HOUR, 18 * HOUR)
        .pause(10 * HOUR, 11 * HOUR)
        .plan(DAY)
        .unwrap();
    let days = plan.comparison.unwrap();
    assert_eq!(
        timeline(&days.baseline),
        "09:00 W 10:00, 10:00 b 11:00, 11:00 W 13:00, 13:00 - 14:00, 14:00 W 17:00, 17:00 - 18:00"
    );

    // Around midnight, given in any order.
    let night = case(22 * HOUR, 6 * HOUR).pause(2 * HOUR, 3 * HOUR);
    let plan = night.pause(23 * HOUR + 30, 30).plan(DAY).unwrap();
    let days = plan.comparison.unwrap();
    assert!(timeline(&days.baseline).starts_with("22:00 W 23:30, 23:30 b 00:30, 00:30 W 02:00"));
}

#[test]
fn a_half_hour_zone_is_exact() {
    let plan = case(9 * HOUR, 18 * HOUR).zone("Asia/Kolkata").plan(DAY);
    let plan = plan.unwrap();
    assert_eq!(text(plan.work_start), "2026-03-02T03:30:00Z");
    assert_eq!(request(&plan).unwrap(), "2026-03-02T01:30:00Z");
    let shown = local("Asia/Kolkata", plan.suggestion.unwrap().at).unwrap();
    assert_eq!(shown.format(&Rfc3339).unwrap(), "2026-03-02T07:00:00+05:30");
}

#[test]
fn a_skipped_local_time_moves_to_the_next_that_exists() {
    let sunday = date!(2026 - 03 - 08);
    let york = |start, end| {
        case(start, end)
            .zone("America/New_York")
            .weekdays(DAILY)
            .pause(2 * HOUR + 15, 4 * HOUR)
    };
    let plan = york(0, 9 * HOUR).plan(sunday).unwrap();
    assert_eq!(
        plan.adjustments,
        [Adjustment {
            time: LocalTime::BreakStart(0),
            minute: 2 * HOUR + 15,
            change: Change::Skipped,
            at: utc("2026-03-08T07:00:00Z"),
        }]
    );
    // Eight hours by the clock on the wall, and one of them does not exist.
    let length = plan.work_end.value() - plan.work_start.value();
    assert_eq!(length.whole_hours(), 8);

    // The request too. Work starts at 03:00, right when the clock jumps.
    let mut early = york(3 * HOUR, 12 * HOUR).manual(2 * HOUR + 30);
    early.breaks.clear();
    let plan = early.plan(sunday).unwrap();
    assert_eq!(request(&plan).unwrap(), "2026-03-08T07:00:00Z");
    assert_eq!(plan.adjustments[0].time, LocalTime::Request);
    assert_eq!(plan.adjustments[0].change, Change::Skipped);

    // A lead is real time: midnight is four hours before 05:00 on this day.
    let mut early = york(5 * HOUR, 12 * HOUR).manual(0);
    early.breaks.clear();
    let plan = early.plan(sunday).unwrap();
    let lead = plan.work_start.value() - plan.suggestion.unwrap().at.value();
    assert_eq!(lead.whole_hours(), 4);

    // The clock can also skip the shift, or a whole day.
    let none = case(2 * HOUR, 3 * HOUR)
        .zone("America/New_York")
        .weekdays(DAILY);
    assert_eq!(none.plan(sunday), Err(Reason::NoWorkTime));
    let apia = case(9 * HOUR, 18 * HOUR)
        .zone("Pacific/Apia")
        .now("2011-01-01T00:00:00Z");
    assert_eq!(apia.plan(date!(2011 - 12 - 30)), Err(Reason::NoWorkTime));
}

#[test]
fn a_repeated_local_time_counts_once() {
    let sunday = date!(2026 - 11 - 01);
    let york = |start, end| case(start, end).zone("America/New_York").weekdays(DAILY);
    let plan = york(HOUR + 30, 10 * HOUR).plan(sunday).unwrap();
    assert_eq!(text(plan.work_start), "2026-11-01T05:30:00Z");
    assert_eq!(
        plan.adjustments,
        [Adjustment {
            time: LocalTime::WorkStart,
            minute: HOUR + 30,
            change: Change::Repeated,
            at: plan.work_start,
        }]
    );
    let plan = york(4 * HOUR, 12 * HOUR)
        .manual(HOUR + 15)
        .plan(sunday)
        .unwrap();
    assert_eq!(request(&plan).unwrap(), "2026-11-01T05:15:00Z");
    assert_eq!(plan.adjustments[0].time, LocalTime::Request);
    assert_eq!(plan.adjustments[0].change, Change::Repeated);
}

#[test]
fn a_manual_time_needs_no_estimate_and_invents_none() {
    let manual = case(9 * HOUR, 18 * HOUR).active(None);
    assert_eq!(manual.reason(), Reason::NoActiveMinutes);
    let plan = manual.clone().manual(6 * HOUR + 10).plan(DAY).unwrap();
    assert_eq!(request(&plan).unwrap(), "2026-03-02T06:10:00Z");
    let first = plan.suggestion.unwrap().first_reset;
    assert_eq!(text(first.at()), "2026-03-02T11:10:00Z");
    assert_eq!(plan.comparison, None);
    assert!(!plan.assumptions.contains(&Assumption::SteadyUse));

    // The lead must be shorter than the window.
    let at = |minute| manual.clone().manual(minute);
    assert_eq!(at(4 * HOUR).reason(), Reason::LeadTooLong);
    assert!(at(4 * HOUR + 1).plan(DAY).is_ok());
    assert_eq!(at(9 * HOUR + 1).reason(), Reason::LeadTooLong);
    assert_eq!(at(24 * HOUR).reason(), Reason::InvalidTime);
}

#[test]
fn a_reported_reset_is_respected() {
    let day = || case(9 * HOUR, 18 * HOUR).now("2026-03-02T05:00:00Z");
    let window = |case: Case, window| {
        case.short(|m| {
            let Field::Known(reading) = &mut m.reading else {
                panic!()
            };
            reading.window = window;
        })
    };
    // Before the reset nothing can start, so the best start that is left wins.
    let open = day().reset("2026-03-02T06:59:59.5Z").plan(DAY).unwrap();
    assert_eq!(request(&open).unwrap(), "2026-03-02T07:00:00Z");
    let later = day().reset("2026-03-02T07:00:01Z").plan(DAY).unwrap();
    assert_eq!(request(&later).unwrap(), "2026-03-02T07:15:00Z");
    let manual = day().reset("2026-03-02T07:00:01Z").manual(7 * HOUR);
    for case in [manual, day().reset("2026-03-02T09:30:00Z")] {
        // Also when the provider does not say whether the window runs.
        for state in [Window::Active, Window::Exhausted, Window::Unknown] {
            let Reason::ResetAhead(reset) = window(case.clone(), state).reason() else {
                panic!("{state:?}")
            };
            assert_eq!(Field::Known(reset.at()), {
                let Field::Known(meters) = &case.meters else {
                    panic!()
                };
                meters[0].reset_at.clone()
            });
        }
    }
    // A running window without a reset ends at most one length after it was
    // seen. An inactive one needs no reset.
    let seen = |at, state| {
        window(day(), state)
            .short(|m| {
                m.reset_at = Field::Missing(Missing::NotReported);
                m.observed_at = Field::Known(utc(at));
            })
            .plan(DAY)
    };
    let recent = "2026-03-02T00:00:01Z";
    assert_eq!(seen(recent, Window::Active), Err(Reason::UnknownReset));
    assert!(seen("2026-03-02T00:00:00Z", Window::Active).is_ok());
    assert!(seen(recent, Window::Inactive).is_ok());
}

#[test]
fn only_a_confirmed_short_first_use_window_is_planned() {
    let day = || case(9 * HOUR, 18 * HOUR);
    let with = |meters: Vec<Meter>| Case {
        meters: Field::Known(meters),
        ..day()
    };
    let [short, weekly] = <[Meter; 2]>::try_from(reported()).unwrap();
    assert_eq!(with(vec![weekly.clone()]).reason(), Reason::NoShortWindow);
    // Also not when the weekly period starts with the first request.
    let first_use = Meter {
        rule: Field::Known(Rule::FirstUse),
        ..weekly.clone()
    };
    assert_eq!(with(vec![first_use]).reason(), Reason::NoShortWindow);
    assert_eq!(with(vec![]).reason(), Reason::NoShortWindow);
    let two = with(vec![short.clone(), short.clone()]);
    assert_eq!(two.reason(), Reason::SeveralShortWindows);
    let silent = Case {
        meters: Field::Missing(Missing::NotReported),
        ..day()
    };
    assert_eq!(silent.reason(), Reason::NoLimitsReported);

    let not_reported = || Field::Missing(Missing::NotReported);
    let unnamed = Meter {
        period: not_reported(),
        ..weekly.clone()
    };
    assert_eq!(
        with(vec![short.clone(), unnamed]).reason(),
        Reason::UnknownPeriod
    );
    let other = |seconds| Meter {
        period: Field::Known(Period::Other),
        duration_seconds: Field::Known(NonZeroU32::new(seconds).unwrap()),
        ..weekly.clone()
    };
    assert!(
        with(vec![short.clone(), other(3 * 86400)])
            .plan(DAY)
            .is_ok()
    );
    assert_eq!(
        with(vec![short.clone(), other(3600)]).reason(),
        Reason::UnknownPeriod
    );

    for (rule, reason) in [
        (Field::Known(Rule::Fixed), Reason::UnsupportedRule),
        (Field::Known(Rule::Rolling), Reason::UnsupportedRule),
        (Field::Known(Rule::Unknown), Reason::UnknownRule),
        (Field::Missing(Missing::Unverified), Reason::UnknownRule),
    ] {
        assert_eq!(day().short(|m| m.rule = rule).reason(), reason);
    }
    let silent = day().short(|m| m.duration_seconds = Field::Missing(Missing::NotReported));
    assert_eq!(silent.reason(), Reason::UnknownLength);
    assert_eq!(day().length(24 * 60).reason(), Reason::UnknownLength);
    // The length comes from the provider.
    let four = day().length(240).manual(4 * HOUR + 30);
    assert_eq!(four.reason(), Reason::LeadTooLong);
}

#[test]
fn an_invalid_schedule_has_a_reason() {
    let day = || case(9 * HOUR, 18 * HOUR);
    assert_eq!(day().zone("Mars/Base").reason(), Reason::UnknownZone);
    assert_eq!(day().zone("Etc/Unknown").reason(), Reason::UnknownZone);
    assert_eq!(day().weekdays(0).reason(), Reason::NotAWorkday);
    assert_eq!(day().weekdays(255).reason(), Reason::InvalidShift);
    for (start, end) in [(540, 540), (1440, 60), (60, 1440), (u16::MAX, 0)] {
        assert_eq!(case(start, end).reason(), Reason::InvalidShift);
    }
    for (start, end) in [(480, 600), (600, 1100), (700, 650), (600, 600), (600, 1440)] {
        let broken = day().pause(start, end).reason();
        assert_eq!(broken, Reason::InvalidBreaks, "{start} {end}");
    }
    let overlap = day().pause(700, 800).pause(600, 701);
    assert_eq!(overlap.reason(), Reason::InvalidBreaks);
    assert!(day().pause(700, 800).pause(600, 700).plan(DAY).is_ok());
    for date in [Date::MIN, Date::MAX] {
        assert_eq!(
            day().weekdays(DAILY).plan(date),
            Err(Reason::DateOutOfRange)
        );
    }
}

#[test]
fn nothing_is_suggested_for_a_time_that_is_over() {
    let day = |now| case(9 * HOUR, 18 * HOUR).now(now);
    let late = day("2026-03-02T07:00:00.1Z").plan(DAY).unwrap();
    assert_eq!(request(&late).unwrap(), "2026-03-02T07:15:00Z");
    let start = day("2026-03-02T09:00:00Z").plan(DAY).unwrap();
    assert_eq!(start.suggestion, None);
    let over = day("2026-03-02T09:00:00.1Z").reason();
    assert_eq!(over, Reason::WorkHasStarted);
    let manual = day("2026-03-02T07:01:00Z").manual(7 * HOUR).reason();
    assert_eq!(manual, Reason::TimeHasPassed);
}

#[test]
fn a_window_from_the_shift_before_is_not_ignored() {
    // Twenty hours of work a day. The last window can run into the next shift.
    let long = case(8 * HOUR, 4 * HOUR).active(Some(60));
    let tuesday = date!(2026 - 03 - 03);
    assert!(long.plan(DAY).unwrap().suggestion.is_some());
    assert_eq!(long.plan(tuesday).unwrap().suggestion, None);
    let manual = long.manual(6 * HOUR).plan(tuesday);
    assert_eq!(manual, Err(Reason::PreviousShift));
}

/// Splitmix64 with a fixed seed, so that every run sees the same cases.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, below: u64) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut n = self.0;
        n = (n ^ (n >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        n = (n ^ (n >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        (n ^ (n >> 31)) % below
    }
    fn minute(&mut self) -> u16 {
        self.roll(24 * 60) as u16
    }
}

/// Also days on which the clock changes, by an hour and by half an hour.
const DAYS: [(&str, Date); 8] = [
    ("UTC", date!(2026 - 03 - 02)),
    ("Asia/Kolkata", date!(2026 - 05 - 20)),
    ("America/New_York", date!(2026 - 03 - 08)),
    ("America/New_York", date!(2026 - 11 - 01)),
    ("Europe/Berlin", date!(2026 - 03 - 29)),
    ("Europe/Berlin", date!(2026 - 10 - 25)),
    ("Australia/Lord_Howe", date!(2026 - 04 - 05)),
    ("Australia/Lord_Howe", date!(2026 - 10 - 04)),
];

#[test]
fn generated_days_match_a_minute_by_minute_simulation() {
    let mut dice = Dice(13);
    let (mut planned, mut early) = (0, 0);
    let walls = DAYS.map(|(zone, date)| brute::Wall::new(zone, date));
    for round in 0..4000 {
        let index = dice.roll(DAYS.len() as u64) as usize;
        let ((zone, date), wall) = (DAYS[index], &walls[index]);
        let start = dice.minute();
        let length = 1 + dice.roll(16 * 60) as u16;
        let window = 20 + dice.roll(8 * 60) as u32;
        let active = 1 + dice.roll(u64::from(window) + 30) as u16;
        // Up to two breaks, between four sorted minutes of the shift.
        let mut cuts = [0; 4].map(|_| dice.roll(u64::from(length) + 1) as u16);
        cuts.sort_unstable();
        let mut breaks = vec![(cuts[0], cuts[1]), (cuts[2], cuts[3])];
        breaks.retain(|(from, until)| from < until);
        breaks.truncate(dice.roll(3) as usize);

        let today = 1 << date.weekday().number_days_from_monday();
        let mut case = case(start, (start + length) % 1440)
            .zone(zone)
            .weekdays(today)
            .length(window)
            .active(Some(active));
        for (from, until) in &breaks {
            case = case.pause((start + from) % 1440, (start + until) % 1440);
        }
        let expected = brute::best(wall, start, length, &breaks, window, active);
        let context =
            format!("round {round}: {zone} {date} {start}+{length} {breaks:?} {window} {active}");
        let plan = match case.plan(date) {
            Err(Reason::NoWorkTime) => {
                assert!(expected.is_none(), "{context}");
                continue;
            }
            plan => plan.unwrap(),
        };
        let expected = expected.expect(&context);
        planned += 1;
        early += usize::from(plan.suggestion.is_some());

        let days = plan.comparison.as_ref().unwrap();
        assert!(days.planned.wait <= days.baseline.wait, "{context}");
        assert_eq!(days.baseline.wait, minutes(expected.baseline), "{context}");
        assert_eq!(days.planned.wait, minutes(expected.wait), "{context}");
        let at = plan.suggestion.map(|s| s.at.value().unix_timestamp() / 60);
        assert_eq!(at, expected.request, "{context}");
        for day in [&days.baseline, &days.planned] {
            let mut at = plan.work_start;
            for part in &day.timeline {
                assert_eq!(part.from, at, "{context}");
                assert!(part.from.value() < part.until.value(), "{context}");
                at = part.until;
            }
            assert_eq!(at, plan.work_end, "{context}");
        }
    }
    // The cases are worth something only if both answers are common.
    assert!(
        planned > 3900 && early > 500 && planned - early > 500,
        "{planned} {early}"
    );
}

/// Every workday stands alone and has one request at most.
#[test]
fn two_weeks_have_one_request_per_workday() {
    let schedule = case(9 * HOUR, 18 * HOUR).zone("America/New_York");
    let mut date = DAY;
    let mut requests = Vec::new();
    for _ in 0..14 {
        match schedule.plan(date) {
            Ok(plan) => requests.push(request(&plan).unwrap()),
            Err(reason) => assert_eq!(reason, Reason::NotAWorkday),
        }
        date = date.next_day().unwrap();
    }
    assert_eq!(requests.len(), 10);
    // 07:00 on the wall, before and after the clock changes.
    assert_eq!(requests[4], "2026-03-06T12:00:00Z");
    assert_eq!(requests[5], "2026-03-09T11:00:00Z");
}

/// Whether a start that is late still helps.
#[test]
fn a_start_now_is_compared_at_the_current_time() {
    let day = |now| {
        let mut day = case(9 * HOUR, 17 * HOUR).active(Some(120)).now(now);
        day.start = Start::Now;
        day.plan(DAY)
    };
    let plan = day("2026-03-02T06:07:00Z").unwrap();
    assert_eq!(
        plan.suggestion.unwrap().at,
        utc("2026-03-02T06:07:00Z"),
        "exactly now, not rounded"
    );
    let days = plan.comparison.unwrap();
    assert!(days.planned.wait < days.baseline.wait);
    // The first ordinary request is as good.
    let days = day("2026-03-02T09:00:00Z").unwrap().comparison.unwrap();
    assert_eq!(days.planned.wait, days.baseline.wait);
}

#[test]
fn the_list_of_zones_has_only_names_that_a_schedule_can_use() {
    use mms_scheduler::{find_zone, zones};
    let all = zones();
    assert!(all.len() > 300 && all.is_sorted());
    assert!(all.iter().any(|name| name == "Asia/Kolkata"));
    assert_eq!(find_zone("europe/berlin").as_deref(), Some("Europe/Berlin"));
    assert_eq!((find_zone("Nowhere/City"), find_zone("")), (None, None));
}

#[test]
fn a_chosen_time_needs_no_limits() {
    let schedule = case(9 * HOUR, 18 * HOUR).zone("Europe/Berlin").schedule;
    let at = |date, minute| chosen(&schedule, date, minute).map(text);
    assert_eq!(at(DAY, 6 * HOUR).unwrap(), "2026-03-02T05:00:00Z");
    // After the start of work means the evening before.
    assert_eq!(at(DAY, 22 * HOUR).unwrap(), "2026-03-01T21:00:00Z");
    // 02:30 does not exist on this day, and the next minute that does is 03:00.
    let skipped = at(date!(2026 - 03 - 29), 2 * HOUR + 30);
    assert_eq!(skipped.unwrap(), "2026-03-29T01:00:00Z");
    // It exists twice on this one.
    let twice = at(date!(2026 - 10 - 25), 2 * HOUR + 30);
    assert_eq!(twice.unwrap(), "2026-10-25T00:30:00Z");
    assert_eq!(at(DAY, 24 * HOUR), Err(Reason::InvalidTime));
}

#[test]
fn quiet_hours_cross_midnight_and_both_clock_changes() {
    let quiet = |hours, now| {
        let until = quiet_until("Europe/Berlin", hours, utc(now)).unwrap();
        until.map(text)
    };
    let until = |text: &str| Some(text.to_owned());
    let night = (22 * HOUR, 7 * HOUR);
    assert_eq!(quiet(night, "2026-03-02T20:59:59Z"), None);
    let morning = until("2026-03-03T06:00:00Z");
    for now in ["2026-03-02T21:00:00Z", "2026-03-03T05:59:59Z"] {
        assert_eq!(quiet(night, now), morning, "{now}");
    }
    assert_eq!(quiet(night, "2026-03-03T06:00:00Z"), None);

    // One hour less, then one hour more, and 07:00 on the wall both times.
    let spring = until("2026-03-29T05:00:00Z");
    assert_eq!(quiet(night, "2026-03-28T21:00:00Z"), spring);
    assert_eq!(quiet(night, "2026-03-29T04:59:59Z"), spring);
    assert_eq!(quiet(night, "2026-03-29T05:00:00Z"), None);
    let autumn = until("2026-10-25T06:00:00Z");
    assert_eq!(quiet(night, "2026-10-24T20:00:00Z"), autumn);
    assert_eq!(quiet(night, "2026-10-25T05:59:59Z"), autumn);
    assert_eq!(quiet(night, "2026-10-25T06:00:00Z"), None);

    // An end that the clock skips, and one that it shows twice.
    let short = (HOUR, 2 * HOUR + 30);
    assert_eq!(
        quiet(short, "2026-03-29T00:30:00Z"),
        until("2026-03-29T01:00:00Z")
    );
    assert_eq!(
        quiet(short, "2026-10-25T00:00:00Z"),
        until("2026-10-25T00:30:00Z")
    );
    let noon = (12 * HOUR, 13 * HOUR);
    assert_eq!(
        quiet(noon, "2026-03-02T11:30:00Z"),
        until("2026-03-02T12:00:00Z")
    );
    let refused = quiet_until("UTC", (60, 60), utc("2026-03-02T11:30:00Z"));
    assert_eq!(refused, Err(Reason::InvalidTime));
}
