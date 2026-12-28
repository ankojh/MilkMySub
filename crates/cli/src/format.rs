//! Shared provider names, snapshot formatting and human-readable error texts.
use mms_dispatch::Moment;
use mms_domain::{
    Auth, Field, Freshness, Identity, Meter, Missing, Period, ProviderId, Reading, Scope, Snapshot,
    Source, Unit, Usage, UtcInstant, adapter::AdapterError,
};
use mms_providers::{InstallPage, Problem as CliProblem, Unusable};
use mms_refresh::Problem;
use std::{fmt::Write, time::Duration};
use time::{OffsetDateTime, macros::format_description};

pub const ALL_PROVIDERS: [ProviderId; 3] = [
    ProviderId::Codex,
    ProviderId::ClaudeCode,
    ProviderId::OpenCode,
];

pub fn provider_index(id: ProviderId) -> usize {
    match id {
        ProviderId::Codex => 0,
        ProviderId::ClaudeCode => 1,
        ProviderId::OpenCode => 2,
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

pub fn login_command(id: ProviderId) -> &'static str {
    match id {
        ProviderId::Codex => "codex login",
        ProviderId::ClaudeCode => "claude auth login",
        ProviderId::OpenCode => "opencode auth login",
    }
}

pub fn auth_name(auth: Auth) -> &'static str {
    match auth {
        Auth::Subscription => "Claude subscription",
        Auth::ChatGpt => "ChatGPT",
        Auth::ApiKey => "API key",
        Auth::Bedrock => "Amazon Bedrock",
        Auth::Gateway => "Gateway",
        Auth::SignedOut => "Signed out",
        Auth::Other => "Other",
    }
}

pub fn source_name(source: &Field<Source>) -> &'static str {
    match source {
        Field::Known(Source::Cli) => "CLI",
        Field::Known(Source::AppServer) => "App server",
        Field::Known(Source::StatusLine) => "Status line",
        Field::Missing(_) => "Source not reported",
    }
}

pub fn format_moment(moment: &Moment, day: Option<&str>) -> String {
    if day == Some(moment.date.as_str()) {
        moment.time.clone()
    } else {
        format!("{} {}", moment.date, moment.time)
    }
}

/// Formats a moment and appends its IANA time zone when it differs from the
/// computer's time zone.
pub fn format_moment_with_zone(moment: &Moment, zone: &str, system_zone: Option<&str>) -> String {
    let base = format_moment(moment, None);
    if !zone.is_empty() && system_zone != Some(zone) {
        format!("{base} ({zone})")
    } else {
        base
    }
}

pub fn format_snapshot(out: &mut String, snapshot: &Snapshot, now: UtcInstant, zone: Option<&str>) {
    if let Field::Known(Auth::SignedOut) = snapshot.auth {
        let _ = writeln!(out, "  Status: signed out");
    }
    let _ = writeln!(out, "  Account: {}", text_field(&snapshot.label));
    let _ = writeln!(out, "  Plan: {}", text_field(&snapshot.plan));
    format_pools(out, &snapshot.pools, now, zone);
}

