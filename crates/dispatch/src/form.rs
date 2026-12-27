//! What the user typed, and whether it is a complete schedule. The window only
//! passes on the text, so that there is one set of rules.
use mms_domain::{Message, ProviderId, Schedule};
use mms_scheduler::{Break, Reason, find_zone, workday};
use mms_storage::{Plan, Saved};
use serde::{Deserialize, Serialize};
use std::num::NonZeroU16;
use time::{
    Date, format_description::BorrowedFormatItem, macros::date, macros::format_description,
};

pub(crate) const DAY: &[BorrowedFormatItem<'_>] = format_description!("[year]-[month]-[day]");
const DAY_MINUTES: u16 = 24 * 60;
/// What a new schedule keeps of every limit, in percent.
pub(crate) const RESERVE: u8 = 10;
const MOST_BREAKS: usize = 10;
const MOST_DAYS_OFF: usize = 366;

/// Times are `HH:MM` by the clock on the wall, dates `YYYY-MM-DD`. It has no
/// debug output, because it holds the message.
#[derive(Clone, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Form {
    pub provider: ProviderId,
    pub zone: String,
    /// From Monday.
    pub weekdays: [bool; 7],
    pub start: String,
    pub end: String,
    pub breaks: Vec<Pause>,
    pub days_off: Vec<String>,
    /// None lets the app find the time.
    pub request: Option<String>,
    pub active_minutes: String,
    pub reserve: String,
    pub message: String,
    pub reminder: bool,
}

#[derive(Clone, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Pause {
    pub start: String,
    pub end: String,
}

/// Something to correct. `field` is its name in [`Form`], such as `breaks.0`.
/// The text never repeats what was typed.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Problem {
    pub field: String,
    pub text: String,
}

pub(crate) struct Checked {
    pub schedule: Schedule,
    pub message: Message,
    pub plan: Plan,
}

pub(crate) fn minute(text: &str) -> Option<u16> {
    let (hour, minute) = text.split_once(':')?;
    let number = |text: &str| {
        let digits = text.len() == 2 && text.bytes().all(|b| b.is_ascii_digit());
        digits.then(|| text.parse::<u16>().ok()).flatten()
    };
    let (hour, minute) = (number(hour)?, number(minute)?);
    (hour < 24 && minute < 60).then_some(hour * 60 + minute)
}

pub(crate) fn clock(minute: u16) -> String {
    format!("{:02}:{:02}", minute / 60, minute % 60)
}

pub(crate) fn whole(text: &str) -> Option<u16> {
    let text = text.trim();
    let digits = !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
    digits.then(|| text.parse().ok()).flatten()
}

impl Form {
    /// For a subscription without a schedule.
    pub(crate) fn new(provider: ProviderId, zone: Option<String>) -> Self {
        Self {
            provider,
            zone: zone.unwrap_or_default(),
            weekdays: [true, true, true, true, true, false, false],
            start: "09:00".into(),
            end: "18:00".into(),
            breaks: vec![],
            days_off: vec![],
            request: None,
            active_minutes: String::new(),
            reserve: RESERVE.to_string(),
            message: "hi".into(),
            reminder: false,
        }
    }

    /// What is saved. An incomplete schedule gets the defaults for the rest.
    pub(crate) fn of(saved: &Saved, provider: ProviderId) -> Self {
        let hours = &saved.schedule;
        let mut form = Self {
            zone: hours.zone.clone(),
            weekdays: std::array::from_fn(|day| hours.weekdays >> day & 1 == 1),
            start: clock(hours.start_minute),
            end: clock(hours.end_minute),
            ..Self::new(provider, None)
        };
        if let Some(message) = &saved.message {
            form.message = message.as_str().into();
        }
        if let Some(plan) = &saved.plan {
            let pause = |(start, end): &(u16, u16)| Pause {
                start: clock(*start),
                end: clock(*end),
            };
            form.provider = plan.provider;
            form.breaks = plan.breaks.iter().map(pause).collect();
            form.days_off = plan.days_off.iter().map(Date::to_string).collect();
            form.request = plan.request_minute.map(clock);
            form.active_minutes = plan
                .active_minutes
                .map_or(String::new(), |minutes| minutes.to_string());
            form.reserve = plan.reserve.to_string();
            form.reminder = plan.reminder;
        }
        form
    }

