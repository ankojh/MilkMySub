//! `mms status`: formats connected subscriptions as text or JSON.
use crate::{
    app::{self, App},
    format::{format_snapshot, problem_text, provider_cli_name, provider_name},
    output,
};
use mms_domain::{ProviderId, UtcInstant, adapter::WallClock};
use mms_refresh::Subscription;
use std::fmt::Write;

pub fn run(app: &App, provider: Option<ProviderId>, json: bool) -> i32 {
    if let Err(reason) = app.try_resume(provider) {
        app::report_unavailable(reason);
        return 1;
    }
    if app.interrupted() {
        return 130;
    }
    let view = app.refresher.subscriptions();
    let write_code = if json {
        output::print_json(&view, "status")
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
        return output::print_stdout(&line);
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
        output::print_stdout(&out)
    };
    if write_code != 0 {
        return write_code;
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
