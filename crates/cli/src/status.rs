//! `mms status`: formats connected subscriptions as text or JSON.
use crate::{app::App, output};
use mms_domain::{
    Auth, Field, Freshness, Identity, Meter, Missing, Period, ProviderId, Reading, Scope, Snapshot,
    Unit, Usage, UtcInstant,
    adapter::{AdapterError, WallClock},
};
use mms_refresh::{Problem, Subscription};
use std::{fmt::Write, time::Duration};
use time::{OffsetDateTime, macros::format_description};

pub fn run(app: &App, provider: Option<ProviderId>, json: bool) -> i32 {
    app.resume(provider);
    let view = app.refresher.subscriptions();
    if json {
        let mut text = match serde_json::to_string_pretty(&view) {
            Ok(text) => text,
            Err(err) => {
                output::write_stderr(&format!("Could not serialize status: {err}\n"));
                return 1;
            }
        };
        text.push('\n');
        if let Err(err) = output::write_stdout(&text) {
            output::write_stderr(&format!("Could not write output: {err}\n"));
            return 1;
        }
    } else if view.subscriptions.is_empty() {
        let line = match provider {
            Some(id) => format!(
                "{} is not connected. Run `mms connect {}` to connect it.\n",
                provider_name(id),
                provider_cli_name(id)
            ),
            None => {
                "No subscriptions connected. Run `mms connect` to connect a provider.\n".to_owned()
            }
        };
        if let Err(err) = output::write_stdout(&line) {
            output::write_stderr(&format!("Could not write output: {err}\n"));
            return 1;
        }
        return 0;
    } else {
        let now = app.clock.now();
        let zone = iana_time_zone::get_timezone().ok();
        let mut out = String::new();
        for (index, sub) in view.subscriptions.iter().enumerate() {
            if index > 0 {
                out.push('\n');
            }
            format_subscription(&mut out, sub, now, zone.as_deref());
        }
        if let Err(err) = output::write_stdout(&out) {
            output::write_stderr(&format!("Could not write output: {err}\n"));
            return 1;
        }
    }

    if view.subscriptions.iter().any(|s| s.problem.is_some()) {
        1
    } else {
        0
    }
}

pub fn provider_name(id: ProviderId) -> &'static str {
    match id {
        ProviderId::Codex => "Codex",
        ProviderId::ClaudeCode => "Claude Code",
        ProviderId::OpenCode => "OpenCode",
    }
}

pub fn provider_cli_name(id: ProviderId) -> &'static str {
    match id {
        ProviderId::Codex => "codex",
        ProviderId::ClaudeCode => "claude",
        ProviderId::OpenCode => "opencode",
    }
}

fn format_subscription(out: &mut String, sub: &Subscription, now: UtcInstant, zone: Option<&str>) {
    let _ = writeln!(out, "{}", provider_name(sub.provider));
    if let Some(problem) = sub.problem {
        let _ = writeln!(out, "  Problem: {}", problem_text(problem));
    }
    let Some(snapshot) = &sub.snapshot else {
        if sub.problem.is_none() {
            let _ = writeln!(out, "  No data reported.");
        }
        return;
    };
    format_snapshot(out, snapshot, now, zone);
}

fn format_snapshot(out: &mut String, snapshot: &Snapshot, now: UtcInstant, zone: Option<&str>) {
    if let Field::Known(Auth::SignedOut) = snapshot.auth {
        let _ = writeln!(out, "  Status: signed out");
    }
    let _ = writeln!(out, "  Account: {}", text_field(&snapshot.label));
    let _ = writeln!(out, "  Plan: {}", text_field(&snapshot.plan));

    match &snapshot.pools {
        Field::Missing(reason) => {
            let _ = writeln!(out, "  Limits: missing ({})", missing_reason(*reason));
        }
        Field::Known(pools) if pools.is_empty() => {
            let _ = writeln!(out, "  Limits: none");
        }
        Field::Known(pools) => {
            for (index, pool) in pools.iter().enumerate() {
                if pools.len() > 1 {
                    let note = if pool.identity == Identity::Unresolved {
                        " (identity unverified)"
                    } else {
                        ""
                    };
                    let _ = writeln!(out, "  Pool {}{note}:", index + 1);
                } else if pool.identity == Identity::Unresolved {
                    let _ = writeln!(out, "  Identity: unverified");
                }
                let indent = if pools.len() > 1 { "    " } else { "  " };
                match &pool.meters {
                    Field::Missing(reason) => {
                        let _ =
                            writeln!(out, "{indent}Limits: missing ({})", missing_reason(*reason));
                    }
                    Field::Known(meters) if meters.is_empty() => {
                        let _ = writeln!(out, "{indent}Limits: none");
                    }
                    Field::Known(meters) => {
                        for meter in meters {
                            format_meter(out, indent, meter, now, zone);
                        }
                    }
                }
            }
        }
    }
}