pub fn format_pools(
    out: &mut String,
    pools: &Field<Vec<mms_domain::Pool>>,
    now: UtcInstant,
    zone: Option<&str>,
) {
    match pools {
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

pub fn meter_label(meter: &Meter) -> String {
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

pub fn meter_usage(reading: &Field<Reading>) -> String {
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

pub fn format_local_time(at: UtcInstant, zone: Option<&str>) -> String {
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

/// Compact local clock for the live header.
pub fn format_clock(now: UtcInstant, zone: Option<&str>) -> String {
    let format_local = format_description!("[year]-[month]-[day] [hour]:[minute]");
    let format_utc = format_description!("[year]-[month]-[day] [hour]:[minute] UTC");
    if let Some(local) = zone.and_then(|z| mms_scheduler::local(z, now))
        && let Ok(text) = local.format(format_local)
    {
        return text;
    }
    let utc: OffsetDateTime = now.value();
    utc.format(format_utc).unwrap_or_else(|_| String::from(now))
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

/// Live countdown matching the desktop Overview: includes seconds under 24 hours.
pub fn format_countdown(secs: u64) -> String {
    let days = secs / 86_400;
    let hours = (secs % 86_400) / 3_600;
    let mins = (secs % 3_600) / 60;
    let rem_secs = secs % 60;
    if days > 0 {
        format!("{days}d {hours}h {mins}m")
    } else if hours > 0 {
        format!("{hours}h {mins}m {rem_secs}s")
    } else if mins > 0 {
        format!("{mins}m {rem_secs}s")
    } else {
        format!("{rem_secs}s")
    }
}

/// Human-readable reading age relative to `now`.
pub fn format_age(observed_at: UtcInstant, now: UtcInstant) -> String {
    let diff = (now.value() - observed_at.value()).whole_seconds();
    if diff < 0 {
        return "clock ahead (check system clock)".to_owned();
    }
    let secs = diff as u64;
    if secs < 60 {
        "just now".to_owned()
    } else if secs < 3_600 {
        format!("{}m ago", secs / 60)
    } else if secs < 86_400 {
        format!("{}h {}m ago", secs / 3_600, (secs % 3_600) / 60)
    } else {
        format!("{}d {}h ago", secs / 86_400, (secs % 86_400) / 3_600)
    }
}

pub fn meter_freshness(freshness: &Freshness) -> Option<String> {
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

pub fn text_field(field: &Field<String>) -> String {
    match field {
        Field::Known(value) => value.clone(),
        Field::Missing(reason) => format!("missing ({})", missing_reason(*reason)),
    }
}

pub fn missing_reason(reason: Missing) -> &'static str {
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

pub fn problem_text(problem: Problem) -> String {
    match problem {
        Problem::NotSaved => {
            "Couldn't save this reading. Check local storage, then retry.".to_owned()
        }
        Problem::Provider(error) => adapter_error_text(error),
    }
}

/// Problem description paired with a concrete next step for the live Overview.
pub fn problem_with_next_step(provider: ProviderId, problem: Problem) -> (String, String) {
    match problem {
        Problem::NotSaved => (
            "Couldn't save this reading.".to_owned(),
            "Check local storage and free space, then press r to retry.".to_owned(),
        ),
        Problem::Provider(AdapterError::ExpiredLogin) => (
            "Sign-in expired.".to_owned(),
            format!("Run `{}`, then press r to retry.", login_command(provider)),
        ),
        Problem::Provider(AdapterError::Throttled { retry_after }) => (
            adapter_error_text(AdapterError::Throttled { retry_after }),
            "Wait until the provider allows checks again.".to_owned(),
        ),
        Problem::Provider(AdapterError::Offline) => (
            "Offline.".to_owned(),
            "Check your network connection, then press r to retry.".to_owned(),
        ),
        Problem::Provider(AdapterError::AccountChanged) => (
            "Account changed while reading.".to_owned(),
            "Open Settings (press 4) to check the sign-in, then press r to retry.".to_owned(),
        ),
        Problem::Provider(AdapterError::IncompatibleCli) => (
            adapter_error_text(AdapterError::IncompatibleCli),
            format!(
                "Open Settings (press 4) to check {} installations.",
                provider_name(provider)
            ),
        ),
        Problem::Provider(other) => (
            adapter_error_text(other),
            "Press r to retry, or open Settings (press 4) to check the CLI.".to_owned(),
        ),
    }
}

pub fn adapter_error_text(error: AdapterError) -> String {
    match error {
        AdapterError::Throttled {
            retry_after: Some(wait),
        } => format!("Provider paused checks. Retry after {}.", format_wait(wait)),
        AdapterError::Throttled { retry_after: None } => {
            "Provider paused checks. Retry later.".to_owned()
        }
        AdapterError::ExpiredLogin => "Sign-in expired. Sign in again with the CLI.".to_owned(),
        AdapterError::PermissionDenied => "Permission denied when reading the CLI.".to_owned(),
        AdapterError::IncompatibleCli => {
            "CLI is missing, unusable, or returned an unrecognized answer.".to_owned()
        }
        AdapterError::Timeout => "Timed out waiting for the CLI.".to_owned(),
        AdapterError::UnavailableField => "Provider did not return the requested data.".to_owned(),
        AdapterError::Unsupported => "Not supported by this CLI version.".to_owned(),
        AdapterError::AccountChanged => "Account changed while reading.".to_owned(),
        AdapterError::Cancelled => "Check was cancelled.".to_owned(),
        AdapterError::Offline => "Offline. Check your network connection.".to_owned(),
        AdapterError::NotASubscription => "Signed-in account is not a subscription.".to_owned(),
    }
}

pub fn unusable_text(provider: ProviderId, reason: Unusable) -> String {
    let name = provider_name(provider);
    match reason {
        Unusable::Missing => format!("{name} wasn't found on this computer."),
        Unusable::ChoiceMissing => {
            format!("The {name} installation you chose is no longer there.")
        }
        Unusable::UnsafeLocation => format!(
            "Other programs can change that folder, or it belongs to a project or the current folder, so MilkMySub won't run {name} from there."
        ),
        Unusable::NeedsConfirmation => {
            format!("{name} is installed outside the folders MilkMySub knows, so it wasn't run.")
        }
        Unusable::Broken(CliProblem::NodeMissing) => {
            format!(
                "{name} needs Node.js, which wasn't found. Install Node.js from {}.",
                InstallPage::Node.address()
            )
        }
        Unusable::Broken(CliProblem::UnknownWrapper) => {
            format!("{name} is installed as an unrecognized wrapper and can't be run.")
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
