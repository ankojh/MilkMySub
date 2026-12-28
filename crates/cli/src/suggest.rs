//! `mms suggest`: reports which provider is out and what else has confirmed capacity.
use crate::{
    app::{self, App},
    format::{format_local_time, provider_name},
    output,
};
use mms_dispatch::Suggestions;
use std::fmt::Write;

pub fn run(app: &App, json: bool) -> i32 {
    if let Err(reason) = app.try_resume(None) {
        let (why, recovery) = app::unavailable_message(reason);
        output::write_stderr(&format!("{why} {recovery}\n"));
        return 1;
    }
    if app.interrupted() {
        return 130;
    }
    // Check that plans can be read so an unreadable store isn't hidden as empty reserves.
    if let Err(reason) = app.try_store(|store| store.plans().map(|_| ())) {
        let (why, recovery) = app::unavailable_message(reason);
        output::write_stderr(&format!("{why} {recovery}\n"));
        return 1;
    }

    let suggestions = app.schedules.suggestions();
    if json {
        return output::print_json(&suggestions, "suggestions");
    }

    let zone = iana_time_zone::get_timezone().ok();
    let text = format_suggestions(&suggestions, zone.as_deref());
    output::print_stdout(&text)
}

fn format_suggestions(suggestions: &Suggestions, zone: Option<&str>) -> String {
    if suggestions.waiting.is_empty() {
        return "No connected subscription has a used-up limit right now.\n".to_owned();
    }

    let mut out = String::new();
    let waiting: Vec<&str> = suggestions
        .waiting
        .iter()
        .map(|w| provider_name(w.provider))
        .collect();
    let _ = writeln!(out, "Limit used up: {}.", waiting.join(", "));

    if suggestions.available.is_empty() {
        let _ = writeln!(
            out,
            "No other connected subscription has confirmed capacity."
        );
    } else {
        let available: Vec<&str> = suggestions
            .available
            .iter()
            .map(|a| provider_name(a.provider))
            .collect();
        let _ = writeln!(out, "Confirmed capacity: {}.", available.join(", "));
        for item in &suggestions.available {
            out.push('\n');
            let _ = writeln!(out, "{}", provider_name(item.provider));
            if item.reserve > 0 {
                let _ = writeln!(
                    out,
                    "  Your subscription includes this use. More than the reserve of {}% is left of every reported limit.",
                    item.reserve
                );
            } else {
                let _ = writeln!(
                    out,
                    "  Your subscription includes this use. No reported limit is used up."
                );
            }
            let _ = writeln!(
                out,
                "  Last supplied: {}",
                format_local_time(item.read_at, zone)
            );
            match item.reset {
                Some(reset) => {
                    let _ = writeln!(out, "  Next reset: {}", format_local_time(reset, zone));
                }
                None => {
                    let _ = writeln!(out, "  Next reset: not reported");
                }
            }
        }
        let _ = writeln!(
            out,
            "\nPlans differ in size. This doesn't show how much work you can do."
        );
    }

    let earliest = suggestions
        .waiting
        .iter()
        .filter_map(|w| w.reset.map(|reset| (w.provider, reset)))
        .min_by_key(|(_, reset)| reset.value());
    match earliest {
        Some((provider, reset)) => {
            let _ = writeln!(
                out,
                "Earliest confirmed reset that ends a wait: {}, {}.",
                provider_name(provider),
                format_local_time(reset, zone)
            );
        }
        None => {
            let _ = writeln!(out, "The reset time isn't confirmed.");
        }
    }

    out
}