    /// Everything that is wrong, in the order of the fields.
    pub(crate) fn check(&self, learning_preview: bool) -> Result<Checked, Vec<Problem>> {
        let mut problems = vec![];
        let mut problem = |field: &str, text: &str| {
            problems.push(Problem {
                field: field.into(),
                text: text.into(),
            });
        };
        const TIME: &str = "Enter a time, such as 09:00.";

        let zone = find_zone(&self.zone);
        if zone.is_none() {
            problem("zone", "Choose a time zone.");
        }
        let days = self.weekdays.iter().enumerate();
        let weekdays = days.fold(0, |all, (day, on)| all | u8::from(*on) << day);
        if weekdays == 0 {
            problem("weekdays", "Choose at least one workday.");
        }
        let (start, end) = (minute(&self.start), minute(&self.end));
        if start.is_none() {
            problem("start", TIME);
        }
        if end.is_none() {
            problem("end", TIME);
        } else if start == end {
            problem("end", "Work can't end at the time it starts.");
        }
        let schedule = Schedule {
            revision: 0,
            zone: zone.unwrap_or_default(),
            weekdays,
            start_minute: start.unwrap_or(0),
            end_minute: end.unwrap_or(1),
        };
        // Breaks can only be compared with hours that are possible.
        let hours = start.is_some() && end.is_some() && start != end;
        let fits = |breaks: &[Break]| {
            let known = Schedule {
                zone: "UTC".into(),
                ..schedule.clone()
            };
            workday(&known, breaks, date!(2026 - 01 - 05)) != Err(Reason::InvalidBreaks)
        };
        let mut breaks: Vec<Break> = vec![];
        for (index, pause) in self.breaks.iter().enumerate() {
            let field = format!("breaks.{index}");
            let (Some(start), Some(end)) = (minute(&pause.start), minute(&pause.end)) else {
                problem(&field, "Enter when the break starts and ends.");
                continue;
            };
            let pause = Break {
                start_minute: start,
                end_minute: end,
            };
            if !hours {
                continue;
            }
            if index >= MOST_BREAKS {
                problem(&field, "A schedule can have at most 10 breaks.");
                break;
            }
            if !fits(&[pause]) {
                problem(
                    &field,
                    "The break must lie within your hours and end after it starts.",
                );
            } else if breaks.iter().any(|other| !fits(&[*other, pause])) {
                problem(&field, "This break overlaps with another one.");
            } else {
                breaks.push(pause);
            }
        }
        let mut days_off = vec![];
        for (index, day) in self.days_off.iter().enumerate() {
            let field = format!("days_off.{index}");
            if index >= MOST_DAYS_OFF {
                problem(&field, "A schedule can have at most 366 days off.");
                break;
            }
            match Date::parse(day, DAY) {
                Ok(day) => days_off.push(day),
                Err(_) => problem(&field, "Enter a date."),
            }
        }
        days_off.sort_unstable();
        days_off.dedup();
        let request = self.request.as_deref().map(minute);
        if request == Some(None) {
            problem("request", TIME);
        }
        let empty = self.active_minutes.trim().is_empty();
        let active = whole(&self.active_minutes)
            .filter(|minutes| *minutes <= DAY_MINUTES)
            .and_then(NonZeroU16::new);
        if active.is_none() && (!empty || (request.is_none() && !learning_preview)) {
            problem("active_minutes", "Enter whole minutes, from 1 to 1440.");
        }
        let reserve = whole(&self.reserve).filter(|percent| *percent <= 100);
        if reserve.is_none() {
            problem("reserve", "Enter a whole percentage, from 0 to 100.");
        }
        let message = Message::try_from(self.message.clone());
        if let Err(bad) = &message {
            problem("message", &bad.to_string());
        }
        let (true, Ok(message)) = (problems.is_empty(), message) else {
            return Err(problems);
        };
        Ok(Checked {
            schedule,
            message,
            plan: Plan {
                provider: self.provider,
                breaks: breaks
                    .iter()
                    .map(|pause| (pause.start_minute, pause.end_minute))
                    .collect(),
                days_off,
                request_minute: request.flatten(),
                active_minutes: active,
                reserve: reserve.unwrap_or(100) as u8,
                reminder: self.reminder,
            },
        })
    }
}
