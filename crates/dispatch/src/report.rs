//! The diagnostics that a user can pass on. Every line is written here from a
//! fixed list: codes, counts and numbers, never text from a CLI, an ID, a
//! label, a schedule, a time, a path or a message.
use crate::{Access, activity::cause, remind::name, schedules::Schedules};
use mms_domain::{Field, StartEvidence};
use mms_refresh::{Problem, Subscription};
use mms_storage::{Filter, Outcome};
use serde::Serialize;
use std::{collections::BTreeMap, fmt::Write};

/// Requests that are counted, the newest first.
const COUNTED: u32 = 1000;

/// The name of a value without content.
fn code(value: impl Serialize) -> String {
    let value = serde_json::to_value(value).unwrap_or_default();
    // An error with a duration is an object with one key.
    let key = value.as_object().and_then(|object| object.keys().next());
    let text = value.as_str().or(key.map(String::as_str));
    text.unwrap_or("unknown").into()
}

fn known<T: Serialize>(field: &Field<T>) -> String {
    match field {
        Field::Known(value) => code(value),
        Field::Missing(missing) => format!("missing ({})", code(missing)),
    }
}

/// Only numbers and dots, because a CLI can answer anything.
fn version(field: &Field<String>) -> String {
    let Field::Known(text) = field else {
        return known(field);
    };
    let numbers = |part: &str| {
        (1..=5).contains(&part.len()) && part.bytes().all(|byte| byte.is_ascii_digit())
    };
    let plain = text.split('.').count() <= 4 && text.split('.').all(numbers);
    if plain { text } else { "not recognized" }.into()
}

fn yes(yes: bool) -> &'static str {
    if yes { "yes" } else { "no" }
}

impl Schedules {
    /// What the user sees before anything is saved. The file is this text.
    pub fn report(&self, access: Access) -> String {
        let mut text = String::new();
        // Writing to a string can't fail.
        let _ = self.write_report(&mut text, access);
        text
    }

    fn write_report(&self, out: &mut String, access: Access) -> std::fmt::Result {
        writeln!(out, "MilkMySub diagnostics")?;
        writeln!(out, "App version: {}", env!("CARGO_PKG_VERSION"))?;
        let (os, arch) = (std::env::consts::OS, std::env::consts::ARCH);
        writeln!(out, "System: {os} {arch}")?;
        writeln!(out, "Notifications: {}", code(access))?;
        let paused = match (self.sources.paused)() {
            Some(paused) => yes(paused),
            None => "unknown",
        };
        writeln!(out, "Scheduling paused: {paused}")?;
        let sources = self.sources.refresher.subscriptions().subscriptions;
        for (provider, adapter) in &self.sources.adapters {
            writeln!(out, "\n{}", name(*provider))?;
            let can = adapter.capabilities();
            let flags = [
                ("discover", can.discover),
                ("inspect", can.inspect),
                ("refresh", can.refresh),
                ("execute", can.execute),
                ("link", can.link),
            ];
            let flags: Vec<_> = flags
                .iter()
                .map(|(name, on)| format!("{name} {}", yes(*on)))
                .collect();
            writeln!(out, "  Capabilities: {}", flags.join(", "))?;
            let allowed = (self.sources.permission)(*provider).allows(*provider);
            writeln!(out, "  Automatic sending allowed: {}", yes(allowed))?;
            let source = sources.iter().find(|source| source.provider == *provider);
            writeln!(out, "  Connected: {}", yes(source.is_some()))?;
            if let Some(source) = source {
                self.write_source(out, source)?;
            }
        }
        self.write_counts(out)
    }

    fn write_source(&self, out: &mut String, source: &Subscription) -> std::fmt::Result {
        let problem = match source.problem {
            Some(Problem::Provider(error)) => code(error),
            Some(Problem::NotSaved) => "not_saved".into(),
            None => "none".into(),
        };
        writeln!(out, "  Last problem: {problem}")?;
        let Some(snapshot) = &source.snapshot else {
            return writeln!(out, "  Reading: none");
        };
        let cli = &snapshot.installation.cli_version;
        writeln!(out, "  CLI version: {}", version(cli))?;
        let cli = match cli {
            Field::Known(version) => Some(version.as_str()),
            Field::Missing(_) => None,
        };
        let checked = match (self.sources.evidence)(source.provider, cli) {
            StartEvidence::Scheduled => "scheduled",
            StartEvidence::Verified => "verified",
            StartEvidence::Incomplete => "incomplete",
            StartEvidence::UntestedVersion => "untested_version",
        };
        writeln!(out, "  Start evidence: {checked}")?;
        writeln!(out, "  Sign-in: {}", known(&snapshot.auth))?;
        let pools = match &snapshot.pools {
            Field::Known(pools) => pools,
            Field::Missing(missing) => {
                return writeln!(out, "  Limits: missing ({})", code(missing));
            }
        };
        for (index, pool) in pools.iter().enumerate() {
            let limits = match &pool.meters {
                Field::Known(meters) => {
                    let periods: Vec<_> = meters.iter().map(|m| known(&m.period)).collect();
                    periods.join(", ")
                }
                Field::Missing(missing) => format!("missing ({})", code(missing)),
            };
            writeln!(out, "  Limits {}: {limits}", index + 1)?;
        }
        Ok(())
    }

    fn write_counts(&self, out: &mut String) -> std::fmt::Result {
        let read = self.store(|store| store.activity(&Filter::default(), COUNTED));
        let Ok((entries, more)) = read else {
            return writeln!(out, "\nRequests: storage not available");
        };
        let of = if more { " (the newest 1000)" } else { "" };
        writeln!(out, "\nRequests{of}: {}", entries.len())?;
        let mut counts: BTreeMap<String, usize> = BTreeMap::new();
        for entry in &entries {
            let mut name = code(entry.outcome);
            if entry.task.is_some() {
                name = format!("queued task, {name}");
            }
            if entry.outcome == Outcome::Blocked {
                let cause = entry.block.as_deref().and_then(cause);
                name = format!("{name} ({})", cause.map_or("unknown".into(), code));
            } else if let Some(reason) = entry.reason {
                name = format!("{name} ({})", code(reason));
            }
            *counts.entry(name).or_default() += 1;
        }
        for (name, count) in counts {
            writeln!(out, "  {name}: {count}")?;
        }
        Ok(())
    }
}