fn format_meter(
    out: &mut String,
    indent: &str,
    meter: &Meter,
    now: UtcInstant,
    zone: Option<&str>,
) {
    let label = meter_label(meter);
    let usage = meter_usage(&meter.reading);
    let reset = meter_reset(&meter.reset_at, now, zone);
    let freshness = meter_freshness(&meter.freshness);
    match freshness {
        Some(note) => {
            let _ = writeln!(out, "{indent}{label}: {usage}, {reset} [{note}]");
        }
        None => {
            let _ = writeln!(out, "{indent}{label}: {usage}, {reset}");
        }
    }
}

fn meter_label(meter: &Meter) -> String {
    let base = match (&meter.period, &meter.duration_seconds) {
        (Field::Known(Period::Weekly), _) => "Weekly".to_owned(),
        (Field::Known(Period::Monthly), _) => "Monthly".to_owned(),
        (_, Field::Known(secs)) => {
            let s = secs.get();
            if s.is_multiple_of(86_400) {
                format!("{}-day", s / 86_400)
            } else if s.is_multiple_of(3_600) {
                format!("{}-hour", s / 3_600)
            } else {
                format!("{}-minute", (s + 30) / 60)
            }
        }
        (Field::Known(Period::Short), Field::Missing(reason)) => {
            format!("Short (length missing: {})", missing_reason(*reason))
        }
        (Field::Known(Period::Other), Field::Missing(reason)) => {
            format!("Limit (length missing: {})", missing_reason(*reason))
        }
        (Field::Missing(reason), Field::Missing(_)) => {
            format!("Period missing ({})", missing_reason(*reason))
        }
    };
    match &meter.scope {
        Field::Known(Scope::ModelGroup(group)) => format!("{base} ({group})"),
        _ => base,
    }
}

fn meter_usage(reading: &Field<Reading>) -> String {
    match reading {
        Field::Known(Reading {
            usage: Usage::Percentage { used, .. },
            ..
        }) => format!("{}% used", used.value()),
        Field::Known(Reading {
            usage:
                Usage::Native {
                    units,
                    percentage_missing,
                },
            ..
        }) => {
            let unit = match units.unit {
                Unit::Tokens => "tokens",
                Unit::Requests => "requests",
                Unit::Credits => "credits",
            };
            format!(
                "{} {unit} used (percentage missing: {})",
                units.used.value(),
                missing_reason(*percentage_missing)
            )
        }
        Field::Missing(reason) => format!("usage missing ({})", missing_reason(*reason)),
    }
}

fn meter_reset(reset_at: &Field<UtcInstant>, now: UtcInstant, zone: Option<&str>) -> String {
    let Field::Known(at) = *reset_at else {
        let Field::Missing(reason) = *reset_at else {
            unreachable!()
        };
        return format!("reset missing ({})", missing_reason(reason));
    };
    let time_text = format_local_time(at, zone);
    let left_secs = (at.value() - now.value()).whole_seconds();
    if left_secs > 0 {
        format!(
            "resets {time_text} (in {})",
            format_duration(left_secs as u64)
        )
    } else {
        format!("reset due {time_text}")
    }
}

