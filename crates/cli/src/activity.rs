//! `mms activity`: prints recorded requests and blocked starts without reading any provider.
use crate::{
    app::{self, App},
    format::{format_moment, provider_name},
    output,
};
use mms_dispatch::{Row, Rows};
use mms_domain::Field;
use mms_storage::{Filter, Outcome, TaskKind};
use std::fmt::Write;
use time::{Date, macros::format_description};

pub const ALL_OUTCOMES: [Outcome; 7] = [
    Outcome::Confirmed,
    Outcome::Accepted,
    Outcome::Uncertain,
    Outcome::Skipped,
    Outcome::Blocked,
    Outcome::Failed,
    Outcome::Open,
];

pub fn run(app: &App, filter: &Filter, limit: u32, json: bool) -> i32 {
    if let Err(err) = validate_date("--from", filter.from.as_deref())
        .and_then(|()| validate_date("--until", filter.until.as_deref()))
    {
        output::write_stderr(&format!("{err}\n"));
        return 2;
    }

    let Some(rows) = app.schedules.activity(filter, limit) else {
        // Dates are already valid, so `None` means the store could not be read.
        match app.try_store(|store| store.activity(filter, 1).map(|_| ())) {
            Err(reason) => app::report_unavailable(reason),
            Ok(()) => output::write_stderr("Activity couldn't be read.\n"),
        }
        return 1;
    };

    if json {
        return output::print_json(&rows, "activity");
    }

    let filtered = is_filtered(filter);
    let text = format_rows(&rows, filtered, "More exist; pass --limit to see more.");
    output::print_stdout(&text)
}

pub fn is_filtered(filter: &Filter) -> bool {
    filter.provider.is_some()
        || filter.outcome.is_some()
        || filter.from.is_some()
        || filter.until.is_some()
}

pub fn validate_date(flag: &str, value: Option<&str>) -> Result<(), String> {
    let Some(raw) = value else {
        return Ok(());
    };
    let day = format_description!("[year]-[month]-[day]");
    Date::parse(raw, day)
        .map(|_| ())
        .map_err(|_| format!("{flag}: Invalid date `{raw}`. Use YYYY-MM-DD."))
}

pub fn format_rows(rows: &Rows, filtered: bool, more_hint: &str) -> String {
    if rows.rows.is_empty() {
        return if filtered {
            "Nothing matches this filter.\n".to_owned()
        } else {
            "No activity yet.\n".to_owned()
        };
    }

    let mut out = String::new();
    for (index, row) in rows.rows.iter().enumerate() {
        if index > 0 {
            out.push('\n');
        }
        format_row(&mut out, row);
    }

    if rows.more {
        let _ = writeln!(
            out,
            "\nThe newest {} are shown. {more_hint}",
            rows.rows.len()
        );
    }
    out
}

fn format_row(out: &mut String, row: &Row) {
    let provider = row
        .provider
        .map(provider_name)
        .unwrap_or("CLI not recorded");
    let user = row
        .uses
        .iter()
        .find(|u| Some(u.provider) == row.provider)
        .or_else(|| row.provider.is_none().then(|| row.uses.first()).flatten());
    let account = user
        .and_then(|u| match &u.label {
            Field::Known(label) => Some(label.as_str()),
            Field::Missing(_) => None,
        })
        .unwrap_or("account name not reported");

    let _ = writeln!(
        out,
        "{}  {provider}, {account} — {}",
        row.work_date,
        outcome_text(row.outcome)
    );
    if let Some(task) = row.task {
        let _ = writeln!(out, "  Queued task: {}", task_text(task));
    }
    let _ = writeln!(
        out,
        "  Planned: {} ({})",
        format_moment(&row.planned, None),
        row.zone
    );
    match (&row.sent, row.outcome) {
        (Some(sent), Outcome::Uncertain) => {
            let _ = writeln!(
                out,
                "  May have been sent: {}",
                format_moment(sent, Some(&row.planned.date))
            );
        }
        (None, Outcome::Uncertain) => {
            let _ = writeln!(out, "  May have been sent: time not known");
        }
        (Some(sent), _) => {
            let _ = writeln!(
                out,
                "  Sent: {}",
                format_moment(sent, Some(&row.planned.date))
            );
        }
        (None, Outcome::Accepted | Outcome::Confirmed) => {
            let _ = writeln!(out, "  Sent: time not known");
        }
        (None, Outcome::Open) => {
            let _ = writeln!(out, "  Sent: in progress");
        }
        (None, Outcome::Skipped | Outcome::Failed | Outcome::Blocked) => {
            let _ = writeln!(out, "  Sent: not sent");
        }
    }
    if row.task.is_none() && matches!(row.outcome, Outcome::Accepted | Outcome::Confirmed) {
        match &row.reset {
            Some(reset) => {
                let _ = writeln!(
                    out,
                    "  Next reset: {}, as reported by the provider",
                    format_moment(reset, Some(&row.planned.date))
                );
            }
            None => {
                let _ = writeln!(out, "  Next reset: not observed");
            }
        }
    }
    let _ = writeln!(out, "  Reason: {} {}", row.why.reason, row.why.instead);
}

pub fn outcome_text(outcome: Outcome) -> &'static str {
    match outcome {
        Outcome::Confirmed => "Accepted, reset observed",
        Outcome::Accepted => "Accepted",
        Outcome::Uncertain => "Uncertain, may have been sent",
        Outcome::Failed => "Failed",
        Outcome::Skipped => "Skipped",
        Outcome::Blocked => "Blocked",
        Outcome::Open => "In progress",
    }
}

pub fn task_text(task: TaskKind) -> &'static str {
    match task {
        TaskKind::ReviewDiff => "Review a diff",
        TaskKind::SummarizeReport => "Summarize a test report",
        TaskKind::DraftTestPlan => "Draft a test plan",
    }
}
