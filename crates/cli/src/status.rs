//! `mms status`: formats connected subscriptions as text or JSON.
use crate::{
    app::App,
    format::{format_snapshot, problem_text, provider_cli_name, provider_name},
    output,
};
use mms_domain::{ProviderId, UtcInstant, adapter::WallClock};
use mms_refresh::Subscription;
use std::fmt::Write;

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