fn format_local_time(at: UtcInstant, zone: Option<&str>) -> String {
    let format_local = format_description!(
        "[year]-[month]-[day] [hour]:[minute] [offset_hour sign:mandatory]:[offset_minute]"
    );
    let format_utc = format_description!("[year]-[month]-[day] [hour]:[minute] UTC");
    if let Some(local) = zone.and_then(|z| mms_scheduler::local(z, at))
        && let Ok(text) = local.format(format_local)
    {
        return text;
    }
    let utc: OffsetDateTime = at.value();
    utc.format(format_utc).unwrap_or_else(|_| String::from(at))
}

fn format_duration(secs: u64) -> String {
    let days = secs / 86_400;
    let hours = (secs % 86_400) / 3_600;
    let mins = (secs % 3_600) / 60;
    let rem_secs = secs % 60;
    if days > 0 {
        format!("{days}d {hours}h {mins}m")
    } else if hours > 0 {
        format!("{hours}h {mins}m")
    } else if mins > 0 {
        format!("{mins}m")
    } else {
        format!("{rem_secs}s")
    }
}

fn meter_freshness(freshness: &Freshness) -> Option<String> {
    match freshness {
        Freshness::Fresh => None,
        Freshness::Stale(reason) => {
            let detail = match reason {
                Missing::Expired => "reset time has passed; waiting for new limits",
                Missing::Offline => "offline",
                Missing::Unverified => "reading time could not be verified; check clock",
                Missing::NotReported => "no recent reading",
                other => missing_reason(*other),
            };
            Some(format!("stale: {detail}"))
        }
        Freshness::Unavailable(reason) => Some(format!("unavailable: {}", missing_reason(*reason))),
    }
}

fn text_field(field: &Field<String>) -> String {
    match field {
        Field::Known(value) => value.clone(),
        Field::Missing(reason) => format!("missing ({})", missing_reason(*reason)),
    }
}

fn missing_reason(reason: Missing) -> &'static str {
    match reason {
        Missing::NotReported => "not reported",
        Missing::NotApplicable => "not applicable",
        Missing::Unsupported => "not supported by this CLI",
        Missing::SignedOut => "signed out",
        Missing::Unverified => "unverified",
        Missing::Expired => "expired",
        Missing::Offline => "offline",
    }
}

fn problem_text(problem: Problem) -> String {
    match problem {
        Problem::NotSaved => {
            "Couldn't save this reading. Check local storage, then retry.".to_owned()
        }
        Problem::Provider(AdapterError::Throttled {
            retry_after: Some(wait),
        }) => format!("Provider paused checks. Retry after {}.", format_wait(wait)),
        Problem::Provider(AdapterError::Throttled { retry_after: None }) => {
            "Provider paused checks. Retry later.".to_owned()
        }
        Problem::Provider(AdapterError::ExpiredLogin) => {
            "Sign-in expired. Sign in again with the CLI.".to_owned()
        }
        Problem::Provider(AdapterError::PermissionDenied) => {
            "Permission denied when reading the CLI.".to_owned()
        }
        Problem::Provider(AdapterError::IncompatibleCli) => {
            "CLI is missing, unusable, or returned an unrecognized answer.".to_owned()
        }
        Problem::Provider(AdapterError::Timeout) => "Timed out waiting for the CLI.".to_owned(),
        Problem::Provider(AdapterError::UnavailableField) => {
            "Provider did not return the requested data.".to_owned()
        }
        Problem::Provider(AdapterError::Unsupported) => {
            "Not supported by this CLI version.".to_owned()
        }
        Problem::Provider(AdapterError::AccountChanged) => {
            "Account changed while reading.".to_owned()
        }
        Problem::Provider(AdapterError::Cancelled) => "Check was cancelled.".to_owned(),
        Problem::Provider(AdapterError::Offline) => {
            "Offline. Check your network connection.".to_owned()
        }
        Problem::Provider(AdapterError::NotASubscription) => {
            "Signed-in account is not a subscription.".to_owned()
        }
    }
}

fn format_wait(wait: Duration) -> String {
    let mins = wait.as_secs().div_ceil(60).max(1);
    if mins == 1 {
        "a minute".to_owned()
    } else {
        format!("{mins} minutes")
    }
}
